//! Dynamic width evaluation, delayed force reconciliation, dual nib physics, and `85°/75°`
//! cone-angle protection (`T-003`).
//!
//! Orchestrates:
//! - [`reconcile::ForceReconciler`]: `120 ms` delayed real-force wait barrier, fixed `128`-slot
//!   open-addressed lookup table (zero `HashMap`), monotonic freeze frontier, and `chunk_size = 48`
//!   finalized chunk emission.
//! - [`model`]: 4-source dynamic width curves (`Force`, `Speed` + `growIn`, `ForceAndSpeed`, `Nib`)
//!   and synthetic speed-to-force fallback for finger/mouse input.
//! - [`nib`]: Dual nib physics (`DownStroke` vs. `BroadEdge`) with Apple Pencil Pro `roll_angle`.
//! - [`cone_guard`]: Spatial rate limiter (`|dw/ds| <= 0.30 pt/pt`), forward `85°` cone guard,
//!   and backward `75°` pen-lift tail adjustment (`eps = 2e-4 pt`).
//!
//! All internal buffers are pre-allocated once inside [`WidthStage::new`]; subsequent hot-path
//! calls perform zero heap allocations and never panic.

pub mod cone_guard;
pub mod model;
pub mod nib;
pub mod reconcile;

use core::f64::consts::{FRAC_PI_2, PI, TAU};

use ink_contracts::{CleanSample, StrokePoint};

use crate::clean::{CLEAN_FLAG_FROZEN, CLEAN_FLAG_PENDING_FORCE};
pub use crate::options::{NibRule, WidthOptions, WidthSource};
use crate::vec2::{clamp, hypot};
use crate::{force_update_flags, ForceUpdate, InkError, TouchInputKind};

pub use cone_guard::{
    back_adjust_tail, clamp_radius_cone, clamp_width_rate, segment_distance,
    DEFAULT_BACK_ADJUST_EPS, DEFAULT_CONE_BACKWARD_DEG, DEFAULT_CONE_FORWARD_DEG,
    DEFAULT_MAX_WIDTH_DERIVATIVE,
};
pub use model::{
    compute_target_width_pt, effective_normalized_force, force_and_speed_multiplier,
    force_multiplier, grow_in_factor, speed_multiplier, synthetic_finger_force, WidthEvalInput,
    WidthPreset, PRESET_CALM, PRESET_EXPRESSIVE, PRESET_MEDIUM,
};
pub use nib::{
    effective_nib_angle_rad, nib_multiplier, stroke_direction_rad, DIRECTION_EPSILON_SQ,
};
pub use reconcile::{
    ForceReconciler, FrozenChunkRange, PendingForceMap, ReconcileMetrics, ReconcileOutcome,
    DEFAULT_PENDING_FORCE_CAPACITY,
};

/// Pre-allocated fixed capacity of [`WidthStage`] contiguous buffers (~4.2 s at 240 Hz).
pub const WIDTH_BUFFER_CAPACITY: usize = 1024;

/// Default `CleanStage` lookahead window duration (`30 ms`) used when [`WidthStage`] runs
/// standalone without an external `clean_frozen_count`.
pub const DEFAULT_CLEAN_FREEZE_WINDOW_S: f64 = 0.030;

/// Per-sample metadata accompanying a [`CleanSample`] submitted to [`WidthStage`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct WidthSampleMeta {
    /// Monotonic sample timestamp in seconds.
    pub timestamp_s: f64,
    /// Input device classification (`Stylus`, `Finger`, `Mouse`, or `Trackpad`).
    pub input_kind: TouchInputKind,
    /// Maximum reportable stylus force (`1.0` for normalized force; `<= 0.0` triggers finger curve).
    pub max_force: f64,
    /// Apple Pencil `estimationUpdateIndex` (`0` if no delayed force update is expected).
    pub estimation_update_index: u64,
    /// Whether this sample still awaits a delayed real stylus force update.
    pub awaits_force: bool,
    /// Whether [`CleanSample::roll_angle`] carries a valid hardware Apple Pencil Pro barrel roll.
    pub has_roll: bool,
    /// Whether [`crate::CleanStage`] has already frozen this sample (`>= 30 ms` lookahead met).
    pub clean_frozen: bool,
}

impl Default for WidthSampleMeta {
    fn default() -> Self {
        Self {
            timestamp_s: 0.0,
            input_kind: TouchInputKind::Stylus,
            max_force: 1.0,
            estimation_update_index: 0,
            awaits_force: false,
            has_roll: false,
            clean_frozen: false,
        }
    }
}

/// Outcome of applying a delayed [`ForceUpdate`] to [`WidthStage`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum WidthUpdateOutcome {
    /// Force update matched an unfrozen sample and re-evaluated the unfrozen tail from `dirty_from`.
    Reconciled {
        /// Global sequence index of the updated sample.
        sample_seq_id: usize,
        /// First global sequence index whose width/radius was re-evaluated.
        dirty_from: usize,
    },
    /// Force update matched an already-frozen sample and was dropped to keep chunks immutable.
    LateDropped {
        /// Global sequence index of the already-frozen sample.
        sample_seq_id: usize,
    },
    /// `estimation_update_index` was `0` or did not match any tracked sample.
    UnknownIndex,
}

