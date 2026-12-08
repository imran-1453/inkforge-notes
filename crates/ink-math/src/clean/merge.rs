//! Zoom-invariant screen-space sample merging and raw speed estimation (`T-002`, Spec §4.A & §4.B).
//!
//! Absorbs micro-jitter clusters within `merge_spacing_screen_pt` (default `0.2 pt`) while
//! enforcing `merge_time_limit_s` (default `100 ms`) so stationary pen holds never stall.
//! All operations execute on the stack with zero heap allocations and zero panics.

use ink_contracts::RawTouchSample;

use crate::vec2::hypot;
use crate::{force_update_flags, touch_flags, ForceUpdate, InkError, TouchPhase};

/// Hard lower bound on timestamp deltas (seconds) to make division by zero impossible.
const ABS_MIN_DT_S: f64 = 1e-6;

/// Consolidated sample emitted by [`SampleMerger`] in double precision.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct MergedSample {
    /// Merged page-space horizontal coordinate (centroid of cluster).
    pub x: f64,
    /// Merged page-space vertical coordinate (centroid of cluster).
    pub y: f64,
    /// Merged stylus force (authoritative real force or cluster maximum).
    pub force: f64,
    /// Stylus altitude angle in radians.
    pub altitude: f64,
    /// Stylus azimuth angle in radians.
    pub azimuth: f64,
    /// Apple Pencil Pro barrel roll angle in radians.
    pub roll_angle: f64,
    /// Latest timestamp in seconds among samples in this merged cluster.
    pub timestamp_sec: f64,
    /// Viewport zoom scale (`screen_pt / page_pt`, strictly positive).
    pub zoom_scale: f64,
    /// Zoom-invariant raw screen-space speed (`pt/s`; `0.0` for the first emitted sample).
    pub raw_speed_screen_pts: f64,
    /// Pending estimation reconciliation index preserved for delayed force updates (`0` if none).
    pub estimation_update_index: u64,
    /// Raw [`TouchPhase`] discriminant encoded as `u8`.
    pub phase: u8,
    /// Raw [`crate::TouchInputKind`] discriminant encoded as `u8`.
    pub input_kind: u8,
    /// Bitmask of [`crate::touch_flags`] values.
    pub flags: u16,
    /// Number of raw samples combined into this emitted sample (`>= 1`).
    pub merged_count: u32,
    /// `true` when this sample is a pinned stroke endpoint (`Began` or `Ended`).
    pub is_endpoint: bool,
}

/// Outcome returned by [`SampleMerger::push`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum MergeOutcome {
    /// Sample was buffered into the active merge cluster; no sample emitted yet.
    Merged,
    /// A single finalized sample was emitted.
    Emitted(MergedSample),
    /// Two finalized samples were emitted in order (e.g. flushed cluster followed by `Ended`).
    EmittedTwo(MergedSample, MergedSample),
    /// Sample was intentionally ignored (`TouchPhase::Predicted` or `touch_flags::HOVER`).
    Ignored,
}

#[derive(Copy, Clone, Debug)]
struct ActiveCluster {
    anchor_x: f64,
    anchor_y: f64,
    anchor_t: f64,
    sum_x: f64,
    sum_y: f64,
    count: u32,
    force: f64,
    altitude: f64,
    azimuth: f64,
    roll_angle: f64,
    timestamp_sec: f64,
    zoom_scale: f64,
    estimation_update_index: u64,
    phase: u8,
    input_kind: u8,
    flags: u16,
}

impl ActiveCluster {
    fn from_raw(sample: RawTouchSample) -> Self {
        let x = f64::from(sample.x);
        let y = f64::from(sample.y);
        Self {
            anchor_x: x,
            anchor_y: y,
            anchor_t: sample.timestamp_sec,
            sum_x: x,
            sum_y: y,
            count: 1,
            force: f64::from(sample.force),
            altitude: f64::from(sample.altitude),
            azimuth: f64::from(sample.azimuth),
            roll_angle: f64::from(sample.roll_angle),
            timestamp_sec: sample.timestamp_sec,
            zoom_scale: f64::from(sample.zoom_scale),
            estimation_update_index: sample.estimation_update_index,
            phase: sample.phase,
            input_kind: sample.input_kind,
            flags: sample.flags,
        }
    }

