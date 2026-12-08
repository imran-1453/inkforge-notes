//! Core zero-allocation live stroke state machine (`T-001` foundation for `T-002`..`T-005`).
//!
//! All pre-allocated hot-path scratch memory is reserved once inside [`LiveStrokePipeline::new`].
//! Subsequent calls to [`LiveStrokePipeline::begin_stroke`], [`LiveStrokePipeline::push_sample`],
//! [`LiveStrokePipeline::apply_force_update`], [`LiveStrokePipeline::end_stroke`], and
//! [`LiveStrokePipeline::cancel_stroke`] perform zero heap allocations and never panic.

use ink_contracts::{BrushConfigC, CleanSample, RawTouchSample};

use crate::arena::HotPathScratch;
use crate::options::InkPipelineOptions;
use crate::{force_update_flags, touch_flags, ForceUpdate, InkError, TouchPhase};

/// Bit flag on [`CleanSample::flags`] indicating the sample still awaits real stylus force.
const CLEAN_FLAG_PENDING_FORCE: u32 = 1 << 1;

/// Lifecycle state of a [`LiveStrokePipeline`] instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipelineState {
    /// Ready to accept a new stroke via [`LiveStrokePipeline::begin_stroke`].
    Idle,
    /// Actively ingesting 240 Hz samples and delayed force updates.
    Active,
    /// Most recent stroke was finalized via [`LiveStrokePipeline::end_stroke`].
    Ended,
    /// Most recent stroke was aborted via [`LiveStrokePipeline::cancel_stroke`].
    Cancelled,
}

/// Outcome of submitting a [`RawTouchSample`] to [`LiveStrokePipeline::push_sample`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SamplePushResult {
    /// Sample passed validation and was recorded into the hot-path ring buffers.
    Accepted,
    /// Sample was absorbed into the active screen-space merge cluster (`T-002`).
    Merged,
    /// Sample was intentionally ignored (e.g. `Predicted` or `HOVER` input).
    Ignored,
}

/// Single-threaded, zero-allocation live stroke processing pipeline.
///
/// Owns pre-allocated [`HotPathScratch`] buffers and coordinates the lifecycle between
/// stroke begin, 240 Hz sample ingestion, delayed force updates, and stroke end/cancel.
#[derive(Debug)]
pub struct LiveStrokePipeline {
    options: InkPipelineOptions,
    state: PipelineState,
    stroke_id_lo: u64,
    stroke_id_hi: u64,
    brush: BrushConfigC,
    scratch: HotPathScratch,
    sample_count: u64,
}

impl LiveStrokePipeline {
    /// Validates `options` and constructs a new pipeline with pre-allocated hot-path buffers.
    ///
    /// This is the ONLY entry point that allocates heap memory for scratch buffers.
    pub fn new(options: InkPipelineOptions) -> Result<Self, InkError> {
        options.validate()?;
        Ok(Self {
            options,
            state: PipelineState::Idle,
            stroke_id_lo: 0,
            stroke_id_hi: 0,
            brush: BrushConfigC::default(),
            scratch: HotPathScratch::new(),
            sample_count: 0,
        })
    }

    /// Validates that all floating-point fields of a [`BrushConfigC`] are finite and non-negative
    /// where physically required.
    fn validate_brush(brush: &BrushConfigC) -> Result<(), InkError> {
        let finite = brush.base_width.is_finite()
            && brush.min_width_mul.is_finite()
            && brush.max_width_mul.is_finite()
            && brush.nib_angle_rad.is_finite()
            && brush.nib_thin.is_finite()
            && brush.streamline.is_finite()
            && brush.opacity.is_finite()
            && brush.stamp_spacing.is_finite();
        if !finite
            || brush.base_width < 0.0
            || brush.min_width_mul < 0.0
            || brush.max_width_mul < brush.min_width_mul
            || brush.opacity < 0.0
            || brush.stamp_spacing < 0.0
        {
            return Err(InkError::InvalidInput);
        }
        Ok(())
    }

