//! Online 3D `(x, y, lambda * r)` Ramer–Douglas–Peucker simplification (`T-004`).
//!
//! Runs incrementally on finalized (`frozen`) [`StrokePoint`] samples from [`crate::WidthStage`]:
//! - Preserves pressure/width inflection points even along geometrically straight lines.
//! - Applies zoom-aware tolerance ([`ZoomRule::ScreenWhenZoomedIn`] by default).
//! - Enforces a fixed open-window ceiling (`window_limit = 64`) for straight ruler strokes.
//! - Uses a strictly iterative fixed-size stack (`[(usize, usize); 128]`) with zero recursion
//!   and zero heap allocations on the 240 Hz hot path.
//! - Guarantees online immutability: emitted kept points are never modified or removed.

pub mod metric;

use ink_contracts::StrokePoint;

use crate::arena::{FixedRing, RDP_WINDOW_CAPACITY};
pub use crate::options::{SimplifyOptions, ZoomRule};
pub use metric::{
    effective_tolerance, point_to_segment_3d_distance, point_to_segment_3d_distance_with_t,
    MIN_SCREEN_ZOOM, MIN_SEGMENT_LEN_SQ, MIN_TIME_SPAN_S,
};

/// Maximum compile-time capacity of the fixed open window inside [`OnlineRdp3D`].
pub const RDP_MAX_WINDOW_CAPACITY: usize = RDP_WINDOW_CAPACITY;

/// Telemetry summary reported by [`OnlineRdp3D::stats`].
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct SimplifyStats {
    /// Total number of frozen [`StrokePoint`] samples ingested so far.
    pub input_points: usize,
    /// Total number of simplified [`StrokePoint`] samples emitted into kept output so far.
    pub kept_points: usize,
    /// Maximum 3D `(x, y, lambda * r)` deviation in points among all discarded samples.
    pub max_discarded_error_pt: f64,
}

impl SimplifyStats {
    /// Fraction of ingested points discarded by simplification in `[0.0, 1.0]`.
    ///
    /// Returns `0.0` if no points have been ingested or if `kept_points >= input_points`.
    #[must_use]
    pub fn reduction_ratio(&self) -> f64 {
        if self.input_points == 0 || self.kept_points >= self.input_points {
            return 0.0;
        }
        let removed = self.input_points - self.kept_points;
        (removed as f64) / (self.input_points as f64)
    }
}

/// Zero-allocation, non-recursive online 3D `(x, y, lambda * r)` RDP simplifier.
///
/// The internal open window is stored in a contiguous fixed array (`[StrokePoint; 128]`),
/// so [`OnlineRdp3D::preview_tail`] returns a direct slice without allocating or mutating state.
#[derive(Debug)]
pub struct OnlineRdp3D {
    opts: SimplifyOptions,
    window: [StrokePoint; RDP_MAX_WINDOW_CAPACITY],
    times_s: [f64; RDP_MAX_WINDOW_CAPACITY],
    window_len: usize,
    cum_micros: u64,
    stats: SimplifyStats,
    finished: bool,
}

impl OnlineRdp3D {
    /// Constructs a new [`OnlineRdp3D`] instance with the given [`SimplifyOptions`].
    #[must_use]
    pub fn new(opts: SimplifyOptions) -> Self {
        Self {
            opts,
            window: [StrokePoint::default(); RDP_MAX_WINDOW_CAPACITY],
            times_s: [0.0; RDP_MAX_WINDOW_CAPACITY],
            window_len: 0,
            cum_micros: 0,
            stats: SimplifyStats::default(),
            finished: false,
        }
    }

    /// Resets per-stroke simplification state in place with zero heap allocations.
    pub fn reset(&mut self) {
        self.window_len = 0;
        self.cum_micros = 0;
        self.stats = SimplifyStats::default();
        self.finished = false;
    }

    /// Updates the active [`SimplifyOptions`] in place without allocating.
    pub fn reconfigure(&mut self, opts: SimplifyOptions) {
        self.opts = opts;
    }

