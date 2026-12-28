//! Three-channel signal smoothing and screen-space sample merging (`T-002`).
//!
//! Splits 240 Hz stylus/touch input into three independent channels:
//! - **Position** (`PositionSmoothing`): local quadratic weighted polynomial fit (`±30 ms`),
//!   isotropic 2D One-Euro filter, symmetric Bartlett window (`±8.5 ms`), or `Off`.
//! - **Pressure / Force** (`ScalarSmoothing`): zero-phase symmetric Bartlett window (`±20.5 ms`),
//!   causal 1D One-Euro filter, or `Off`.
//! - **Speed** (`ScalarSmoothing`): zero-phase symmetric Bartlett window (`±20.0 ms`),
//!   causal 1D One-Euro filter, or `Off`.
//!
//! All internal buffers are pre-allocated once inside [`CleanStage::new`]; subsequent
//! [`CleanStage::push_raw`], [`CleanStage::patch_force`], [`CleanStage::finish`], and
//! [`CleanStage::reset`] calls perform zero heap allocations and never panic.

pub mod merge;
pub mod one_euro;
pub mod poly_fit;
pub mod window;

use core::cmp::Ordering;
use core::ops::Range;

use ink_contracts::{CleanSample, RawTouchSample};

use crate::arena::FixedRing;
use crate::clean::merge::{MergeOutcome, MergedSample, SampleMerger};
use crate::clean::one_euro::{OneEuro1D, OneEuro2D};
use crate::clean::poly_fit::{LocalQuadraticFit, TimedPoint2D};
use crate::clean::window::{SymmetricWindowFilter, TimedScalar};
pub use crate::options::{CleanOptions, OneEuroParams, PositionSmoothing, ScalarSmoothing};
use crate::vec2::{clamp, safe_normalize, Vec2};
use crate::{force_update_flags, touch_flags, ForceUpdate, InkError, TouchPhase};

/// Bit flag on [`CleanSample::flags`]: sample lies outside all active lookahead windows and will
/// not be modified by future raw samples (`bit 0`).
pub const CLEAN_FLAG_FROZEN: u32 = 1 << 0;

/// Bit flag on [`CleanSample::flags`]: sample still awaits delayed real stylus force (`bit 1`).
pub const CLEAN_FLAG_PENDING_FORCE: u32 = 1 << 1;

/// Bit flag on [`CleanSample::flags`]: sample lies on a detected sharp corner (`bit 2`).
pub const CLEAN_FLAG_SHARP_CORNER: u32 = 1 << 2;

/// Fixed capacity of the internal sliding ring (~2.13 seconds at 240 Hz).
const CLEAN_RING_CAPACITY: usize = 512;

/// Extra output slots beyond [`CLEAN_RING_CAPACITY`] for forced-eviction + transient pending tail.
const CLEAN_OUT_CAPACITY: usize = CLEAN_RING_CAPACITY + 4;

/// Output view returned by [`CleanStage::push_raw`] and [`CleanStage::finish`].
#[derive(Debug)]
pub struct CleanOutputSlice<'a> {
    /// Range inside [`Self::samples`] that became frozen on this update.
    pub newly_frozen_range: Range<usize>,
    /// Range inside [`Self::samples`] still inside a lookahead window (`live tail`).
    pub live_tail_range: Range<usize>,
    /// Contiguous slice of newly frozen samples followed by the current live tail.
    pub samples: &'a [CleanSample],
}

#[derive(Copy, Clone, Debug, Default)]
struct StoredSample {
    merged: MergedSample,
    clean: CleanSample,
    one_euro_pos: Vec2,
    one_euro_force: f64,
    one_euro_speed: f64,
    smoothed_pos: Vec2,
    smoothed_speed: f64,
    is_first: bool,
    is_last_pinned: bool,
    frozen: bool,
}

#[derive(Copy, Clone, Debug)]
struct EffectiveSample {
    merged: MergedSample,
    one_euro_pos: Vec2,
    one_euro_force: f64,
    one_euro_speed: f64,
    is_first: bool,
    is_last_pinned: bool,
}

/// Zero-allocation 3-channel signal cleaning stage (`T-002`).
///
/// Pre-allocates all sliding rings and output scratch storage inside [`CleanStage::new`].
#[derive(Debug)]
pub struct CleanStage {
    opts: CleanOptions,
    merger: SampleMerger,
    pos_fit: LocalQuadraticFit,
    pos_window: SymmetricWindowFilter,
    pos_one_euro: OneEuro2D,
    pressure_window: SymmetricWindowFilter,
    pressure_one_euro: OneEuro1D,
    speed_window: SymmetricWindowFilter,
    speed_one_euro: OneEuro1D,
    ring: FixedRing<StoredSample, CLEAN_RING_CAPACITY>,
    out_buf: Vec<CleanSample>,
    first_unfrozen: usize,
    total_committed: u64,
    max_committed_time_s: f64,
    has_committed_time: bool,
    timestamps_monotonic: bool,
    default_radius: f32,
    last_outcome: MergeOutcome,
    last_was_cluster_merge: bool,
    pending_clean: Option<CleanSample>,
    pending_pos: Vec2,
    pending_speed: f64,
}