/// A finalized chunk of pre-baked 24-byte [`StrokePoint`] samples ready for GPU upload or codec use.
#[derive(Copy, Clone, Debug)]
pub struct FrozenChunkSlice<'a> {
    /// Global sequence range `[start_seq, start_seq + len)` covered by this chunk.
    pub range: FrozenChunkRange,
    /// Contiguous slice of pre-baked [`StrokePoint`] samples.
    pub points: &'a [StrokePoint],
}

/// Summary returned by [`WidthStage::finish`] and [`WidthStage::finish_with_tip_radius`].
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct WidthFinishResult {
    /// Lowest global sequence index modified by backward `75°` tail adjustment.
    pub dirty_from: usize,
    /// Total logical stroke points processed during the stroke.
    pub total_points: usize,
    /// Monotonic frozen point count after finalization (equals `total_points`).
    pub frozen_point_count: usize,
}

#[derive(Copy, Clone, Debug, Default)]
struct WidthSampleRecord {
    timestamp_s: f64,
    input_kind: u8,
    max_force: f64,
    raw_force: f64,
    speed_pts: f64,
    cum_arc_len_pt: f64,
    direction_rad: f64,
    roll_angle_rad: f64,
    dt_micros: u32,
    awaits_force: bool,
    has_roll: bool,
    clean_frozen: bool,
}

/// Packs stylus tilt angles (`altitude` in `[0, PI/2]`, `azimuth` in `[-PI, PI]`,
/// `roll_angle` in `[0, 2*PI)`) into the canonical 32-bit `StrokePoint::tilt_packed` layout
/// (`altitude_u10 | azimuth_u11 << 10 | roll_u11 << 21`).
#[must_use]
pub fn pack_tilt(altitude_rad: f32, azimuth_rad: f32, roll_angle_rad: f32) -> u32 {
    let alt = if altitude_rad.is_finite() {
        clamp(f64::from(altitude_rad) / FRAC_PI_2, 0.0, 1.0)
    } else {
        0.0
    };
    let az = if azimuth_rad.is_finite() {
        let wrapped = (f64::from(azimuth_rad) + PI).rem_euclid(TAU);
        clamp(wrapped / TAU, 0.0, 1.0)
    } else {
        0.5
    };
    let roll = if roll_angle_rad.is_finite() {
        let wrapped = f64::from(roll_angle_rad).rem_euclid(TAU);
        clamp(wrapped / TAU, 0.0, 1.0)
    } else {
        0.0
    };

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let alt_q = ((alt * 1023.0).round() as u32) & 0x3FF;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let az_q = ((az * 2047.0).round() as u32) & 0x7FF;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let roll_q = ((roll * 2047.0).round() as u32) & 0x7FF;

    alt_q | (az_q << 10) | (roll_q << 21)
}

/// Unpacks a canonical 32-bit `StrokePoint::tilt_packed` value into
/// `(altitude_rad, azimuth_rad, roll_angle_rad)`.
#[must_use]
pub fn unpack_tilt(packed: u32) -> (f32, f32, f32) {
    let alt_q = f64::from(packed & 0x3FF) / 1023.0;
    let az_q = f64::from((packed >> 10) & 0x7FF) / 2047.0;
    let roll_q = f64::from((packed >> 21) & 0x7FF) / 2047.0;

    let altitude = (alt_q * FRAC_PI_2) as f32;
    let azimuth = (az_q * TAU - PI) as f32;
    let roll = (roll_q * TAU) as f32;
    (altitude, azimuth, roll)
}

/// Builds a canonical 24-byte pre-baked [`StrokePoint`] from a [`CleanSample`], computed width,
/// normalized force, and delta timestamp in microseconds.
#[must_use]
pub fn clean_sample_to_stroke_point(
    sample: &CleanSample,
    width_pt: f64,
    norm_force: f64,
    dt_micros: u32,
) -> StrokePoint {
    let safe_force = if norm_force.is_finite() {
        clamp(norm_force, 0.0, 1.0)
    } else {
        0.0
    };
    StrokePoint {
        x: finite_f32(f64::from(sample.x)),
        y: finite_f32(f64::from(sample.y)),
        width: finite_f32(width_pt.max(0.0)),
        force: finite_f32(safe_force),
        tilt_packed: pack_tilt(sample.altitude, sample.azimuth, sample.roll_angle),
        dt_micros,
    }
}

/// Zero-allocation dynamic width, delayed force reconciliation, nib physics, and cone-guard stage.
///
/// Pre-allocates all contiguous internal buffers once in [`WidthStage::new`] and automatically
/// compacts frozen prefixes on arbitrarily long strokes without reallocating heap memory.
#[derive(Debug)]
pub struct WidthStage {
    opts: WidthOptions,
    reconciler: ForceReconciler,
    cone_guard_enabled: bool,
    external_clean_freeze: bool,
    clean_freeze_window_s: f64,
    base_seq: usize,
    latest_timestamp_s: f64,
    has_timestamp: bool,
    records: Vec<WidthSampleRecord>,
    radii: Vec<f64>,
    positions: Vec<(f64, f64)>,
    clean_samples: Vec<CleanSample>,
    points: Vec<StrokePoint>,
}