    /// Returns the active [`SimplifyOptions`] bound to this simplifier.
    #[must_use]
    pub const fn options(&self) -> &SimplifyOptions {
        &self.opts
    }

    /// Returns the live open-window tail for unfrozen/preview rendering without mutating state.
    ///
    /// While a stroke is in progress, element `0` is the most recently committed kept anchor.
    /// After [`OnlineRdp3D::finish`] or [`OnlineRdp3D::reset`], returns an empty slice.
    #[must_use]
    pub fn preview_tail(&self) -> &[StrokePoint] {
        self.window.get(..self.window_len).unwrap_or(&[])
    }

    /// Returns cumulative simplification statistics for the current or most recent stroke.
    #[must_use]
    pub const fn stats(&self) -> SimplifyStats {
        self.stats
    }

    /// Feeds one finalized (`frozen`) [`StrokePoint`] from [`crate::WidthStage`] into the online
    /// 3D RDP state machine, appending any newly committed points to `out_kept`.
    ///
    /// Returns the number of points appended to `out_kept`. Previously emitted points in
    /// `out_kept` are never modified or removed.
    pub fn push_frozen(
        &mut self,
        pt: StrokePoint,
        zoom_scale: f64,
        out_kept: &mut Vec<StrokePoint>,
    ) -> usize {
        self.push_frozen_with(pt, zoom_scale, |kept| out_kept.push(kept))
    }

    /// Zero-allocation variant of [`OnlineRdp3D::push_frozen`] that writes committed points into
    /// a fixed-capacity [`FixedRing`] (used on the 240 Hz hot path inside
    /// [`crate::LiveStrokePipeline`]).
    pub fn push_frozen_into_ring(
        &mut self,
        pt: StrokePoint,
        zoom_scale: f64,
        out_kept: &mut FixedRing<StrokePoint, RDP_MAX_WINDOW_CAPACITY>,
    ) -> usize {
        self.push_frozen_with(pt, zoom_scale, |kept| {
            let _ = out_kept.push_overwrite(kept);
        })
    }

    /// Generic zero-allocation ingestion helper invoking `emit` for each newly committed point.
    pub fn push_frozen_with<F>(&mut self, pt: StrokePoint, zoom_scale: f64, mut emit: F) -> usize
    where
        F: FnMut(StrokePoint),
    {
        self.finished = false;
        self.stats.input_points = self.stats.input_points.saturating_add(1);
        self.cum_micros = self.cum_micros.saturating_add(u64::from(pt.dt_micros));
        let t_s = (self.cum_micros as f64) * 1e-6;

        if !self.opts.enabled {
            self.set_single_point_window(pt, t_s);
            emit(pt);
            self.stats.kept_points = self.stats.kept_points.saturating_add(1);
            return 1;
        }

        if self.window_len == 0 {
            self.set_single_point_window(pt, t_s);
            emit(pt);
            self.stats.kept_points = self.stats.kept_points.saturating_add(1);
            return 1;
        }

        let eps_eff = sanitize_non_neg(effective_tolerance(
            self.opts.tolerance_pt,
            zoom_scale,
            self.opts.zoom_rule,
        ));
        let lambda = sanitize_non_neg(self.opts.radius_weight_lambda);
        let window_limit = self.effective_window_limit();

        let mut emitted_count = 0_usize;

        // Defensive guard in case `reconfigure` lowered `window_limit` or window is at capacity.
        if self.window_len >= RDP_MAX_WINDOW_CAPACITY {
            let end_idx = self.window_len - 1;
            emitted_count = emitted_count
                .saturating_add(self.flush_prefix_rdp(end_idx, eps_eff, lambda, &mut emit));
            self.shift_window_from(end_idx);
        }

        if let Some(slot) = self.window.get_mut(self.window_len) {
            *slot = pt;
        }
        if let Some(ts) = self.times_s.get_mut(self.window_len) {
            *ts = t_s;
        }
        self.window_len += 1;

        // Case 1: Tolerance exceeded by an interior point k* in 1..m.
        // Loop until all remaining interior points are within `eps_eff` of (W[0], W[m]).
        loop {
            if self.window_len < 3 {
                break;
            }
            let m = self.window_len - 1;
            let (e_max, k_star) = self.max_interior_error(0, m, lambda);
            if e_max > eps_eff && k_star > 0 && k_star < m {
                emitted_count = emitted_count
                    .saturating_add(self.flush_prefix_rdp(k_star, eps_eff, lambda, &mut emit));
                self.shift_window_from(k_star);
            } else {
                break;
            }
        }

        // Case 2: Straight-line / ruler window ceiling reached (default 64).
        // Force-flush W[0..=m-1] so W[m-1] is committed and the window shrinks to [W[m-1], W[m]].
        if self.window_len >= window_limit {
            let m = self.window_len - 1;
            let flush_end = if m >= 2 { m - 1 } else { m };
            if flush_end >= 1 {
                emitted_count = emitted_count
                    .saturating_add(self.flush_prefix_rdp(flush_end, eps_eff, lambda, &mut emit));
                self.shift_window_from(flush_end);
            }
        }

        emitted_count
    }