impl CleanStage {
    /// Constructs a new [`CleanStage`] and pre-allocates all hot-path internal buffers once.
    #[must_use]
    pub fn new(opts: CleanOptions) -> Self {
        let min_dt = if opts.min_dt_s.is_finite() && opts.min_dt_s > 0.0 {
            opts.min_dt_s
        } else {
            1e-6
        };
        Self {
            opts,
            merger: SampleMerger::new(
                opts.merge_spacing_screen_pt,
                opts.merge_time_limit_s,
                min_dt,
            ),
            pos_fit: LocalQuadraticFit::new(opts.position_fit_half_window_s),
            pos_window: SymmetricWindowFilter::new(opts.position_window_half_window_s),
            pos_one_euro: OneEuro2D::new(opts.position_one_euro, min_dt),
            pressure_window: SymmetricWindowFilter::new(opts.pressure_window_half_window_s),
            pressure_one_euro: OneEuro1D::new(opts.pressure_one_euro, min_dt),
            speed_window: SymmetricWindowFilter::new(opts.speed_window_half_window_s),
            speed_one_euro: OneEuro1D::new(opts.speed_one_euro, min_dt),
            ring: FixedRing::new(),
            out_buf: Vec::with_capacity(CLEAN_OUT_CAPACITY),
            first_unfrozen: 0,
            total_committed: 0,
            max_committed_time_s: 0.0,
            has_committed_time: false,
            timestamps_monotonic: true,
            default_radius: 0.0,
            last_outcome: MergeOutcome::Ignored,
            last_was_cluster_merge: false,
            pending_clean: None,
            pending_pos: Vec2::default(),
            pending_speed: 0.0,
        }
    }

    /// Resets all stage state for a new stroke while preserving pre-allocated buffer capacities.
    pub fn reset(&mut self) {
        self.merger.reset();
        self.pos_one_euro.reset();
        self.pressure_one_euro.reset();
        self.speed_one_euro.reset();
        self.ring.clear();
        self.out_buf.clear();
        self.first_unfrozen = 0;
        self.total_committed = 0;
        self.max_committed_time_s = 0.0;
        self.has_committed_time = false;
        self.timestamps_monotonic = true;
        self.last_outcome = MergeOutcome::Ignored;
        self.last_was_cluster_merge = false;
        self.pending_clean = None;
        self.pending_pos = Vec2::default();
        self.pending_speed = 0.0;
    }

    /// Sets the default [`CleanSample::radius`] assigned prior to `T-003` dynamic width evaluation.
    pub fn set_default_radius(&mut self, radius: f32) {
        self.default_radius = if radius.is_finite() && radius >= 0.0 {
            radius
        } else {
            0.0
        };
    }

    /// Sets how far the position fit looks to both sides, in seconds. Call it only between strokes.
    /// Values that are not positive are ignored.
    pub fn set_position_fit_half_window_s(&mut self, half_window_s: f64) {
        if half_window_s.is_finite() && half_window_s > 0.0 {
            self.opts.position_fit_half_window_s = half_window_s;
            self.pos_fit = LocalQuadraticFit::new(half_window_s);
        }
    }

    /// Returns the configuration options bound to this stage.
    #[must_use]
    pub const fn options(&self) -> &CleanOptions {
        &self.opts
    }

    /// Returns the [`MergeOutcome`] produced by the most recent [`CleanStage::push_raw`] call.
    #[must_use]
    pub const fn last_outcome(&self) -> MergeOutcome {
        self.last_outcome
    }

    /// Returns `true` if the most recent [`CleanStage::push_raw`] absorbed into an existing
    /// screen-space merge cluster rather than starting or emitting a distinct sample.
    #[must_use]
    pub const fn last_was_cluster_merge(&self) -> bool {
        self.last_was_cluster_merge
    }

    /// Returns the total number of logical cleaned samples emitted so far (committed + pending).
    #[must_use]
    pub fn total_logical_samples(&self) -> u64 {
        let pending_count = u64::from(self.merger.pending().is_some());
        self.total_committed.saturating_add(pending_count)
    }