impl WidthStage {
    /// Constructs a new [`WidthStage`] and pre-allocates all hot-path internal buffers once.
    #[must_use]
    pub fn new(opts: WidthOptions) -> Self {
        Self {
            reconciler: ForceReconciler::from_options(&opts),
            opts,
            cone_guard_enabled: true,
            external_clean_freeze: false,
            clean_freeze_window_s: DEFAULT_CLEAN_FREEZE_WINDOW_S,
            base_seq: 0,
            latest_timestamp_s: 0.0,
            has_timestamp: false,
            records: Vec::with_capacity(WIDTH_BUFFER_CAPACITY),
            radii: Vec::with_capacity(WIDTH_BUFFER_CAPACITY),
            positions: Vec::with_capacity(WIDTH_BUFFER_CAPACITY),
            clean_samples: Vec::with_capacity(WIDTH_BUFFER_CAPACITY),
            points: Vec::with_capacity(WIDTH_BUFFER_CAPACITY),
        }
    }

    /// Resets per-stroke state in place while preserving all pre-allocated buffer capacities.
    pub fn reset(&mut self) {
        self.reconciler.reset();
        self.base_seq = 0;
        self.latest_timestamp_s = 0.0;
        self.has_timestamp = false;
        self.records.clear();
        self.radii.clear();
        self.positions.clear();
        self.clean_samples.clear();
        self.points.clear();
    }

    /// Updates [`WidthOptions`] and reconciler settings in place with zero heap allocation.
    pub fn reconfigure(&mut self, opts: WidthOptions) {
        self.opts = opts;
        self.reconciler.reconfigure(&opts);
    }

    /// Enables or disables the `85° / 75°` cone-angle guard (enabled by default).
    pub fn set_cone_guard_enabled(&mut self, enabled: bool) {
        self.cone_guard_enabled = enabled;
    }

    /// Controls whether `clean_frozen_count` is managed externally by [`crate::CleanStage`]
    /// (`true`, used inside [`crate::LiveStrokePipeline`]) or inferred from `meta.clean_frozen`
    /// and the `30 ms` lookahead window (`false`, default for standalone use).
    pub fn set_external_clean_freeze(&mut self, external: bool) {
        self.external_clean_freeze = external;
    }

    /// Sets the lookahead window (seconds) used in standalone mode to decide when a sample has
    /// cleared `CleanStage` smoothing (`0.030 s` by default).
    pub fn set_clean_freeze_window_s(&mut self, window_s: f64) {
        if window_s.is_finite() && window_s >= 0.0 {
            self.clean_freeze_window_s = window_s;
        }
    }

    /// Returns the active [`WidthOptions`] bound to this stage.
    #[must_use]
    pub const fn options(&self) -> &WidthOptions {
        &self.opts
    }

    /// Returns a snapshot of reconciliation and freeze-frontier telemetry metrics.
    #[must_use]
    pub const fn metrics(&self) -> ReconcileMetrics {
        self.reconciler.metrics()
    }

    /// Returns a shared reference to the underlying [`ForceReconciler`].
    #[must_use]
    pub const fn reconciler(&self) -> &ForceReconciler {
        &self.reconciler
    }

    /// Returns the total logical number of samples processed in the current stroke.
    #[must_use]
    pub fn total_points(&self) -> usize {
        self.base_seq.saturating_add(self.records.len())
    }

    /// Returns the global sequence index of element `0` currently retained in internal buffers.
    #[must_use]
    pub const fn base_seq(&self) -> usize {
        self.base_seq
    }

    /// Returns the number of samples currently retained in the contiguous internal buffers.
    #[must_use]
    pub fn buffered_len(&self) -> usize {
        self.records.len()
    }

    /// Returns the monotonic frozen point count (`<= total_points()`).
    #[must_use]
    pub const fn frozen_point_count(&self) -> usize {
        self.reconciler.frozen_point_count()
    }

    /// Returns the contiguous slice of retained [`CleanSample`]s with computed `radius` values.
    #[must_use]
    pub fn clean_samples(&self) -> &[CleanSample] {
        self.clean_samples.as_slice()
    }

    /// Returns the contiguous slice of retained pre-baked 24-byte [`StrokePoint`]s.
    #[must_use]
    pub fn stroke_points(&self) -> &[StrokePoint] {
        self.points.as_slice()
    }

    /// Returns the contiguous slice of retained `f64` radii (`width / 2.0`) in PDF points.
    #[must_use]
    pub fn radii(&self) -> &[f64] {
        self.radii.as_slice()
    }

    /// Looks up the retained [`CleanSample`] for global sequence index `seq`, if still buffered.
    #[must_use]
    pub fn get_clean_sample(&self, seq: usize) -> Option<&CleanSample> {
        let local = seq.checked_sub(self.base_seq)?;
        self.clean_samples.get(local)
    }

    /// Looks up the retained pre-baked [`StrokePoint`] for global sequence index `seq`, if still buffered.
    #[must_use]
    pub fn get_stroke_point(&self, seq: usize) -> Option<&StrokePoint> {
        let local = seq.checked_sub(self.base_seq)?;
        self.points.get(local)
    }

    /// Looks up the retained `f64` radius for global sequence index `seq`, if still buffered.
    #[must_use]
    pub fn get_radius(&self, seq: usize) -> Option<f64> {
        let local = seq.checked_sub(self.base_seq)?;
        self.radii.get(local).copied()
    }