    fn merge_raw(&mut self, sample: RawTouchSample) {
        let x = f64::from(sample.x);
        let y = f64::from(sample.y);
        let new_force = f64::from(sample.force);
        let new_altitude = f64::from(sample.altitude);
        let new_azimuth = f64::from(sample.azimuth);
        let new_roll = f64::from(sample.roll_angle);

        self.sum_x += x;
        self.sum_y += y;
        self.count = self.count.saturating_add(1);
        self.timestamp_sec = self.timestamp_sec.max(sample.timestamp_sec);
        self.zoom_scale = f64::from(sample.zoom_scale);
        self.phase = sample.phase;
        self.input_kind = sample.input_kind;

        // Force merging: prefer real (non-estimated) force over estimated; otherwise keep max.
        let cur_est_force = (self.flags & touch_flags::ESTIMATED_FORCE) != 0;
        let new_est_force = (sample.flags & touch_flags::ESTIMATED_FORCE) != 0;
        if cur_est_force && !new_est_force {
            self.force = new_force;
            self.flags &= !touch_flags::ESTIMATED_FORCE;
        } else if !cur_est_force && new_est_force {
            // Keep existing authoritative real force.
        } else {
            self.force = self.force.max(new_force);
        }

        // Preserve non-zero estimation_update_index so delayed reconciliation still matches.
        if sample.estimation_update_index != 0 {
            self.estimation_update_index = sample.estimation_update_index;
        }

        // Altitude / azimuth: prefer real over estimated; otherwise take latest.
        let cur_est_alt = (self.flags & touch_flags::ESTIMATED_ALTITUDE) != 0;
        let new_est_alt = (sample.flags & touch_flags::ESTIMATED_ALTITUDE) != 0;
        if cur_est_alt && !new_est_alt {
            self.altitude = new_altitude;
            self.azimuth = new_azimuth;
            self.flags &= !touch_flags::ESTIMATED_ALTITUDE;
        } else if !cur_est_alt && new_est_alt {
            // Keep existing real altitude/azimuth.
        } else {
            self.altitude = new_altitude;
            self.azimuth = new_azimuth;
        }

        // Preserve barrel roll if supplied on this sample.
        if (sample.flags & touch_flags::HAS_ROLL) != 0 {
            self.roll_angle = new_roll;
            self.flags |= touch_flags::HAS_ROLL;
        } else if (self.flags & touch_flags::HAS_ROLL) == 0 {
            self.roll_angle = new_roll;
        }

        if (sample.flags & touch_flags::RULER_GUIDED) != 0 {
            self.flags |= touch_flags::RULER_GUIDED;
        }
    }

    fn centroid(&self) -> (f64, f64) {
        let denom = f64::from(self.count.max(1));
        (self.sum_x / denom, self.sum_y / denom)
    }
}

#[derive(Copy, Clone, Debug)]
struct LastEmitted {
    x: f64,
    y: f64,
    timestamp_sec: f64,
}

/// Zoom-invariant screen-space sample merger with stationary dwell timeout protection.
#[derive(Debug, Clone)]
pub struct SampleMerger {
    merge_spacing_screen_pt: f64,
    merge_time_limit_s: f64,
    min_dt_s: f64,
    active: Option<ActiveCluster>,
    last_emitted: Option<LastEmitted>,
}

impl SampleMerger {
    /// Creates a new [`SampleMerger`] with the given screen-space spacing threshold (pt),
    /// maximum cluster dwell duration (s), and minimum timestamp delta clamp (s).
    #[must_use]
    pub fn new(merge_spacing_screen_pt: f64, merge_time_limit_s: f64, min_dt_s: f64) -> Self {
        let spacing = if merge_spacing_screen_pt.is_finite() && merge_spacing_screen_pt >= 0.0 {
            merge_spacing_screen_pt
        } else {
            0.0
        };
        let time_limit = if merge_time_limit_s.is_finite() && merge_time_limit_s > 0.0 {
            merge_time_limit_s
        } else {
            0.0
        };
        let dt_floor = if min_dt_s.is_finite() && min_dt_s > ABS_MIN_DT_S {
            min_dt_s
        } else {
            ABS_MIN_DT_S
        };

        Self {
            merge_spacing_screen_pt: spacing,
            merge_time_limit_s: time_limit,
            min_dt_s: dt_floor,
            active: None,
            last_emitted: None,
        }
    }

    /// Resets all active cluster and velocity history state while retaining thresholds.
    pub fn reset(&mut self) {
        self.active = None;
        self.last_emitted = None;
    }