    /// Returns the maximum active lookahead half-window duration (`h_max`) in seconds.
    #[must_use]
    pub fn max_half_window_s(&self) -> f64 {
        let h_pos = match self.opts.position_mode {
            PositionSmoothing::Fit => self.opts.position_fit_half_window_s,
            PositionSmoothing::Window => self.opts.position_window_half_window_s,
            PositionSmoothing::OneEuro | PositionSmoothing::Off => 0.0,
        };
        let h_press = match self.opts.pressure_mode {
            ScalarSmoothing::Window => self.opts.pressure_window_half_window_s,
            ScalarSmoothing::OneEuro | ScalarSmoothing::Off => 0.0,
        };
        let h_speed = match self.opts.speed_mode {
            ScalarSmoothing::Window => self.opts.speed_window_half_window_s,
            ScalarSmoothing::OneEuro | ScalarSmoothing::Off => 0.0,
        };
        h_pos.max(h_press).max(h_speed).max(0.0)
    }

    /// Ingests one raw 240 Hz touch sample, updates all 3 smoothing channels, and returns the
    /// newly frozen range alongside the live unfrozen tail.
    pub fn push_raw(&mut self, sample: RawTouchSample) -> Result<CleanOutputSlice<'_>, InkError> {
        let prev_had_pending = self.merger.pending().is_some();
        let outcome = self.merger.push(sample)?;
        self.last_outcome = outcome;
        self.last_was_cluster_merge = false;
        self.out_buf.clear();

        if matches!(outcome, MergeOutcome::Ignored) {
            return Ok(self.rebuild_live_slice(0));
        }

        let mut forced_frozen = 0_usize;
        match outcome {
            MergeOutcome::Ignored => {}
            MergeOutcome::Merged => {
                // Only count as a cluster merge when an existing pending cluster absorbed another point.
                let merged_count = self.merger.pending().map_or(0, |p| p.merged_count);
                self.last_was_cluster_merge = prev_had_pending && merged_count > 1;
            }
            MergeOutcome::Emitted(first) => {
                forced_frozen += self.commit_merged_sample(first, false);
            }
            MergeOutcome::EmittedTwo(first, second) => {
                forced_frozen += self.commit_merged_sample(first, false);
                forced_frozen += self.commit_merged_sample(second, false);
            }
        }