    #[inline]
    fn width_bounds(&self) -> (f64, f64, f64) {
        let base = if self.opts.base_pen_width_pt.is_finite() && self.opts.base_pen_width_pt > 0.0 {
            self.opts.base_pen_width_pt
        } else {
            0.0
        };
        let min_ratio = if self.opts.min_width_ratio.is_finite() && self.opts.min_width_ratio > 0.0
        {
            self.opts.min_width_ratio
        } else {
            0.0
        };
        let max_ratio =
            if self.opts.max_width_ratio.is_finite() && self.opts.max_width_ratio >= min_ratio {
                self.opts.max_width_ratio
            } else {
                min_ratio
            };
        let w_floor = base * min_ratio;
        let w_ceil = base * max_ratio;
        let r_floor = 0.5 * w_floor;
        (w_floor, w_ceil, r_floor)
    }

    fn ensure_capacity_for_one(&mut self) {
        let cap = self.records.capacity().min(WIDTH_BUFFER_CAPACITY);
        if self.records.len() < cap {
            return;
        }

        let frozen = self.reconciler.frozen_point_count();
        let emitted = self.reconciler.emitted_point_count();

        // Prefer compacting only samples that are both frozen and already emitted, keeping at least
        // one frozen anchor sample before the unfrozen tail for forward rate/cone continuity.
        let safe_emitted_limit = frozen.min(emitted).saturating_sub(1);
        let mut drop_count = safe_emitted_limit.saturating_sub(self.base_seq);

        // If chunks have not been drained by the caller, compact up to frozen - 1 instead so
        // long strokes remain strictly zero-allocation.
        if drop_count == 0 {
            let safe_frozen_limit = frozen.saturating_sub(1);
            drop_count = safe_frozen_limit.saturating_sub(self.base_seq);
        }

        // Adversarial guard: if all `WIDTH_BUFFER_CAPACITY` slots are still unfrozen (e.g.
        // identical timestamps across >1024 samples), force-freeze the oldest quarter so we never
        // reallocate or panic.
        if drop_count == 0 {
            let forced_drop = (self.records.len() / 4).max(1);
            let target_frontier = self.base_seq.saturating_add(forced_drop);
            let _ = self.reconciler.freeze_all(target_frontier);
            drop_count = forced_drop;
        }

        let drop_clamped = drop_count.min(self.records.len().saturating_sub(1));
        if drop_clamped > 0 {
            shift_left_in_place(&mut self.records, drop_clamped);
            shift_left_in_place(&mut self.radii, drop_clamped);
            shift_left_in_place(&mut self.positions, drop_clamped);
            shift_left_in_place(&mut self.clean_samples, drop_clamped);
            shift_left_in_place(&mut self.points, drop_clamped);
            self.base_seq = self.base_seq.saturating_add(drop_clamped);
        }
    }

    /// Ingests one [`CleanSample`] alongside its [`WidthSampleMeta`], computes dynamic width,
    /// applies the spatial rate limiter (`|dw/ds| <= 0.30`) and forward `85°` cone guard,
    /// registers pending force reconciliation if needed, and advances the freeze frontier when
    /// running in standalone mode.
    ///
    /// Returns the assigned global sequence index `seq`.
    pub fn push_sample(&mut self, mut sample: CleanSample, meta: WidthSampleMeta) -> usize {
        self.ensure_capacity_for_one();

        let seq = self.total_points();
        let pos = (
            finite_f64(f64::from(sample.x)),
            finite_f64(f64::from(sample.y)),
        );
        let speed_pts = finite_non_neg(hypot(f64::from(sample.vx), f64::from(sample.vy)));
        let timestamp_s = if meta.timestamp_s.is_finite() {
            meta.timestamp_s
        } else if self.has_timestamp {
            self.latest_timestamp_s
        } else {
            0.0
        };

        let (ds, cum_arc_len_pt, direction_rad, dt_micros) =
            if let (Some(&prev_pos), Some(prev_rec)) = (self.positions.last(), self.records.last())
            {
                let step = segment_distance(prev_pos, pos);
                let dir = stroke_direction_rad(
                    pos.0 - prev_pos.0,
                    pos.1 - prev_pos.1,
                    prev_rec.direction_rad,
                );
                let dt_us = compute_dt_micros(prev_rec.timestamp_s, timestamp_s);
                (step, prev_rec.cum_arc_len_pt + step, dir, dt_us)
            } else {
                let fallback = self.opts.nib_angle_deg.to_radians();
                let dir =
                    stroke_direction_rad(f64::from(sample.vx), f64::from(sample.vy), fallback);
                (0.0, 0.0, dir, 0)
            };

        let awaits_force = meta.awaits_force || (sample.flags & CLEAN_FLAG_PENDING_FORCE) != 0;
        let clean_frozen = meta.clean_frozen || (sample.flags & CLEAN_FLAG_FROZEN) != 0;
        if awaits_force {
            sample.flags |= CLEAN_FLAG_PENDING_FORCE;
        }

        let record = WidthSampleRecord {
            timestamp_s,
            input_kind: meta.input_kind as u8,
            max_force: meta.max_force,
            raw_force: finite_f64(f64::from(sample.force)),
            speed_pts,
            cum_arc_len_pt,
            direction_rad,
            roll_angle_rad: finite_f64(f64::from(sample.roll_angle)),
            dt_micros,
            awaits_force,
            has_roll: meta.has_roll,
            clean_frozen,
        };

        let prev_radius = self.radii.last().copied();
        let (radius, norm_force) = self.evaluate_radius_for_record(&record, ds, prev_radius);
        sample.radius = finite_f32(radius);
        let point = clean_sample_to_stroke_point(&sample, 2.0 * radius, norm_force, dt_micros);

        push_within_cap(&mut self.records, record);
        push_within_cap(&mut self.radii, radius);
        push_within_cap(&mut self.positions, pos);
        push_within_cap(&mut self.clean_samples, sample);
        push_within_cap(&mut self.points, point);

        if awaits_force && meta.estimation_update_index != 0 {
            let _ = self
                .reconciler
                .register_pending(meta.estimation_update_index, seq);
        }

        if self.has_timestamp {
            if timestamp_s > self.latest_timestamp_s {
                self.latest_timestamp_s = timestamp_s;
            }
        } else {
            self.latest_timestamp_s = timestamp_s;
            self.has_timestamp = true;
        }

        if !self.external_clean_freeze {
            let clean_frozen_est = self.compute_standalone_clean_frozen_count();
            let _ = self.advance_freeze_frontier(clean_frozen_est, self.latest_timestamp_s);
        }

        seq
    }