    /// Finalizes the active stroke by running iterative 3D RDP over the remaining open window
    /// and unconditionally committing the final endpoint into `out_kept`.
    ///
    /// Safe and idempotent to call on an empty stroke or after already finishing.
    pub fn finish(&mut self, zoom_scale: f64, out_kept: &mut Vec<StrokePoint>) -> usize {
        self.finish_with(zoom_scale, |kept| out_kept.push(kept))
    }

    /// Zero-allocation variant of [`OnlineRdp3D::finish`] writing committed tail points into a
    /// fixed-capacity [`FixedRing`].
    pub fn finish_into_ring(
        &mut self,
        zoom_scale: f64,
        out_kept: &mut FixedRing<StrokePoint, RDP_MAX_WINDOW_CAPACITY>,
    ) -> usize {
        self.finish_with(zoom_scale, |kept| {
            let _ = out_kept.push_overwrite(kept);
        })
    }

    /// Generic zero-allocation finalization helper invoking `emit` for each remaining kept point.
    pub fn finish_with<F>(&mut self, zoom_scale: f64, mut emit: F) -> usize
    where
        F: FnMut(StrokePoint),
    {
        if self.finished {
            return 0;
        }
        self.finished = true;

        if self.window_len <= 1 {
            self.window_len = 0;
            return 0;
        }

        let eps_eff = sanitize_non_neg(effective_tolerance(
            self.opts.tolerance_pt,
            zoom_scale,
            self.opts.zoom_rule,
        ));
        let lambda = sanitize_non_neg(self.opts.radius_weight_lambda);
        let end_idx = self.window_len - 1;

        let emitted = self.flush_prefix_rdp(end_idx, eps_eff, lambda, &mut emit);
        self.window_len = 0;
        emitted
    }

    #[inline]
    fn effective_window_limit(&self) -> usize {
        self.opts.window_limit.clamp(2, RDP_MAX_WINDOW_CAPACITY)
    }

    #[inline]
    fn set_single_point_window(&mut self, pt: StrokePoint, t_s: f64) {
        if let Some(slot) = self.window.get_mut(0) {
            *slot = pt;
        }
        if let Some(ts) = self.times_s.get_mut(0) {
            *ts = t_s;
        }
        self.window_len = 1;
    }

    /// Finds `(max_error, best_idx)` over strictly interior indices `(lo + 1)..hi`.
    fn max_interior_error(&self, lo: usize, hi: usize, lambda: f64) -> (f64, usize) {
        let Some(a) = self.window.get(lo) else {
            return (0.0, lo);
        };
        let Some(b) = self.window.get(hi) else {
            return (0.0, lo);
        };
        let t_a = self.times_s.get(lo).copied().unwrap_or(0.0);
        let t_b = self.times_s.get(hi).copied().unwrap_or(t_a);

        let mut max_err = 0.0_f64;
        let mut best_idx = lo;

        for k in (lo + 1)..hi {
            let Some(p) = self.window.get(k) else {
                break;
            };
            let t_p = self.times_s.get(k).copied().unwrap_or(t_a);
            let err =
                sanitize_non_neg(point_to_segment_3d_distance(p, a, b, t_p, t_a, t_b, lambda));
            if err > max_err {
                max_err = err;
                best_idx = k;
            }
        }

        (max_err, best_idx)
    }