        self.recompute_unfrozen_and_pending();
        let newly_frozen = self.freeze_ready_samples(forced_frozen);
        Ok(self.rebuild_live_slice(newly_frozen))
    }

    /// Reconciles a delayed real force/tilt update in the committed ring or pending merge cluster
    /// and recomputes force values across the affected `±pressure_window_half_window_s` window.
    ///
    /// Returns the affected logical range inside the internal sample buffer (`0..len`), or `None`
    /// if the update was invalid, had `estimation_update_index == 0`, or did not match any sample.
    pub fn patch_force(&mut self, update: ForceUpdate) -> Option<Range<usize>> {
        if update.estimation_update_index == 0
            || !update.real_force.is_finite()
            || !update.real_altitude.is_finite()
            || !update.real_azimuth.is_finite()
        {
            return None;
        }

        let mut matched_min_t = f64::INFINITY;
        let mut matched_max_t = f64::NEG_INFINITY;
        let mut matched_first_idx: Option<usize> = None;
        let mut matched_last_idx: Option<usize> = None;

        let ring_len = self.ring.len();
        for idx in 0..ring_len {
            let is_match = self.ring.get(idx).is_some_and(|s| {
                s.merged.estimation_update_index == update.estimation_update_index
            });
            if is_match {
                if let Some(slot) = self.ring.get_mut(idx) {
                    apply_force_to_merged(&mut slot.merged, update);
                    slot.clean.altitude = finite_f32(slot.merged.altitude);
                    slot.clean.azimuth = finite_f32(slot.merged.azimuth);
                    if (update.update_flags & force_update_flags::FORCE_FINAL) != 0 {
                        slot.clean.flags &= !CLEAN_FLAG_PENDING_FORCE;
                    }
                    let t = slot.merged.timestamp_sec;
                    if t < matched_min_t {
                        matched_min_t = t;
                    }
                    if t > matched_max_t {
                        matched_max_t = t;
                    }
                }
                matched_first_idx = Some(matched_first_idx.map_or(idx, |cur| cur.min(idx)));
                matched_last_idx = Some(matched_last_idx.map_or(idx, |cur| cur.max(idx)));
            }
        }

        let pending_matched = self.merger.patch_pending_force(update);
        if pending_matched {
            if let Some(pending) = self.merger.pending() {
                let t = pending.timestamp_sec;
                if t < matched_min_t {
                    matched_min_t = t;
                }
                if t > matched_max_t {
                    matched_max_t = t;
                }
            }
            matched_first_idx = Some(matched_first_idx.map_or(ring_len, |cur| cur.min(ring_len)));
            matched_last_idx = Some(ring_len);
        }

        let (first_match, last_match) = (matched_first_idx?, matched_last_idx?);

        // If causal 1D One-Euro is active on force, replay committed ring from the start so the
        // filtered force state remains strictly consistent without allocating.
        if self.opts.pressure_mode == ScalarSmoothing::OneEuro {
            self.replay_pressure_one_euro();
        }

        let effective_len = self.effective_len();
        let h_press = match self.opts.pressure_mode {
            ScalarSmoothing::Window => self.opts.pressure_window_half_window_s,
            ScalarSmoothing::OneEuro | ScalarSmoothing::Off => 0.0,
        };

        let mut affected_start = first_match;
        let mut affected_end = last_match;

        for idx in 0..effective_len {
            let Some(sample_t) = self
                .effective_sample_at(idx)
                .map(|s| s.merged.timestamp_sec)
            else {
                continue;
            };
            let in_window = match self.opts.pressure_mode {
                ScalarSmoothing::Window => {
                    sample_t >= matched_min_t - h_press && sample_t <= matched_max_t + h_press
                }
                ScalarSmoothing::OneEuro => idx >= first_match,
                ScalarSmoothing::Off => idx >= first_match && idx <= last_match,
            };
            if !in_window {
                continue;
            }

            affected_start = affected_start.min(idx);
            affected_end = affected_end.max(idx);
            let new_force = self.evaluate_force_at(idx, effective_len);
            if idx < ring_len {
                if let Some(slot) = self.ring.get_mut(idx) {
                    slot.clean.force = finite_f32(new_force);
                }
            } else if let Some(pending) = self.merger.pending() {
                if let Some(ref mut clean) = self.pending_clean {
                    clean.force = finite_f32(new_force);
                    clean.altitude = finite_f32(pending.altitude);
                    clean.azimuth = finite_f32(pending.azimuth);
                    if (pending.flags & touch_flags::ESTIMATED_FORCE) == 0 {
                        clean.flags &= !CLEAN_FLAG_PENDING_FORCE;
                    }
                }
            }
        }

        // Refresh `out_buf` if it currently mirrors the live tail.
        self.refresh_out_buf_live_tail();

        Some(affected_start..affected_end.saturating_add(1))
    }

    /// Flushes any pending merge cluster, pins the final stroke endpoint to its exact raw
    /// coordinates, and freezes all remaining unfrozen samples.
    pub fn finish(&mut self) -> CleanOutputSlice<'_> {
        self.out_buf.clear();
        let mut forced_frozen = 0_usize;

        if let Some(mut flushed) = self.merger.flush() {
            flushed.is_endpoint = true;
            forced_frozen += self.commit_merged_sample(flushed, true);
        }
        self.pending_clean = None;

        let ring_len = self.ring.len();
        if let Some(last_idx) = ring_len.checked_sub(1) {
            if let Some(last) = self.ring.get_mut(last_idx) {
                last.is_last_pinned = true;
            }
        }

        self.recompute_unfrozen_and_pending();

        for idx in self.first_unfrozen..self.ring.len() {
            if let Some(slot) = self.ring.get_mut(idx) {
                slot.frozen = true;
                slot.clean.flags |= CLEAN_FLAG_FROZEN;
                let clean = slot.clean;
                push_bounded(&mut self.out_buf, clean);
                forced_frozen += 1;
            }
        }
        self.first_unfrozen = self.ring.len();

        let total = self.out_buf.len();
        CleanOutputSlice {
            newly_frozen_range: 0..forced_frozen.min(total),
            live_tail_range: total..total,
            samples: self.out_buf.as_slice(),
        }
    }

    /// Returns the cleaned sample at logical index `idx` within the active sliding buffer
    /// (`0..self.buffered_len()`, including any transient pending cluster at the tail).
    #[must_use]
    pub fn get_clean(&self, idx: usize) -> Option<CleanSample> {
        let ring_len = self.ring.len();
        match idx.cmp(&ring_len) {
            Ordering::Less => self.ring.get(idx).map(|s| s.clean),
            Ordering::Equal => self.pending_clean,
            Ordering::Greater => None,
        }
    }

    /// Returns the total number of samples currently retained in the internal ring plus any
    /// transient pending cluster.
    #[must_use]
    pub fn buffered_len(&self) -> usize {
        self.ring
            .len()
            .saturating_add(usize::from(self.pending_clean.is_some()))
    }

    /// Returns the most recent output slice produced by [`CleanStage::push_raw`] or
    /// [`CleanStage::finish`].
    #[must_use]
    pub fn last_output(&self) -> &[CleanSample] {
        self.out_buf.as_slice()
    }

    fn effective_len(&self) -> usize {
        self.ring
            .len()
            .saturating_add(usize::from(self.merger.pending().is_some()))
    }

    fn commit_merged_sample(&mut self, merged: MergedSample, force_last_pin: bool) -> usize {
        let mut forced_frozen = 0_usize;

        // Guard against ring overflow when all 512 slots are still unfrozen (e.g., adversarial
        // >17 kHz bursts or non-monotonic timestamps): emit the oldest slot as frozen before evicting.
        if self.ring.is_full() {
            if self.first_unfrozen == 0 {
                if let Some(oldest) = self.ring.get_mut(0) {
                    oldest.frozen = true;
                    oldest.clean.flags |= CLEAN_FLAG_FROZEN;
                    let clean = oldest.clean;
                    push_bounded(&mut self.out_buf, clean);
                    forced_frozen += 1;
                }
            } else {
                self.first_unfrozen = self.first_unfrozen.saturating_sub(1);
            }
        }

        let is_first = self.total_committed == 0;
        let is_last_pinned =
            force_last_pin || (merged.is_endpoint && merged.phase == TouchPhase::Ended as u8);

        let raw_pos = Vec2::new(merged.x, merged.y);
        let one_euro_pos =
            self.pos_one_euro
                .filter(raw_pos, merged.timestamp_sec, merged.zoom_scale);
        let one_euro_force = self
            .pressure_one_euro
            .filter(merged.force, merged.timestamp_sec);
        let one_euro_speed = self
            .speed_one_euro
            .filter(merged.raw_speed_screen_pts, merged.timestamp_sec);

        if self.has_committed_time {
            if merged.timestamp_sec < self.max_committed_time_s {
                self.timestamps_monotonic = false;
            } else {
                self.max_committed_time_s = merged.timestamp_sec;
            }
        } else {
            self.max_committed_time_s = merged.timestamp_sec;
            self.has_committed_time = true;
        }

        let mut flags = 0_u32;
        if (merged.flags & touch_flags::ESTIMATED_FORCE) != 0 {
            flags |= CLEAN_FLAG_PENDING_FORCE;
        }

        let initial_clean = CleanSample {
            x: finite_f32(merged.x),
            y: finite_f32(merged.y),
            vx: 0.0,
            vy: 0.0,
            force: finite_f32(merged.force),
            radius: self.default_radius,
            altitude: finite_f32(merged.altitude),
            azimuth: finite_f32(merged.azimuth),
            roll_angle: finite_f32(merged.roll_angle),
            flags,
        };

        let stored = StoredSample {
            merged,
            clean: initial_clean,
            one_euro_pos,
            one_euro_force,
            one_euro_speed,
            smoothed_pos: raw_pos,
            smoothed_speed: merged.raw_speed_screen_pts,
            is_first,
            is_last_pinned,
            frozen: false,
        };

        let _ = self.ring.push_overwrite(stored);
        self.total_committed = self.total_committed.saturating_add(1);
        forced_frozen
    }

    fn effective_sample_at(&self, idx: usize) -> Option<EffectiveSample> {
        let ring_len = self.ring.len();
        match idx.cmp(&ring_len) {
            Ordering::Less => {
                let s = self.ring.get(idx)?;
                Some(EffectiveSample {
                    merged: s.merged,
                    one_euro_pos: s.one_euro_pos,
                    one_euro_force: s.one_euro_force,
                    one_euro_speed: s.one_euro_speed,
                    is_first: s.is_first,
                    is_last_pinned: s.is_last_pinned,
                })
            }
            Ordering::Equal => {
                let pending = self.merger.pending()?;
                let mut pos_oe = self.pos_one_euro;
                let mut force_oe = self.pressure_one_euro;
                let mut speed_oe = self.speed_one_euro;
                let raw_pos = Vec2::new(pending.x, pending.y);
                Some(EffectiveSample {
                    merged: pending,
                    one_euro_pos: pos_oe.filter(raw_pos, pending.timestamp_sec, pending.zoom_scale),
                    one_euro_force: force_oe.filter(pending.force, pending.timestamp_sec),
                    one_euro_speed: speed_oe
                        .filter(pending.raw_speed_screen_pts, pending.timestamp_sec),
                    is_first: self.total_committed == 0,
                    is_last_pinned: false,
                })
            }
            Ordering::Greater => None,
        }
    }

    fn window_bounds(
        &self,
        center_idx: usize,
        center_t: f64,
        half_window_s: f64,
        len: usize,
    ) -> Range<usize> {
        if len == 0 {
            return 0..0;
        }
        if !self.timestamps_monotonic || half_window_s <= 0.0 || !half_window_s.is_finite() {
            return 0..len;
        }

        let mut start = center_idx.min(len - 1);
        while start > 0 {
            let prev_idx = start - 1;
            let in_range = self
                .effective_time_at(prev_idx)
                .is_some_and(|t| center_t - t <= half_window_s);
            if in_range {
                start = prev_idx;
            } else {
                break;
            }
        }

        let mut end = center_idx.saturating_add(1).min(len);
        while end < len {
            let in_range = self
                .effective_time_at(end)
                .is_some_and(|t| t - center_t <= half_window_s);
            if in_range {
                end += 1;
            } else {
                break;
            }
        }
        start..end
    }

    fn effective_time_at(&self, idx: usize) -> Option<f64> {
        let ring_len = self.ring.len();
        match idx.cmp(&ring_len) {
            Ordering::Less => self.ring.get(idx).map(|s| s.merged.timestamp_sec),
            Ordering::Equal => self.merger.pending().map(|p| p.timestamp_sec),
            Ordering::Greater => None,
        }
    }

    fn effective_raw_point_at(&self, idx: usize) -> Option<TimedPoint2D> {
        let ring_len = self.ring.len();
        match idx.cmp(&ring_len) {
            Ordering::Less => self.ring.get(idx).map(|s| TimedPoint2D {
                t: s.merged.timestamp_sec,
                x: s.merged.x,
                y: s.merged.y,
            }),
            Ordering::Equal => self.merger.pending().map(|p| TimedPoint2D {
                t: p.timestamp_sec,
                x: p.x,
                y: p.y,
            }),
            Ordering::Greater => None,
        }
    }

    fn effective_smoothed_pos_at(&self, idx: usize) -> Option<Vec2> {
        let ring_len = self.ring.len();
        if idx < ring_len {
            self.ring.get(idx).map(|s| s.smoothed_pos)
        } else if idx == ring_len && self.pending_clean.is_some() {
            Some(self.pending_pos)
        } else {
            None
        }
    }

    fn evaluate_position_at(&self, idx: usize, effective_len: usize) -> Vec2 {
        let Some(sample) = self.effective_sample_at(idx) else {
            return Vec2::default();
        };
        let raw_pos = Vec2::new(sample.merged.x, sample.merged.y);
        if sample.is_first || sample.is_last_pinned {
            return raw_pos;
        }

        match self.opts.position_mode {
            PositionSmoothing::Off => raw_pos,
            PositionSmoothing::OneEuro => {
                if sample.one_euro_pos.is_finite() {
                    sample.one_euro_pos
                } else {
                    raw_pos
                }
            }
            PositionSmoothing::Window => {
                let bounds = self.window_bounds(
                    idx,
                    sample.merged.timestamp_sec,
                    self.pos_window.half_window_s(),
                    effective_len,
                );
                let iter = bounds.filter_map(|k| self.effective_raw_point_at(k));
                let smoothed =
                    self.pos_window
                        .smooth_vec2_iter(sample.merged.timestamp_sec, raw_pos, iter);
                if smoothed.is_finite() {
                    smoothed
                } else {
                    raw_pos
                }
            }
            PositionSmoothing::Fit => {
                let bounds = self.window_bounds(
                    idx,
                    sample.merged.timestamp_sec,
                    self.pos_fit.half_window_s(),
                    effective_len,
                );
                let iter = bounds.filter_map(|k| self.effective_raw_point_at(k));
                let smoothed =
                    self.pos_fit
                        .evaluate_iter(sample.merged.timestamp_sec, raw_pos, iter);
                if smoothed.is_finite() {
                    smoothed
                } else {
                    raw_pos
                }
            }
        }
    }

    fn evaluate_force_at(&self, idx: usize, effective_len: usize) -> f64 {
        let Some(sample) = self.effective_sample_at(idx) else {
            return 0.0;
        };
        let raw_force = sample.merged.force;
        let out = match self.opts.pressure_mode {
            ScalarSmoothing::Off => raw_force,
            ScalarSmoothing::OneEuro => sample.one_euro_force,
            ScalarSmoothing::Window => {
                let bounds = self.window_bounds(
                    idx,
                    sample.merged.timestamp_sec,
                    self.pressure_window.half_window_s(),
                    effective_len,
                );
                let ring_len = self.ring.len();
                let iter = bounds.filter_map(|k| match k.cmp(&ring_len) {
                    Ordering::Less => self.ring.get(k).map(|s| TimedScalar {
                        t: s.merged.timestamp_sec,
                        value: s.merged.force,
                    }),
                    Ordering::Equal => self.merger.pending().map(|p| TimedScalar {
                        t: p.timestamp_sec,
                        value: p.force,
                    }),
                    Ordering::Greater => None,
                });
                self.pressure_window.smooth_scalar_iter(
                    sample.merged.timestamp_sec,
                    raw_force,
                    iter,
                )
            }
        };
        if out.is_finite() {
            out
        } else if raw_force.is_finite() {
            raw_force
        } else {
            0.0
        }
    }

    fn evaluate_speed_at(&self, idx: usize, effective_len: usize) -> f64 {
        let Some(sample) = self.effective_sample_at(idx) else {
            return 0.0;
        };
        let raw_speed = sample.merged.raw_speed_screen_pts;
        let out = match self.opts.speed_mode {
            ScalarSmoothing::Off => raw_speed,
            ScalarSmoothing::OneEuro => sample.one_euro_speed,
            ScalarSmoothing::Window => {
                let bounds = self.window_bounds(
                    idx,
                    sample.merged.timestamp_sec,
                    self.speed_window.half_window_s(),
                    effective_len,
                );
                let ring_len = self.ring.len();
                let iter = bounds.filter_map(|k| match k.cmp(&ring_len) {
                    Ordering::Less => self.ring.get(k).map(|s| TimedScalar {
                        t: s.merged.timestamp_sec,
                        value: s.merged.raw_speed_screen_pts,
                    }),
                    Ordering::Equal => self.merger.pending().map(|p| TimedScalar {
                        t: p.timestamp_sec,
                        value: p.raw_speed_screen_pts,
                    }),
                    Ordering::Greater => None,
                });
                self.speed_window
                    .smooth_scalar_iter(sample.merged.timestamp_sec, raw_speed, iter)
            }
        };
        if out.is_finite() {
            out.max(0.0)
        } else {
            0.0
        }
    }

    fn evaluate_velocity_at(&self, idx: usize, effective_len: usize, speed_mag: f64) -> (f32, f32) {
        if !speed_mag.is_finite() || speed_mag <= 0.0 || effective_len < 2 {
            return (0.0, 0.0);
        }

        let dir_vec = if idx > 0 && idx + 1 < effective_len {
            let prev = self.effective_smoothed_pos_at(idx - 1);
            let next = self.effective_smoothed_pos_at(idx + 1);
            let cur = self.effective_smoothed_pos_at(idx);
            match (prev, cur, next) {
                (Some(p), Some(c), Some(n)) => {
                    safe_normalize(n - p).or_else(|| safe_normalize(c - p))
                }
                _ => None,
            }
        } else if idx > 0 {
            match (
                self.effective_smoothed_pos_at(idx - 1),
                self.effective_smoothed_pos_at(idx),
            ) {
                (Some(p), Some(c)) => safe_normalize(c - p),
                _ => None,
            }
        } else if idx + 1 < effective_len {
            match (
                self.effective_smoothed_pos_at(idx),
                self.effective_smoothed_pos_at(idx + 1),
            ) {
                (Some(c), Some(n)) => safe_normalize(n - c),
                _ => None,
            }
        } else {
            None
        };

        let Some(unit) = dir_vec else {
            return (0.0, 0.0);
        };
        let vel = unit.scale(speed_mag);
        (finite_f32(vel.x), finite_f32(vel.y))
    }

    fn recompute_unfrozen_and_pending(&mut self) {
        let ring_len = self.ring.len();
        let effective_len = self.effective_len();
        if effective_len == 0 {
            self.pending_clean = None;
            return;
        }

        let start = self.first_unfrozen.min(ring_len);

        // Pass 1: update smoothed position, force, and scalar speed for all unfrozen + pending items.
        for idx in start..ring_len {
            let pos = self.evaluate_position_at(idx, effective_len);
            let force = self.evaluate_force_at(idx, effective_len);
            let speed = self.evaluate_speed_at(idx, effective_len);
            if let Some(slot) = self.ring.get_mut(idx) {
                slot.smoothed_pos = pos;
                slot.smoothed_speed = speed;
                slot.clean.x = finite_f32(pos.x);
                slot.clean.y = finite_f32(pos.y);
                slot.clean.force = finite_f32(force);
                slot.clean.radius = self.default_radius;
                slot.clean.altitude = finite_f32(slot.merged.altitude);
                slot.clean.azimuth = finite_f32(slot.merged.azimuth);
                slot.clean.roll_angle = finite_f32(slot.merged.roll_angle);
            }
        }

        if let Some(pending) = self.merger.pending() {
            let idx = ring_len;
            let pos = self.evaluate_position_at(idx, effective_len);
            let force = self.evaluate_force_at(idx, effective_len);
            let speed = self.evaluate_speed_at(idx, effective_len);
            self.pending_pos = pos;
            self.pending_speed = speed;
            let mut flags = 0_u32;
            if (pending.flags & touch_flags::ESTIMATED_FORCE) != 0 {
                flags |= CLEAN_FLAG_PENDING_FORCE;
            }
            self.pending_clean = Some(CleanSample {
                x: finite_f32(pos.x),
                y: finite_f32(pos.y),
                vx: 0.0,
                vy: 0.0,
                force: finite_f32(force),
                radius: self.default_radius,
                altitude: finite_f32(pending.altitude),
                azimuth: finite_f32(pending.azimuth),
                roll_angle: finite_f32(pending.roll_angle),
                flags,
            });
        } else {
            self.pending_clean = None;
        }

        // Pass 2: compute finite analytic velocity vectors (vx, vy) from the updated smoothed
        // positions and smoothed speed magnitude.
        for idx in start..ring_len {
            let speed = self.ring.get(idx).map_or(0.0, |s| s.smoothed_speed);
            let (vx, vy) = self.evaluate_velocity_at(idx, effective_len, speed);
            if let Some(slot) = self.ring.get_mut(idx) {
                slot.clean.vx = vx;
                slot.clean.vy = vy;
            }
        }

        if self.pending_clean.is_some() {
            let (vx, vy) = self.evaluate_velocity_at(ring_len, effective_len, self.pending_speed);
            if let Some(ref mut clean) = self.pending_clean {
                clean.vx = vx;
                clean.vy = vy;
            }
        }
    }

    fn freeze_ready_samples(&mut self, forced_frozen: usize) -> usize {
        let mut newly_frozen = forced_frozen;
        if !self.has_committed_time {
            return newly_frozen;
        }
        let h_max = self.max_half_window_s();
        let ring_len = self.ring.len();

        while self.first_unfrozen < ring_len {
            let ready = self
                .ring
                .get(self.first_unfrozen)
                .is_some_and(|slot| self.max_committed_time_s >= slot.merged.timestamp_sec + h_max);
            if !ready {
                break;
            }
            if let Some(slot) = self.ring.get_mut(self.first_unfrozen) {
                slot.frozen = true;
                slot.clean.flags |= CLEAN_FLAG_FROZEN;
                let clean = slot.clean;
                push_bounded(&mut self.out_buf, clean);
                newly_frozen += 1;
            }
            self.first_unfrozen += 1;
        }

        newly_frozen
    }

    fn rebuild_live_slice(&mut self, newly_frozen_count: usize) -> CleanOutputSlice<'_> {
        let live_start = self.out_buf.len();
        for idx in self.first_unfrozen..self.ring.len() {
            if let Some(slot) = self.ring.get(idx) {
                push_bounded(&mut self.out_buf, slot.clean);
            }
        }
        if let Some(pending) = self.pending_clean {
            push_bounded(&mut self.out_buf, pending);
        }
        let total = self.out_buf.len();
        CleanOutputSlice {
            newly_frozen_range: 0..newly_frozen_count.min(live_start),
            live_tail_range: live_start..total,
            samples: self.out_buf.as_slice(),
        }
    }

    fn refresh_out_buf_live_tail(&mut self) {
        self.out_buf.clear();
        for idx in self.first_unfrozen..self.ring.len() {
            if let Some(slot) = self.ring.get(idx) {
                push_bounded(&mut self.out_buf, slot.clean);
            }
        }
        if let Some(pending) = self.pending_clean {
            push_bounded(&mut self.out_buf, pending);
        }
    }

    fn replay_pressure_one_euro(&mut self) {
        self.pressure_one_euro.reset();
        let ring_len = self.ring.len();
        for idx in 0..ring_len {
            let sample = self
                .ring
                .get(idx)
                .map(|s| (s.merged.force, s.merged.timestamp_sec));
            if let Some((force, t)) = sample {
                let filtered = self.pressure_one_euro.filter(force, t);
                if let Some(slot) = self.ring.get_mut(idx) {
                    slot.one_euro_force = filtered;
                }
            }
        }
    }
}

fn apply_force_to_merged(merged: &mut MergedSample, update: ForceUpdate) {
    merged.force = f64::from(update.real_force);
    merged.altitude = f64::from(update.real_altitude);
    merged.azimuth = f64::from(update.real_azimuth);
    if (update.update_flags & force_update_flags::FORCE_FINAL) != 0 {
        merged.flags &= !touch_flags::ESTIMATED_FORCE;
    }
    if (update.update_flags & force_update_flags::ALTITUDE_FINAL) != 0 {
        merged.flags &= !touch_flags::ESTIMATED_ALTITUDE;
    }
}

#[inline]
fn push_bounded<T>(buf: &mut Vec<T>, item: T) {
    if buf.len() < buf.capacity() {
        buf.push(item);
    }
}

#[inline]
fn finite_f32(v: f64) -> f32 {
    if !v.is_finite() {
        return 0.0;
    }
    let clamped = clamp(v, -f64::from(f32::MAX), f64::from(f32::MAX));
    let narrowed = clamped as f32;
    if narrowed.is_finite() {
        narrowed
    } else {
        0.0
    }
}