    /// Updates an unfrozen sample at global index `seq` in place (used by [`crate::LiveStrokePipeline`]
    /// as [`crate::CleanStage`] refines smoothed coordinates/force in its lookahead window).
    ///
    /// Strictly refuses to mutate any sample `< frozen_point_count()`. Call
    /// [`WidthStage::recompute_unfrozen_from`] after a batch of updates to refresh widths.
    pub fn update_unfrozen_sample(
        &mut self,
        seq: usize,
        sample: CleanSample,
        meta: Option<WidthSampleMeta>,
    ) -> bool {
        if seq < self.reconciler.frozen_point_count() {
            return false;
        }
        let Some(local) = seq.checked_sub(self.base_seq) else {
            return false;
        };
        if local >= self.records.len() {
            return false;
        }

        let pos = (
            finite_f64(f64::from(sample.x)),
            finite_f64(f64::from(sample.y)),
        );
        let speed_pts = finite_non_neg(hypot(f64::from(sample.vx), f64::from(sample.vy)));

        if let Some(pos_slot) = self.positions.get_mut(local) {
            *pos_slot = pos;
        }
        if let Some(clean_slot) = self.clean_samples.get_mut(local) {
            let prev_radius = clean_slot.radius;
            *clean_slot = sample;
            clean_slot.radius = prev_radius;
        }
        if let Some(rec) = self.records.get_mut(local) {
            rec.raw_force = finite_f64(f64::from(sample.force));
            rec.speed_pts = speed_pts;
            rec.roll_angle_rad = finite_f64(f64::from(sample.roll_angle));

            if let Some(m) = meta {
                if m.timestamp_s.is_finite() {
                    rec.timestamp_s = m.timestamp_s;
                    if self.has_timestamp {
                        if m.timestamp_s > self.latest_timestamp_s {
                            self.latest_timestamp_s = m.timestamp_s;
                        }
                    } else {
                        self.latest_timestamp_s = m.timestamp_s;
                        self.has_timestamp = true;
                    }
                }
                rec.input_kind = m.input_kind as u8;
                rec.max_force = m.max_force;
                rec.awaits_force = m.awaits_force;
                rec.has_roll = m.has_roll;
                rec.clean_frozen = m.clean_frozen;
                if m.awaits_force && m.estimation_update_index != 0 {
                    let _ = self
                        .reconciler
                        .register_pending(m.estimation_update_index, seq);
                }
            }
        }
        true
    }