    /// Ingests a raw 240 Hz sample, returning either a merge absorption, emitted sample(s),
    /// ignored status (`Predicted` / `HOVER`), or [`InkError::InvalidInput`] on non-finite input
    /// or `zoom_scale <= 0.0`.
    pub fn push(&mut self, sample: RawTouchSample) -> Result<MergeOutcome, InkError> {
        Self::validate_raw(&sample)?;

        if sample.phase == TouchPhase::Predicted as u8 || (sample.flags & touch_flags::HOVER) != 0 {
            return Ok(MergeOutcome::Ignored);
        }

        let is_endpoint =
            sample.phase == TouchPhase::Began as u8 || sample.phase == TouchPhase::Ended as u8;
        if is_endpoint {
            return Ok(self.push_endpoint(sample));
        }

        let x = f64::from(sample.x);
        let y = f64::from(sample.y);
        let zoom = f64::from(sample.zoom_scale);

        if let Some(cluster) = &mut self.active {
            let d_screen = zoom * hypot(x - cluster.anchor_x, y - cluster.anchor_y);
            let elapsed = sample.timestamp_sec - cluster.anchor_t;
            if d_screen < self.merge_spacing_screen_pt && elapsed < self.merge_time_limit_s {
                cluster.merge_raw(sample);
                return Ok(MergeOutcome::Merged);
            }

            let emitted = self.flush_active_cluster();
            self.active = Some(ActiveCluster::from_raw(sample));
            if let Some(prev_cluster) = emitted {
                return Ok(MergeOutcome::Emitted(prev_cluster));
            }
            return Ok(MergeOutcome::Merged);
        }

        self.active = Some(ActiveCluster::from_raw(sample));
        Ok(MergeOutcome::Merged)
    }

    /// Flushes and finalizes any pending merge cluster, advancing the internal speed history.
    pub fn flush(&mut self) -> Option<MergedSample> {
        self.flush_active_cluster()
    }

    /// Returns a read-only preview of the currently buffered merge cluster without consuming it.
    #[must_use]
    pub fn pending(&self) -> Option<MergedSample> {
        let cluster = self.active.as_ref()?;
        Some(self.materialize_cluster(cluster, false))
    }

    /// Reconciles delayed real force/tilt data into the currently pending cluster when
    /// `estimation_update_index` matches. Returns `true` if the pending cluster was updated.
    pub fn patch_pending_force(&mut self, update: ForceUpdate) -> bool {
        if update.estimation_update_index == 0
            || !update.real_force.is_finite()
            || !update.real_altitude.is_finite()
            || !update.real_azimuth.is_finite()
        {
            return false;
        }

        if let Some(cluster) = &mut self.active {
            if cluster.estimation_update_index == update.estimation_update_index {
                cluster.force = f64::from(update.real_force);
                cluster.altitude = f64::from(update.real_altitude);
                cluster.azimuth = f64::from(update.real_azimuth);
                if (update.update_flags & force_update_flags::FORCE_FINAL) != 0 {
                    cluster.flags &= !touch_flags::ESTIMATED_FORCE;
                }
                if (update.update_flags & force_update_flags::ALTITUDE_FINAL) != 0 {
                    cluster.flags &= !touch_flags::ESTIMATED_ALTITUDE;
                }
                return true;
            }
        }
        false
    }

    fn validate_raw(sample: &RawTouchSample) -> Result<(), InkError> {
        let valid = sample.x.is_finite()
            && sample.y.is_finite()
            && sample.force.is_finite()
            && sample.altitude.is_finite()
            && sample.azimuth.is_finite()
            && sample.roll_angle.is_finite()
            && sample.timestamp_sec.is_finite()
            && sample.zoom_scale.is_finite()
            && sample.zoom_scale > 0.0;
        if !valid {
            return Err(InkError::InvalidInput);
        }
        Ok(())
    }

    fn push_endpoint(&mut self, sample: RawTouchSample) -> MergeOutcome {
        let flushed = self.flush_active_cluster();
        let endpoint = self.emit_single_raw(sample, true);
        if let Some(prev) = flushed {
            MergeOutcome::EmittedTwo(prev, endpoint)
        } else {
            MergeOutcome::Emitted(endpoint)
        }
    }

    fn flush_active_cluster(&mut self) -> Option<MergedSample> {
        let cluster = self.active.take()?;
        let merged = self.materialize_cluster(&cluster, false);
        self.last_emitted = Some(LastEmitted {
            x: merged.x,
            y: merged.y,
            timestamp_sec: merged.timestamp_sec,
        });
        Some(merged)
    }