    /// Runs strictly iterative, stack-based 3D RDP over `W[0..=end_idx]`.
    ///
    /// `W[0]` is assumed to be already emitted. Emits all kept points in `1..=end_idx` (always
    /// including `W[end_idx]`) in ascending index order, accumulating `dt_micros` across any
    /// discarded intermediate samples so cumulative audio/stroke timestamps remain exact.
    fn flush_prefix_rdp<F>(
        &mut self,
        end_idx: usize,
        eps_eff: f64,
        lambda: f64,
        emit: &mut F,
    ) -> usize
    where
        F: FnMut(StrokePoint),
    {
        if end_idx == 0 || end_idx >= self.window_len {
            return 0;
        }

        let mut keep = [false; RDP_MAX_WINDOW_CAPACITY];
        if let Some(slot) = keep.get_mut(0) {
            *slot = true;
        }
        if let Some(slot) = keep.get_mut(end_idx) {
            *slot = true;
        }

        let mut stack = [(0_usize, 0_usize); RDP_MAX_WINDOW_CAPACITY];
        let mut sp = 0_usize;
        if end_idx >= 2 {
            if let Some(slot) = stack.get_mut(0) {
                *slot = (0, end_idx);
                sp = 1;
            }
        }

        while sp > 0 {
            sp -= 1;
            let Some(&(lo, hi)) = stack.get(sp) else {
                break;
            };
            if hi <= lo + 1 {
                continue;
            }

            let (max_err, best_idx) = self.max_interior_error(lo, hi, lambda);
            if max_err > eps_eff && best_idx > lo && best_idx < hi {
                if let Some(slot) = keep.get_mut(best_idx) {
                    *slot = true;
                }

                // Push larger sub-interval first so the smaller is popped next, keeping stack
                // depth bounded by O(log N) and strictly <= RDP_MAX_WINDOW_CAPACITY.
                let left_span = best_idx - lo;
                let right_span = hi - best_idx;
                let (first, second) = if left_span >= right_span {
                    ((lo, best_idx), (best_idx, hi))
                } else {
                    ((best_idx, hi), (lo, best_idx))
                };

                if first.1 > first.0 + 1 {
                    if let Some(slot) = stack.get_mut(sp) {
                        *slot = first;
                        sp += 1;
                    }
                }
                if second.1 > second.0 + 1 {
                    if let Some(slot) = stack.get_mut(sp) {
                        *slot = second;
                        sp += 1;
                    }
                }
            } else if max_err > self.stats.max_discarded_error_pt {
                // Every point in (lo + 1)..hi is discarded against final segment (W[lo], W[hi]).
                self.stats.max_discarded_error_pt = max_err;
            }
        }

        let mut emitted = 0_usize;
        let mut dt_accum = 0_u32;

        for idx in 1..=end_idx {
            let Some(&pt) = self.window.get(idx) else {
                break;
            };
            dt_accum = dt_accum.saturating_add(pt.dt_micros);

            if keep.get(idx).copied().unwrap_or(false) {
                let mut out_pt = pt;
                out_pt.dt_micros = dt_accum;
                dt_accum = 0;

                emit(out_pt);
                emitted = emitted.saturating_add(1);
                self.stats.kept_points = self.stats.kept_points.saturating_add(1);
            }
        }

        emitted
    }

    fn shift_window_from(&mut self, start_idx: usize) {
        if start_idx == 0 {
            return;
        }
        if start_idx >= self.window_len {
            self.window_len = 0;
            return;
        }
        let new_len = self.window_len - start_idx;
        if let Some(pts) = self.window.get_mut(..self.window_len) {
            pts.copy_within(start_idx.., 0);
        }
        if let Some(ts) = self.times_s.get_mut(..self.window_len) {
            ts.copy_within(start_idx.., 0);
        }
        self.window_len = new_len;
    }
}

#[inline]
fn sanitize_non_neg(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}