    /// Re-evaluates arc length, travel direction, target width, spatial rate clamp, and forward
    /// `85°` cone guard across all unfrozen samples starting at `max(start_seq, frozen_point_count())`.
    ///
    /// Strictly NEVER mutates any sample `< frozen_point_count()`.
    pub fn recompute_unfrozen_from(&mut self, start_seq: usize) {
        let frozen = self.reconciler.frozen_point_count();
        let effective_start = start_seq.max(frozen);
        let total = self.total_points();
        if effective_start >= total {
            return;
        }
        let start_local = effective_start.saturating_sub(self.base_seq);
        let len = self.records.len();
        let fallback_dir = self.opts.nib_angle_deg.to_radians();

        for local in start_local..len {
            let Some(&cur_pos) = self.positions.get(local) else {
                break;
            };

            let (ds, cum_arc, dir, dt_us, prev_r) = if local > 0 {
                let Some(&prev_pos) = self.positions.get(local - 1) else {
                    break;
                };
                let Some(prev_rec) = self.records.get(local - 1).copied() else {
                    break;
                };
                let Some(&prev_radius) = self.radii.get(local - 1) else {
                    break;
                };
                let cur_ts = self
                    .records
                    .get(local)
                    .map_or(prev_rec.timestamp_s, |r| r.timestamp_s);
                let step = segment_distance(prev_pos, cur_pos);
                let d = stroke_direction_rad(
                    cur_pos.0 - prev_pos.0,
                    cur_pos.1 - prev_pos.1,
                    prev_rec.direction_rad,
                );
                let dt = compute_dt_micros(prev_rec.timestamp_s, cur_ts);
                (
                    step,
                    prev_rec.cum_arc_len_pt + step,
                    d,
                    dt,
                    Some(prev_radius),
                )
            } else {
                let dir = self.clean_samples.get(local).map_or(fallback_dir, |s| {
                    stroke_direction_rad(f64::from(s.vx), f64::from(s.vy), fallback_dir)
                });
                (0.0, 0.0, dir, 0, None)
            };

            let rec_copy = if let Some(rec) = self.records.get_mut(local) {
                rec.cum_arc_len_pt = cum_arc;
                rec.direction_rad = dir;
                rec.dt_micros = dt_us;
                *rec
            } else {
                break;
            };

            let (radius, norm_force) = self.evaluate_radius_for_record(&rec_copy, ds, prev_r);

            if let Some(r_slot) = self.radii.get_mut(local) {
                *r_slot = radius;
            }
            if let Some(clean_slot) = self.clean_samples.get_mut(local) {
                clean_slot.radius = finite_f32(radius);
                if rec_copy.awaits_force {
                    clean_slot.flags |= CLEAN_FLAG_PENDING_FORCE;
                } else {
                    clean_slot.flags &= !CLEAN_FLAG_PENDING_FORCE;
                }
                let updated_pt =
                    clean_sample_to_stroke_point(clean_slot, 2.0 * radius, norm_force, dt_us);
                if let Some(pt_slot) = self.points.get_mut(local) {
                    *pt_slot = updated_pt;
                }
            }
        }
    }

    /// Advances the monotonic freeze frontier using `clean_frozen_count` and `latest_timestamp_s`,
    /// enforcing the `120 ms` `real_force_wait_s` barrier for samples still awaiting real force.
    ///
    /// Marks newly frozen [`CleanSample`]s with [`CLEAN_FLAG_FROZEN`] and returns the updated
    /// `frozen_point_count`.
    pub fn advance_freeze_frontier(
        &mut self,
        clean_frozen_count: usize,
        latest_timestamp_s: f64,
    ) -> usize {
        if latest_timestamp_s.is_finite() {
            if self.has_timestamp {
                if latest_timestamp_s > self.latest_timestamp_s {
                    self.latest_timestamp_s = latest_timestamp_s;
                }
            } else {
                self.latest_timestamp_s = latest_timestamp_s;
                self.has_timestamp = true;
            }
        }

        let prev_frozen = self.reconciler.frozen_point_count();
        let total = self.total_points();
        let base = self.base_seq;
        let records = &self.records;

        let new_frozen = self.reconciler.compute_freeze_frontier(
            total,
            clean_frozen_count,
            self.latest_timestamp_s,
            |seq| {
                let local = seq.checked_sub(base)?;
                let rec = records.get(local)?;
                Some((rec.timestamp_s, rec.awaits_force))
            },
        );

        if new_frozen > prev_frozen {
            let start_local = prev_frozen.saturating_sub(self.base_seq);
            let end_local = new_frozen
                .saturating_sub(self.base_seq)
                .min(self.clean_samples.len());
            for local in start_local..end_local {
                if let Some(clean) = self.clean_samples.get_mut(local) {
                    clean.flags |= CLEAN_FLAG_FROZEN;
                }
            }
        }

        new_frozen
    }

    /// Reconciles a delayed [`ForceUpdate`], re-evaluating the unfrozen tail from the updated
    /// sample forward without ever touching already-frozen samples.
    ///
    /// Returns [`InkError::InvalidInput`] if any float field in `update` is non-finite.
    pub fn apply_force_update(
        &mut self,
        update: ForceUpdate,
    ) -> Result<WidthUpdateOutcome, InkError> {
        self.apply_force_update_with_clean_sync(update, |_| None)
    }