    fn emit_single_raw(&mut self, sample: RawTouchSample, is_endpoint: bool) -> MergedSample {
        let cluster = ActiveCluster::from_raw(sample);
        let merged = self.materialize_cluster(&cluster, is_endpoint);
        self.last_emitted = Some(LastEmitted {
            x: merged.x,
            y: merged.y,
            timestamp_sec: merged.timestamp_sec,
        });
        merged
    }

    fn materialize_cluster(&self, cluster: &ActiveCluster, is_endpoint: bool) -> MergedSample {
        let (x, y) = cluster.centroid();
        let raw_speed_screen_pts =
            self.compute_raw_speed(x, y, cluster.timestamp_sec, cluster.zoom_scale);
        MergedSample {
            x,
            y,
            force: cluster.force,
            altitude: cluster.altitude,
            azimuth: cluster.azimuth,
            roll_angle: cluster.roll_angle,
            timestamp_sec: cluster.timestamp_sec,
            zoom_scale: cluster.zoom_scale,
            raw_speed_screen_pts,
            estimation_update_index: cluster.estimation_update_index,
            phase: cluster.phase,
            input_kind: cluster.input_kind,
            flags: cluster.flags,
            merged_count: cluster.count,
            is_endpoint,
        }
    }

    fn compute_raw_speed(&self, x: f64, y: f64, timestamp_sec: f64, zoom_scale: f64) -> f64 {
        let Some(prev) = self.last_emitted else {
            return 0.0;
        };
        let dt = (timestamp_sec - prev.timestamp_sec)
            .max(self.min_dt_s)
            .max(ABS_MIN_DT_S);
        let dist = hypot(x - prev.x, y - prev.y);
        let speed = (zoom_scale * dist) / dt;
        if speed.is_finite() {
            speed
        } else {
            0.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw_sample(x: f32, y: f32, t: f64, phase: TouchPhase, zoom: f32) -> RawTouchSample {
        RawTouchSample {
            x,
            y,
            force: 0.35,
            altitude: 1.1,
            azimuth: 0.25,
            roll_angle: 0.0,
            timestamp_sec: t,
            estimation_update_index: 0,
            phase: phase as u8,
            input_kind: crate::TouchInputKind::Stylus as u8,
            flags: touch_flags::NONE,
            zoom_scale: zoom,
        }
    }

    #[test]
    fn merge_stationary_pen_timeout() {
        let mut merger = SampleMerger::new(0.2, 0.100, 1e-6);

        let began = raw_sample(10.0, 20.0, 0.0, TouchPhase::Began, 1.0);
        assert!(matches!(merger.push(began), Ok(MergeOutcome::Emitted(_))));

        // Hold stylus within 0.05 pt (< 0.2 pt) for 250 ms at 240 Hz (~4.167 ms step).
        let mut emitted_during_hold = 0usize;
        let dt = 1.0 / 240.0;
        for step in 1..=60 {
            let t = f64::from(step) * dt;
            let jitter_x = if step % 2 == 0 { 0.02_f32 } else { -0.02_f32 };
            let s = raw_sample(10.0 + jitter_x, 20.0, t, TouchPhase::Moved, 1.0);
            match merger.push(s) {
                Ok(MergeOutcome::Emitted(m)) => {
                    assert!(m.merged_count >= 1);
                    assert!(m.raw_speed_screen_pts.is_finite());
                    emitted_during_hold += 1;
                }
                Ok(MergeOutcome::Merged) => {}
                other => {
                    assert!(
                        matches!(other, Ok(MergeOutcome::Emitted(_) | MergeOutcome::Merged)),
                        "unexpected merge outcome during stationary hold: {other:?}"
                    );
                }
            }
        }

        assert!(
            emitted_during_hold >= 2,
            "expected >= 2 emitted samples during 250 ms stationary hold, got {emitted_during_hold}"
        );
        assert!(merger.flush().is_some());
        assert!(merger.flush().is_none());
    }

    #[test]
    fn merge_zoom_invariance() {
        // High zoom (4.0): 0.1 pt page move == 0.4 pt screen move (>= 0.2 pt) -> NOT merged.
        let mut zoomed_in = SampleMerger::new(0.2, 0.100, 1e-6);
        assert_eq!(
            zoomed_in.push(raw_sample(0.0, 0.0, 0.004, TouchPhase::Moved, 4.0)),
            Ok(MergeOutcome::Merged)
        );
        let outcome_in = zoomed_in.push(raw_sample(0.1, 0.0, 0.008, TouchPhase::Moved, 4.0));
        assert!(
            matches!(outcome_in, Ok(MergeOutcome::Emitted(_))),
            "expected unmerged emission at zoom 4.0, got {outcome_in:?}"
        );
        if let Ok(MergeOutcome::Emitted(first)) = outcome_in {
            assert_eq!(first.merged_count, 1);
            assert!((first.x - 0.0).abs() < 1e-6);
        }
        let second = zoomed_in.flush().expect("second sample should be pending");
        assert_eq!(second.merged_count, 1);
        assert!((second.x - 0.1).abs() < 1e-6);
        // Raw screen speed: 4.0 * 0.1 / 0.004 = 100.0 pt/s
        assert!((second.raw_speed_screen_pts - 100.0).abs() < 1e-4);

        // Low zoom (0.5): 0.3 pt page move == 0.15 pt screen move (< 0.2 pt) -> MERGED.
        let mut zoomed_out = SampleMerger::new(0.2, 0.100, 1e-6);
        assert_eq!(
            zoomed_out.push(raw_sample(0.0, 0.0, 0.004, TouchPhase::Moved, 0.5)),
            Ok(MergeOutcome::Merged)
        );
        assert_eq!(
            zoomed_out.push(raw_sample(0.3, 0.0, 0.008, TouchPhase::Moved, 0.5)),
            Ok(MergeOutcome::Merged)
        );
        let merged = zoomed_out
            .flush()
            .expect("merged cluster should flush cleanly");
        assert_eq!(merged.merged_count, 2);
        assert!((merged.x - 0.15).abs() < 1e-6);
        assert!((merged.timestamp_sec - 0.008).abs() < 1e-12);
    }

    #[test]
    fn merge_preserves_began_and_ended_endpoints() {
        let mut merger = SampleMerger::new(0.2, 0.100, 1e-6);

        // Began is emitted immediately and never merged.
        let began_out = merger.push(raw_sample(1.0, 2.0, 0.0, TouchPhase::Began, 1.0));
        assert!(
            matches!(began_out, Ok(MergeOutcome::Emitted(_))),
            "expected Emitted for Began, got {began_out:?}"
        );
        if let Ok(MergeOutcome::Emitted(b)) = began_out {
            assert!(b.is_endpoint);
            assert_eq!(b.phase, TouchPhase::Began as u8);
            assert_eq!(b.merged_count, 1);
            assert!((b.x - 1.0).abs() < 1e-12);
            assert!((b.y - 2.0).abs() < 1e-12);
            assert!((b.raw_speed_screen_pts - 0.0).abs() < 1e-12);
        }

        // Two close Moved samples form a pending cluster (distance < 0.2 pt).
        assert_eq!(
            merger.push(raw_sample(1.02, 2.0, 0.004, TouchPhase::Moved, 1.0)),
            Ok(MergeOutcome::Merged)
        );
        assert_eq!(
            merger.push(raw_sample(1.06, 2.0, 0.008, TouchPhase::Moved, 1.0)),
            Ok(MergeOutcome::Merged)
        );

        // Ended within 0.01 pt of cluster must still emit BOTH the flushed cluster and Ended.
        let ended_out = merger.push(raw_sample(1.07, 2.0, 0.012, TouchPhase::Ended, 1.0));
        assert!(
            matches!(ended_out, Ok(MergeOutcome::EmittedTwo(_, _))),
            "expected EmittedTwo on Ended with pending cluster, got {ended_out:?}"
        );
        if let Ok(MergeOutcome::EmittedTwo(flushed, ended)) = ended_out {
            assert!(!flushed.is_endpoint);
            assert_eq!(flushed.merged_count, 2);
            assert!((flushed.x - 1.04).abs() < 1e-6);

            assert!(ended.is_endpoint);
            assert_eq!(ended.phase, TouchPhase::Ended as u8);
            assert_eq!(ended.merged_count, 1);
            assert!((ended.x - 1.07).abs() < 1e-6);
            assert!(ended.raw_speed_screen_pts.is_finite());
        }
        assert!(merger.pending().is_none());
    }

    #[test]
    fn merge_handles_duplicate_timestamps_and_rejects_nan() {
        let mut merger = SampleMerger::new(0.2, 0.100, 1e-6);

        // Reject NaN / ±Inf / zoom <= 0 without mutating state.
        let base = raw_sample(5.0, 6.0, 1.0, TouchPhase::Moved, 1.0);
        let invalid_cases = [
            RawTouchSample {
                x: f32::NAN,
                ..base
            },
            RawTouchSample {
                y: f32::INFINITY,
                ..base
            },
            RawTouchSample {
                force: f32::NEG_INFINITY,
                ..base
            },
            RawTouchSample {
                timestamp_sec: f64::NAN,
                ..base
            },
            RawTouchSample {
                zoom_scale: 0.0,
                ..base
            },
            RawTouchSample {
                zoom_scale: -2.0,
                ..base
            },
        ];
        for bad in invalid_cases {
            assert_eq!(merger.push(bad), Err(InkError::InvalidInput));
            assert!(merger.pending().is_none());
        }

        // Duplicate and backwards timestamps must clamp dt >= 1e-6 and stay finite.
        assert!(matches!(
            merger.push(raw_sample(0.0, 0.0, 1.0, TouchPhase::Began, 1.0)),
            Ok(MergeOutcome::Emitted(_))
        ));
        assert_eq!(
            merger.push(raw_sample(10.0, 0.0, 1.0, TouchPhase::Moved, 1.0)),
            Ok(MergeOutcome::Merged)
        );
        // Backwards timestamp and large spatial step forces flush of the duplicate-t cluster.
        let out = merger.push(raw_sample(20.0, 0.0, 0.5, TouchPhase::Ended, 1.0));
        assert!(
            matches!(out, Ok(MergeOutcome::EmittedTwo(_, _))),
            "expected EmittedTwo for duplicate/backwards timestamps, got {out:?}"
        );
        if let Ok(MergeOutcome::EmittedTwo(first, second)) = out {
            assert!(first.raw_speed_screen_pts.is_finite());
            assert!((first.raw_speed_screen_pts - 10.0 / 1e-6).abs() < 1e-2);
            assert!(second.raw_speed_screen_pts.is_finite());
            assert!((second.raw_speed_screen_pts - 10.0 / 1e-6).abs() < 1e-2);
        }
    }

    #[test]
    fn merge_ignores_predicted_hover_and_patches_pending_force() {
        let mut merger = SampleMerger::new(0.2, 0.100, 1e-6);

        let mut pending_sample = raw_sample(4.0, 5.0, 0.010, TouchPhase::Moved, 1.0);
        pending_sample.force = 0.2;
        pending_sample.estimation_update_index = 77;
        pending_sample.flags = touch_flags::ESTIMATED_FORCE;
        assert_eq!(merger.push(pending_sample), Ok(MergeOutcome::Merged));

        // Predicted and HOVER samples must be ignored without altering the pending cluster.
        let predicted = raw_sample(50.0, 50.0, 0.020, TouchPhase::Predicted, 1.0);
        assert_eq!(merger.push(predicted), Ok(MergeOutcome::Ignored));

        let mut hover = raw_sample(60.0, 60.0, 0.025, TouchPhase::Moved, 1.0);
        hover.flags = touch_flags::HOVER;
        assert_eq!(merger.push(hover), Ok(MergeOutcome::Ignored));

        let preview = merger
            .pending()
            .expect("pending cluster should remain intact");
        assert_eq!(preview.merged_count, 1);
        assert_eq!(preview.estimation_update_index, 77);
        assert_ne!(preview.flags & touch_flags::ESTIMATED_FORCE, 0);

        // Non-matching or non-finite ForceUpdate returns false without mutating.
        assert!(!merger.patch_pending_force(ForceUpdate {
            estimation_update_index: 99,
            real_force: 0.8,
            real_altitude: 1.0,
            real_azimuth: 0.5,
            update_flags: force_update_flags::FORCE_FINAL,
        }));
        assert!(!merger.patch_pending_force(ForceUpdate {
            estimation_update_index: 77,
            real_force: f32::NAN,
            real_altitude: 1.0,
            real_azimuth: 0.5,
            update_flags: force_update_flags::FORCE_FINAL,
        }));

        // Matching ForceUpdate patches the pending cluster in place.
        assert!(merger.patch_pending_force(ForceUpdate {
            estimation_update_index: 77,
            real_force: 0.85,
            real_altitude: 0.9,
            real_azimuth: 0.4,
            update_flags: force_update_flags::FORCE_FINAL,
        }));

        let flushed = merger.flush().expect("patched cluster should flush");
        assert!((flushed.force - 0.85).abs() < 1e-6);
        assert!((flushed.altitude - 0.9).abs() < 1e-6);
        assert!((flushed.azimuth - 0.4).abs() < 1e-6);
        assert_eq!(flushed.flags & touch_flags::ESTIMATED_FORCE, 0);

        merger.reset();
        assert!(merger.pending().is_none());
    }
}