    /// Validates a [`RawTouchSample`] without panicking or allocating.
    ///
    /// Rejects any `NaN` or `±Inf` floating-point field as well as `zoom_scale <= 0.0`.
    pub fn validate_raw_sample(sample: &RawTouchSample) -> Result<(), InkError> {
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

    /// Starts a new active stroke, resetting scratch buffers in place with zero heap allocation.
    ///
    /// Returns [`InkError::StrokeAlreadyActive`] if a stroke is currently active, or
    /// [`InkError::InvalidInput`] if `brush` contains `NaN`, `±Inf`, or invalid width bounds.
    pub fn begin_stroke(
        &mut self,
        stroke_id_lo: u64,
        stroke_id_hi: u64,
        brush: BrushConfigC,
    ) -> Result<(), InkError> {
        if self.state == PipelineState::Active {
            return Err(InkError::StrokeAlreadyActive);
        }
        Self::validate_brush(&brush)?;

        self.scratch.reset();
        self.stroke_id_lo = stroke_id_lo;
        self.stroke_id_hi = stroke_id_hi;
        self.brush = brush;
        self.sample_count = 0;
        self.state = PipelineState::Active;
        Ok(())
    }

    /// Ingests a single 240 Hz [`RawTouchSample`] with zero heap allocation and zero panics.
    ///
    /// - Rejects calls when no stroke is active with [`InkError::StrokeNotActive`].
    /// - Rejects non-finite floats or `zoom_scale <= 0.0` with [`InkError::InvalidInput`].
    /// - Ignores [`TouchPhase::Predicted`] and [`touch_flags::HOVER`] samples so transient
    ///   predictions never contaminate the committed tail buffers.
    pub fn push_sample(&mut self, sample: RawTouchSample) -> Result<SamplePushResult, InkError> {
        if self.state != PipelineState::Active {
            return Err(InkError::StrokeNotActive);
        }
        Self::validate_raw_sample(&sample)?;

        if sample.phase == TouchPhase::Predicted as u8 || (sample.flags & touch_flags::HOVER) != 0 {
            return Ok(SamplePushResult::Ignored);
        }

        let radius = (self.brush.base_width * 0.5).max(0.0);
        let clean_flags = if (sample.flags & touch_flags::ESTIMATED_FORCE) != 0 {
            CLEAN_FLAG_PENDING_FORCE
        } else {
            0
        };
        let clean = CleanSample {
            x: sample.x,
            y: sample.y,
            vx: 0.0,
            vy: 0.0,
            force: sample.force,
            radius,
            altitude: sample.altitude,
            azimuth: sample.azimuth,
            roll_angle: sample.roll_angle,
            flags: clean_flags,
        };

        let _ = self.scratch.raw_tail.push_overwrite(sample);
        let _ = self.scratch.clean_tail.push_overwrite(clean);
        self.sample_count = self.sample_count.saturating_add(1);
        Ok(SamplePushResult::Accepted)
    }

    /// Applies a delayed real force/tilt update to a matching pending sample in the live tail ring.
    ///
    /// Returns `Ok(true)` if a matching `estimation_update_index` was found and updated in place,
    /// `Ok(false)` if the index is `0` or no longer present in the live tail ring,
    /// `Err(InkError::StrokeNotActive)` if no stroke is active, or `Err(InkError::InvalidInput)`
    /// if any float field in `update` is non-finite.
    pub fn apply_force_update(&mut self, update: ForceUpdate) -> Result<bool, InkError> {
        if self.state != PipelineState::Active {
            return Err(InkError::StrokeNotActive);
        }
        if !update.real_force.is_finite()
            || !update.real_altitude.is_finite()
            || !update.real_azimuth.is_finite()
        {
            return Err(InkError::InvalidInput);
        }
        if update.estimation_update_index == 0 {
            return Ok(false);
        }

        let tail_len = self.scratch.raw_tail.len();
        for idx in 0..tail_len {
            let matched = self
                .scratch
                .raw_tail
                .get(idx)
                .is_some_and(|s| s.estimation_update_index == update.estimation_update_index);
            if matched {
                if let Some(raw) = self.scratch.raw_tail.get_mut(idx) {
                    raw.force = update.real_force;
                    raw.altitude = update.real_altitude;
                    raw.azimuth = update.real_azimuth;
                    if (update.update_flags & force_update_flags::FORCE_FINAL) != 0 {
                        raw.flags &= !touch_flags::ESTIMATED_FORCE;
                    }
                    if (update.update_flags & force_update_flags::ALTITUDE_FINAL) != 0 {
                        raw.flags &= !touch_flags::ESTIMATED_ALTITUDE;
                    }
                }
                if let Some(clean) = self.scratch.clean_tail.get_mut(idx) {
                    clean.force = update.real_force;
                    clean.altitude = update.real_altitude;
                    clean.azimuth = update.real_azimuth;
                    if (update.update_flags & force_update_flags::FORCE_FINAL) != 0 {
                        clean.flags &= !CLEAN_FLAG_PENDING_FORCE;
                    }
                }
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Finalizes the active stroke and transitions to [`PipelineState::Ended`].
    ///
    /// Returns the number of finalized samples retained in the hot-path tail ring, or
    /// [`InkError::StrokeNotActive`] if no stroke is active.
    pub fn end_stroke(&mut self) -> Result<usize, InkError> {
        if self.state != PipelineState::Active {
            return Err(InkError::StrokeNotActive);
        }
        self.state = PipelineState::Ended;
        Ok(self.scratch.clean_tail.len())
    }

    /// Cancels the active stroke and resets scratch buffers in place without deallocating capacity.
    pub fn cancel_stroke(&mut self) {
        self.scratch.reset();
        self.stroke_id_lo = 0;
        self.stroke_id_hi = 0;
        self.sample_count = 0;
        self.state = PipelineState::Cancelled;
    }

    /// Returns the current lifecycle state of the pipeline.
    #[must_use]
    pub const fn state(&self) -> PipelineState {
        self.state
    }

    /// Returns the validated configuration options bound to this pipeline.
    #[must_use]
    pub const fn options(&self) -> &InkPipelineOptions {
        &self.options
    }

    /// Returns the [`BrushConfigC`] associated with the active or most recently started stroke.
    #[must_use]
    pub const fn brush(&self) -> &BrushConfigC {
        &self.brush
    }

    /// Returns the `(stroke_id_lo, stroke_id_hi)` identifier pair of the current stroke.
    #[must_use]
    pub const fn stroke_id(&self) -> (u64, u64) {
        (self.stroke_id_lo, self.stroke_id_hi)
    }

    /// Returns a shared reference to the pre-allocated [`HotPathScratch`] buffers.
    #[must_use]
    pub const fn scratch(&self) -> &HotPathScratch {
        &self.scratch
    }

    /// Returns a mutable reference to the pre-allocated [`HotPathScratch`] buffers.
    pub fn scratch_mut(&mut self) -> &mut HotPathScratch {
        &mut self.scratch
    }

    /// Returns the total number of accepted samples ingested during the current/last stroke.
    #[must_use]
    pub const fn sample_count(&self) -> u64 {
        self.sample_count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_sample(x: f32, y: f32, t: f64) -> RawTouchSample {
        RawTouchSample {
            x,
            y,
            force: 0.35,
            altitude: 1.2,
            azimuth: 0.4,
            roll_angle: 0.0,
            timestamp_sec: t,
            estimation_update_index: 0,
            phase: TouchPhase::Moved as u8,
            input_kind: crate::TouchInputKind::Stylus as u8,
            flags: touch_flags::NONE,
            zoom_scale: 1.0,
        }
    }

    fn valid_brush() -> BrushConfigC {
        BrushConfigC {
            base_width: 3.0,
            min_width_mul: 0.4,
            max_width_mul: 2.02,
            nib_angle_rad: core::f32::consts::FRAC_PI_2,
            nib_thin: 0.6,
            streamline: 0.2,
            opacity: 1.0,
            stamp_spacing: 0.15,
            ..BrushConfigC::default()
        }
    }

    #[test]
    fn nan_and_inf_rejection() {
        let mut pipeline = LiveStrokePipeline::new(InkPipelineOptions::default())
            .expect("default options must build pipeline");
        assert_eq!(pipeline.begin_stroke(1, 2, valid_brush()), Ok(()));

        let base = valid_sample(10.0, 20.0, 1.0);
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
                altitude: f32::NAN,
                ..base
            },
            RawTouchSample {
                azimuth: f32::INFINITY,
                ..base
            },
            RawTouchSample {
                roll_angle: f32::NEG_INFINITY,
                ..base
            },
            RawTouchSample {
                timestamp_sec: f64::INFINITY,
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
                zoom_scale: -1.0,
                ..base
            },
            RawTouchSample {
                zoom_scale: f32::NAN,
                ..base
            },
        ];

        for bad in invalid_cases {
            assert_eq!(
                LiveStrokePipeline::validate_raw_sample(&bad),
                Err(InkError::InvalidInput)
            );
            assert_eq!(pipeline.push_sample(bad), Err(InkError::InvalidInput));
        }

        // Rejected inputs must leave sample count and ring buffers untouched.
        assert_eq!(pipeline.sample_count(), 0);
        assert!(pipeline.scratch().raw_tail.is_empty());

        // Non-finite ForceUpdate must also be rejected cleanly.
        let bad_force_update = ForceUpdate {
            estimation_update_index: 7,
            real_force: f32::NAN,
            real_altitude: 1.0,
            real_azimuth: 0.0,
            update_flags: force_update_flags::FORCE_FINAL,
        };
        assert_eq!(
            pipeline.apply_force_update(bad_force_update),
            Err(InkError::InvalidInput)
        );
    }

    #[test]
    fn pipeline_lifecycle_and_force_reconciliation() {
        let mut pipeline = LiveStrokePipeline::new(InkPipelineOptions::default())
            .expect("default options must build pipeline");

        assert_eq!(pipeline.state(), PipelineState::Idle);
        assert_eq!(
            pipeline.push_sample(valid_sample(0.0, 0.0, 0.0)),
            Err(InkError::StrokeNotActive)
        );
        assert_eq!(pipeline.end_stroke(), Err(InkError::StrokeNotActive));
        assert_eq!(
            pipeline.apply_force_update(ForceUpdate::default()),
            Err(InkError::StrokeNotActive)
        );

        // Invalid brush rejected while staying Idle.
        let mut bad_brush = valid_brush();
        bad_brush.base_width = f32::NAN;
        assert_eq!(
            pipeline.begin_stroke(1, 0, bad_brush),
            Err(InkError::InvalidInput)
        );
        assert_eq!(pipeline.state(), PipelineState::Idle);

        // Begin first stroke.
        assert_eq!(pipeline.begin_stroke(11, 22, valid_brush()), Ok(()));
        assert_eq!(pipeline.state(), PipelineState::Active);
        assert_eq!(pipeline.stroke_id(), (11, 22));
        assert_eq!(
            pipeline.begin_stroke(33, 44, valid_brush()),
            Err(InkError::StrokeAlreadyActive)
        );

        // Push normal sample with pending estimated force.
        let mut est_sample = valid_sample(5.0, 6.0, 0.010);
        est_sample.estimation_update_index = 42;
        est_sample.flags = touch_flags::ESTIMATED_FORCE;
        assert_eq!(
            pipeline.push_sample(est_sample),
            Ok(SamplePushResult::Accepted)
        );

        // Predicted and hover samples are ignored cleanly.
        let mut predicted = valid_sample(7.0, 8.0, 0.014);
        predicted.phase = TouchPhase::Predicted as u8;
        assert_eq!(
            pipeline.push_sample(predicted),
            Ok(SamplePushResult::Ignored)
        );
        let mut hover = valid_sample(9.0, 10.0, 0.018);
        hover.flags = touch_flags::HOVER;
        assert_eq!(pipeline.push_sample(hover), Ok(SamplePushResult::Ignored));
        assert_eq!(pipeline.sample_count(), 1);

        // Delayed force update reconciles matching index and ignores unknown/zero index.
        let update = ForceUpdate {
            estimation_update_index: 42,
            real_force: 0.75,
            real_altitude: 1.1,
            real_azimuth: 0.25,
            update_flags: force_update_flags::FORCE_FINAL,
        };
        assert_eq!(pipeline.apply_force_update(update), Ok(true));
        let clean = pipeline
            .scratch()
            .clean_tail
            .get(0)
            .expect("expected reconciled clean sample at index 0");
        assert!((clean.force - 0.75).abs() < 1e-6);
        assert_eq!(clean.flags & CLEAN_FLAG_PENDING_FORCE, 0);
        assert_eq!(
            pipeline.apply_force_update(ForceUpdate {
                estimation_update_index: 999,
                ..update
            }),
            Ok(false)
        );
        assert_eq!(
            pipeline.apply_force_update(ForceUpdate {
                estimation_update_index: 0,
                ..update
            }),
            Ok(false)
        );

        // End stroke.
        assert_eq!(pipeline.end_stroke(), Ok(1));
        assert_eq!(pipeline.state(), PipelineState::Ended);
        assert_eq!(
            pipeline.push_sample(valid_sample(1.0, 1.0, 0.020)),
            Err(InkError::StrokeNotActive)
        );
    }

    #[test]
    fn pipeline_cancel_and_restart_preserves_capacity() {
        let mut pipeline = LiveStrokePipeline::new(InkPipelineOptions::default())
            .expect("default options must build pipeline");
        let ribbon_cap_before = pipeline.scratch().scratch_vertices_ribbon.capacity();

        assert_eq!(
            pipeline.begin_stroke(55, 66, BrushConfigC::default()),
            Ok(())
        );
        assert_eq!(pipeline.state(), PipelineState::Active);
        assert_eq!(pipeline.sample_count(), 0);
        assert!(pipeline.scratch().raw_tail.is_empty());
        assert_eq!(
            pipeline.scratch().scratch_vertices_ribbon.capacity(),
            ribbon_cap_before
        );

        assert_eq!(
            pipeline.push_sample(valid_sample(1.0, 2.0, 0.1)),
            Ok(SamplePushResult::Accepted)
        );
        pipeline.cancel_stroke();
        assert_eq!(pipeline.state(), PipelineState::Cancelled);
        assert_eq!(pipeline.sample_count(), 0);
        assert!(pipeline.scratch().raw_tail.is_empty());
        assert_eq!(
            pipeline.scratch().scratch_vertices_ribbon.capacity(),
            ribbon_cap_before
        );

        // Can begin again after Cancelled and after Ended.
        assert_eq!(pipeline.begin_stroke(77, 88, valid_brush()), Ok(()));
        assert_eq!(pipeline.state(), PipelineState::Active);
        assert_eq!(pipeline.end_stroke(), Ok(0));
        assert_eq!(pipeline.state(), PipelineState::Ended);
        assert_eq!(pipeline.begin_stroke(99, 100, valid_brush()), Ok(()));
        assert_eq!(pipeline.state(), PipelineState::Active);
    }
}