    /// Reconciles a delayed [`ForceUpdate`] while optionally pulling force-window-smoothed
    /// replacements from [`crate::CleanStage`] for unfrozen neighboring samples.
    pub fn apply_force_update_with_clean_sync(
        &mut self,
        update: ForceUpdate,
        synced_force_for_seq: impl Fn(usize) -> Option<f32>,
    ) -> Result<WidthUpdateOutcome, InkError> {
        if !update.real_force.is_finite()
            || !update.real_altitude.is_finite()
            || !update.real_azimuth.is_finite()
        {
            return Err(InkError::InvalidInput);
        }

        match self.reconciler.apply_update(update.estimation_update_index) {
            ReconcileOutcome::UnknownIndex => Ok(WidthUpdateOutcome::UnknownIndex),
            ReconcileOutcome::LateDropped { sample_seq_id } => {
                Ok(WidthUpdateOutcome::LateDropped { sample_seq_id })
            }
            ReconcileOutcome::Resolved { sample_seq_id } => {
                let frozen = self.reconciler.frozen_point_count();
                if sample_seq_id < frozen {
                    return Ok(WidthUpdateOutcome::LateDropped { sample_seq_id });
                }

                let force_final = (update.update_flags & force_update_flags::FORCE_FINAL) != 0;
                if let Some(local) = sample_seq_id.checked_sub(self.base_seq) {
                    if let Some(rec) = self.records.get_mut(local) {
                        rec.raw_force = f64::from(update.real_force);
                        if force_final {
                            rec.awaits_force = false;
                        }
                    }
                    if let Some(clean) = self.clean_samples.get_mut(local) {
                        clean.force = update.real_force;
                        clean.altitude = update.real_altitude;
                        clean.azimuth = update.real_azimuth;
                        if force_final {
                            clean.flags &= !CLEAN_FLAG_PENDING_FORCE;
                        }
                    }
                }

                // If the update was non-final, re-register pending so a later final update resolves.
                if !force_final {
                    let _ = self
                        .reconciler
                        .register_pending(update.estimation_update_index, sample_seq_id);
                }

                // Refresh any unfrozen neighbors smoothed by CleanStage's ±20.5 ms force window.
                let mut dirty_from = sample_seq_id.max(frozen);
                let total = self.total_points();
                for seq in frozen..total {
                    if let Some(smoothed_force) = synced_force_for_seq(seq) {
                        if smoothed_force.is_finite() {
                            if let Some(local) = seq.checked_sub(self.base_seq) {
                                if let Some(rec) = self.records.get_mut(local) {
                                    rec.raw_force = f64::from(smoothed_force);
                                }
                                if let Some(clean) = self.clean_samples.get_mut(local) {
                                    clean.force = smoothed_force;
                                }
                                dirty_from = dirty_from.min(seq);
                            }
                        }
                    }
                }

                self.recompute_unfrozen_from(dirty_from);

                if !self.external_clean_freeze {
                    let clean_frozen_est = self.compute_standalone_clean_frozen_count();
                    let _ = self.advance_freeze_frontier(clean_frozen_est, self.latest_timestamp_s);
                }

                Ok(WidthUpdateOutcome::Reconciled {
                    sample_seq_id,
                    dirty_from,
                })
            }
        }
    }

    /// Finalizes the active stroke on pen-lift: runs backward `75°` cone-angle tail adjustment
    /// (`back_adjust_tail`, `eps = 2e-4`) strictly over the unfrozen tail (`>= frozen_point_count`),
    /// syncs pre-baked `StrokePoint.width` & `CleanSample.radius`, and freezes all remaining samples.
    pub fn finish(&mut self) -> WidthFinishResult {
        self.finish_internal(None)
    }

    /// Finalizes the active stroke with an explicit pen-lift tip radius (clamped to `[r_floor, r_ceil]`)
    /// applied to the final unfrozen sample before running backward `75°` [`back_adjust_tail`].
    pub fn finish_with_tip_radius(&mut self, tip_radius: f64) -> WidthFinishResult {
        self.finish_internal(Some(tip_radius))
    }

    fn finish_internal(&mut self, tip_radius_override: Option<f64>) -> WidthFinishResult {
        let total = self.total_points();
        let prev_frozen = self.reconciler.frozen_point_count();
        let local_frozen = prev_frozen
            .saturating_sub(self.base_seq)
            .min(self.radii.len());
        let (_w_floor, w_ceil, r_floor) = self.width_bounds();
        let r_ceil = 0.5 * w_ceil;

        let mut dirty_local = self.radii.len();

        if let Some(tip_r) = tip_radius_override {
            if let Some(last_idx) = self.radii.len().checked_sub(1) {
                if last_idx >= local_frozen {
                    let clamped_tip = if tip_r.is_finite() {
                        clamp(tip_r, r_floor, r_ceil)
                    } else {
                        r_floor
                    };
                    if let Some(r_slot) = self.radii.get_mut(last_idx) {
                        *r_slot = clamped_tip;
                        dirty_local = dirty_local.min(last_idx);
                    }
                }
            }
        }

        if self.cone_guard_enabled && self.radii.len() >= 2 && local_frozen < self.radii.len() {
            let back_dirty = back_adjust_tail(
                self.radii.as_mut_slice(),
                self.positions.as_slice(),
                local_frozen,
                self.opts.cone_backward_deg,
                self.opts.back_adjust_eps,
                r_floor,
            );
            dirty_local = dirty_local.min(back_dirty);
        }

        let sync_start = dirty_local.min(self.radii.len());
        for local in sync_start..self.radii.len() {
            if let Some(&r) = self.radii.get(local) {
                if let Some(clean) = self.clean_samples.get_mut(local) {
                    clean.radius = finite_f32(r);
                }
                if let Some(pt) = self.points.get_mut(local) {
                    pt.width = finite_f32(2.0 * r);
                }
            }
        }

        let frozen_after = self.reconciler.freeze_all(total);
        for local in local_frozen..self.clean_samples.len() {
            if let Some(clean) = self.clean_samples.get_mut(local) {
                clean.flags |= CLEAN_FLAG_FROZEN;
            }
        }

        WidthFinishResult {
            dirty_from: self.base_seq.saturating_add(sync_start),
            total_points: total,
            frozen_point_count: frozen_after,
        }
    }

    /// Pops the next finalized fixed-size chunk (`chunk_size = 48`) of pre-baked [`StrokePoint`]s,
    /// if enough frozen points are available.
    pub fn pop_frozen_chunk(&mut self) -> Option<FrozenChunkSlice<'_>> {
        let range = self.reconciler.pop_ready_chunk()?;
        self.slice_for_chunk_range(range)
    }

    /// Flushes any remaining un-emitted points as a final finalized chunk on stroke end.
    pub fn flush_final_chunk(&mut self) -> Option<FrozenChunkSlice<'_>> {
        let total = self.total_points();
        let range = self.reconciler.flush_final_chunk(total)?;
        self.slice_for_chunk_range(range)
    }

    fn slice_for_chunk_range(&self, range: FrozenChunkRange) -> Option<FrozenChunkSlice<'_>> {
        let local_start = range.start_seq.checked_sub(self.base_seq)?;
        let local_end = local_start.checked_add(range.len)?;
        let slice = self.points.get(local_start..local_end)?;
        Some(FrozenChunkSlice {
            range,
            points: slice,
        })
    }

    fn compute_standalone_clean_frozen_count(&self) -> usize {
        let base = self.base_seq;
        let mut count = self.reconciler.frozen_point_count().max(base);
        let total = self.total_points();

        while count < total {
            let Some(local) = count.checked_sub(base) else {
                break;
            };
            let Some(rec) = self.records.get(local) else {
                break;
            };
            let clean_ready = rec.clean_frozen
                || (self.has_timestamp
                    && (self.latest_timestamp_s - rec.timestamp_s) >= self.clean_freeze_window_s);
            if clean_ready {
                count += 1;
            } else {
                break;
            }
        }
        count
    }

    fn evaluate_radius_for_record(
        &self,
        rec: &WidthSampleRecord,
        ds: f64,
        prev_radius: Option<f64>,
    ) -> (f64, f64) {
        let input_kind = TouchInputKind::from_u8(rec.input_kind).unwrap_or(TouchInputKind::Stylus);
        let norm_force = effective_normalized_force(
            rec.raw_force,
            rec.max_force,
            input_kind,
            rec.speed_pts,
            &self.opts,
        );
        let eval_input = WidthEvalInput {
            raw_force: rec.raw_force,
            max_force: rec.max_force,
            input_kind,
            speed_pts: rec.speed_pts,
            cum_arc_len_pt: rec.cum_arc_len_pt,
            direction_rad: rec.direction_rad,
            roll_angle_rad: rec.roll_angle_rad,
            has_roll: rec.has_roll,
        };

        let (w_floor, w_ceil, r_floor) = self.width_bounds();
        let r_ceil = 0.5 * w_ceil;
        let target_w = compute_target_width_pt(&eval_input, &self.opts);

        let radius = if let Some(prev_r) = prev_radius {
            let prev_w = 2.0 * prev_r;
            let w_rate = clamp_width_rate(
                prev_w,
                target_w,
                ds,
                self.opts.max_width_derivative,
                w_floor,
                w_ceil,
            );
            let r_rate = (0.5 * w_rate).max(r_floor);
            let r_guarded = if self.cone_guard_enabled {
                clamp_radius_cone(prev_r, r_rate, ds, self.opts.cone_forward_deg, r_floor)
            } else {
                r_rate
            };
            clamp(r_guarded, r_floor, r_ceil)
        } else {
            let clamped_w = clamp(target_w, w_floor, w_ceil);
            clamp(0.5 * clamped_w, r_floor, r_ceil)
        };

        (radius, norm_force)
    }
}

#[inline]
fn compute_dt_micros(prev_ts: f64, cur_ts: f64) -> u32 {
    if !prev_ts.is_finite() || !cur_ts.is_finite() {
        return 0;
    }
    let dt_s = (cur_ts - prev_ts).max(0.0);
    let micros = (dt_s * 1_000_000.0).round();
    if !micros.is_finite() || micros <= 0.0 {
        return 0;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let clamped = clamp(micros, 0.0, f64::from(u32::MAX)) as u32;
    clamped
}

#[inline]
fn push_within_cap<T>(vec: &mut Vec<T>, item: T) {
    if vec.len() < vec.capacity() {
        vec.push(item);
    }
}

fn shift_left_in_place<T: Copy>(vec: &mut Vec<T>, count: usize) {
    let len = vec.len();
    if count == 0 || len == 0 {
        return;
    }
    if count >= len {
        vec.clear();
        return;
    }
    let new_len = len - count;
    for dst_idx in 0..new_len {
        let src_val = vec.get(dst_idx + count).copied();
        if let (Some(val), Some(dst)) = (src_val, vec.get_mut(dst_idx)) {
            *dst = val;
        }
    }
    vec.truncate(new_len);
}

#[inline]
fn finite_f64(v: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

#[inline]
fn finite_non_neg(v: f64) -> f64 {
    if v.is_finite() && v > 0.0 {
        v
    } else {
        0.0
    }
}

#[inline]
fn finite_f32(v: f64) -> f32 {
    if !v.is_finite() {
        return 0.0;
    }
    let clamped = clamp(v, -f64::from(f32::MAX), f64::from(f32::MAX));
    #[allow(clippy::cast_possible_truncation)]
    let narrowed = clamped as f32;
    if narrowed.is_finite() {
        narrowed
    } else {
        0.0
    }
}
