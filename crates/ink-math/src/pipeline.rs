//! Core zero-allocation live stroke state machine (`T-001` foundation for `T-002`..`T-005`).
//!
//! All pre-allocated hot-path scratch memory is reserved once inside [`LiveStrokePipeline::new`].
//! Subsequent calls to [`LiveStrokePipeline::begin_stroke`], [`LiveStrokePipeline::push_sample`],
//! [`LiveStrokePipeline::apply_force_update`], [`LiveStrokePipeline::end_stroke`], and
//! [`LiveStrokePipeline::cancel_stroke`] perform zero heap allocations and never panic.

use ink_contracts::{
    BrushConfigC, CleanSample, InkRibbonVertex, InkVertex, RawTouchSample, StrokePoint,
};

use crate::arena::{FixedRing, HotPathScratch, CLEAN_TAIL_CAPACITY};
use crate::clean::merge::{MergeOutcome, MergedSample};
use crate::clean::CleanStage;
#[cfg(test)]
use crate::clean::CLEAN_FLAG_PENDING_FORCE;
use crate::geometry::{RibbonTessellator, StrokeMeshCounts};
use crate::options::{InkPipelineOptions, NibRule, WidthOptions, WidthSource};
use crate::simplify::{OnlineRdp3D, SimplifyStats};
use crate::width::{WidthSampleMeta, WidthStage, WidthUpdateOutcome};
use crate::{force_update_flags, touch_flags, ForceUpdate, InkError, TouchInputKind};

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

/// Streamline of the default pen. It keeps the smoothing window of the options unchanged.
const NEUTRAL_STREAMLINE: f64 = 0.25;

/// Half window of the position fit for the `streamline` of a pen. With the default options it runs
/// from 20 ms at 0 over 30 ms at [`NEUTRAL_STREAMLINE`] to 42 ms at 1 (`Spec 02` §4.D).
fn streamline_half_window_s(neutral_s: f64, streamline: f32) -> f64 {
    let s = f64::from(streamline).clamp(0.0, 1.0);
    if s <= NEUTRAL_STREAMLINE {
        neutral_s * (2.0 + s / NEUTRAL_STREAMLINE) / 3.0
    } else {
        neutral_s * (1.0 + 0.4 * (s - NEUTRAL_STREAMLINE) / (1.0 - NEUTRAL_STREAMLINE))
    }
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
    clean_stage: CleanStage,
    width_stage: WidthStage,
    rdp_stage: OnlineRdp3D,
    tessellator: RibbonTessellator,
    sample_count: u64,
    synced_clean_total: u64,
    clean_frozen_total: usize,
    rdp_fed_total: usize,
    last_sample_ts: f64,
    last_zoom_scale: f64,
}

impl LiveStrokePipeline {
    /// Validates `options` and constructs a new pipeline with pre-allocated hot-path buffers.
    ///
    /// This is the ONLY entry point that allocates heap memory for scratch buffers.
    pub fn new(options: InkPipelineOptions) -> Result<Self, InkError> {
        options.validate()?;
        let mut width_stage = WidthStage::new(options.width);
        width_stage.set_external_clean_freeze(true);
        Ok(Self {
            options,
            state: PipelineState::Idle,
            stroke_id_lo: 0,
            stroke_id_hi: 0,
            brush: BrushConfigC::default(),
            scratch: HotPathScratch::new(),
            clean_stage: CleanStage::new(options.clean),
            width_stage,
            rdp_stage: OnlineRdp3D::new(options.simplify),
            tessellator: RibbonTessellator::new(options.centerline, options.outline),
            sample_count: 0,
            synced_clean_total: 0,
            clean_frozen_total: 0,
            rdp_fed_total: 0,
            last_sample_ts: 0.0,
            last_zoom_scale: 1.0,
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
        self.clean_stage.reset();
        self.clean_stage
            .set_default_radius((brush.base_width * 0.5).max(0.0));
        self.clean_stage
            .set_position_fit_half_window_s(streamline_half_window_s(
                self.options.clean.position_fit_half_window_s,
                brush.streamline,
            ));
        self.width_stage.reset();
        self.width_stage
            .reconfigure(merge_brush_into_width_options(self.options.width, &brush));
        self.width_stage.set_external_clean_freeze(true);
        self.rdp_stage.reset();
        self.tessellator.reset();
        self.stroke_id_lo = stroke_id_lo;
        self.stroke_id_hi = stroke_id_hi;
        self.brush = brush;
        self.sample_count = 0;
        self.synced_clean_total = 0;
        self.clean_frozen_total = 0;
        self.rdp_fed_total = 0;
        self.last_sample_ts = 0.0;
        self.last_zoom_scale = 1.0;
        self.state = PipelineState::Active;
        Ok(())
    }

    /// Ingests a single 240 Hz [`RawTouchSample`] with zero heap allocation and zero panics.
    ///
    /// - Rejects calls when no stroke is active with [`InkError::StrokeNotActive`].
    /// - Rejects non-finite floats or `zoom_scale <= 0.0` with [`InkError::InvalidInput`].
    /// - Ignores [`crate::TouchPhase::Predicted`] and [`touch_flags::HOVER`] samples so transient
    ///   predictions never contaminate the committed tail buffers.
    /// - Returns [`SamplePushResult::Merged`] when absorbed into an active screen-space merge
    ///   cluster, or [`SamplePushResult::Accepted`] when a new cleaned sample is opened/emitted.
    pub fn push_sample(&mut self, sample: RawTouchSample) -> Result<SamplePushResult, InkError> {
        if self.state != PipelineState::Active {
            return Err(InkError::StrokeNotActive);
        }
        Self::validate_raw_sample(&sample)?;

        let newly_frozen_count = self.clean_stage.push_raw(sample)?.newly_frozen_range.len();
        let outcome = self.clean_stage.last_outcome();
        if matches!(outcome, MergeOutcome::Ignored) {
            return Ok(SamplePushResult::Ignored);
        }

        self.clean_frozen_total = self.clean_frozen_total.saturating_add(newly_frozen_count);
        if self.synced_clean_total == 0 || sample.timestamp_sec > self.last_sample_ts {
            self.last_sample_ts = sample.timestamp_sec;
        }
        self.last_zoom_scale = f64::from(sample.zoom_scale);

        let new_total = self.clean_stage.total_logical_samples();
        let prev_total = self.synced_clean_total;
        let delta = new_total.saturating_sub(prev_total);
        let prev_total_usize = usize::try_from(prev_total).unwrap_or(usize::MAX);
        let new_total_usize = usize::try_from(new_total).unwrap_or(usize::MAX);

        self.sync_width_stage_after_push(sample, outcome, prev_total_usize, new_total_usize);
        let _ = self.feed_newly_frozen_to_rdp();

        for _ in 0..delta {
            let _ = self
                .scratch
                .clean_tail
                .push_overwrite(CleanSample::default());
        }
        sync_clean_tail_suffix(
            &mut self.scratch.clean_tail,
            self.width_stage.clean_samples(),
        );
        self.synced_clean_total = new_total;

        let _ = self.scratch.raw_tail.push_overwrite(sample);

        if self.clean_stage.last_was_cluster_merge()
            || (matches!(outcome, MergeOutcome::Merged) && new_total == prev_total)
        {
            Ok(SamplePushResult::Merged)
        } else {
            self.sample_count = self.sample_count.saturating_add(1);
            Ok(SamplePushResult::Accepted)
        }
    }

    /// Applies a delayed real force/tilt update to a matching pending sample in the live tail ring
    /// and recalculates the affected force smoothing window in [`CleanStage`].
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

        let mut raw_matched = false;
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
                raw_matched = true;
            }
        }

        let clean_patched = self.clean_stage.patch_force(update);
        let buf_len = self.clean_stage.buffered_len();
        let total_usize = usize::try_from(self.synced_clean_total).unwrap_or(0);
        let buf_base_seq = total_usize.saturating_sub(buf_len);

        let clean_stage = &self.clean_stage;
        let width_outcome = self
            .width_stage
            .apply_force_update_with_clean_sync(update, |seq| {
                let range = clean_patched.as_ref()?;
                let buf_idx = seq.checked_sub(buf_base_seq)?;
                if range.contains(&buf_idx) {
                    clean_stage.get_clean(buf_idx).map(|c| c.force)
                } else {
                    None
                }
            })?;

        match width_outcome {
            WidthUpdateOutcome::Reconciled { .. } => {
                let _ = self
                    .width_stage
                    .advance_freeze_frontier(self.clean_frozen_total, self.last_sample_ts);
                let _ = self.feed_newly_frozen_to_rdp();
                sync_clean_tail_suffix(
                    &mut self.scratch.clean_tail,
                    self.width_stage.clean_samples(),
                );
                Ok(true)
            }
            WidthUpdateOutcome::LateDropped { .. } => Ok(false),
            WidthUpdateOutcome::UnknownIndex => {
                if let Some(range) = clean_patched.clone() {
                    let width_frozen = self.width_stage.frozen_point_count();
                    let mut dirty_from = usize::MAX;
                    for buf_idx in range {
                        let seq = buf_base_seq.saturating_add(buf_idx);
                        if seq >= width_frozen {
                            if let Some(updated) = self.clean_stage.get_clean(buf_idx) {
                                if self.width_stage.update_unfrozen_sample(seq, updated, None) {
                                    dirty_from = dirty_from.min(seq);
                                }
                            }
                        }
                    }
                    if dirty_from != usize::MAX {
                        self.width_stage.recompute_unfrozen_from(dirty_from);
                        sync_clean_tail_suffix(
                            &mut self.scratch.clean_tail,
                            self.width_stage.clean_samples(),
                        );
                    }
                }
                Ok(raw_matched || clean_patched.is_some())
            }
        }
    }

    /// Finalizes the active stroke, flushes and freezes [`CleanStage`], and transitions to
    /// [`PipelineState::Ended`].
    ///
    /// Returns the number of finalized samples retained in the hot-path tail ring, or
    /// [`InkError::StrokeNotActive`] if no stroke is active.
    pub fn end_stroke(&mut self) -> Result<usize, InkError> {
        if self.state != PipelineState::Active {
            return Err(InkError::StrokeNotActive);
        }
        let newly_frozen = self.clean_stage.finish().newly_frozen_range.len();
        self.clean_frozen_total = self.clean_frozen_total.saturating_add(newly_frozen);
        let new_total = self.clean_stage.total_logical_samples();
        let prev_total = self.synced_clean_total;
        let delta = new_total.saturating_sub(prev_total);
        let prev_total_usize = usize::try_from(prev_total).unwrap_or(usize::MAX);
        let new_total_usize = usize::try_from(new_total).unwrap_or(usize::MAX);

        let out_slice = self.clean_stage.last_output();
        let out_start_seq = new_total_usize.saturating_sub(out_slice.len());
        let width_frozen = self.width_stage.frozen_point_count();

        for seq in prev_total_usize..new_total_usize {
            let clean = seq
                .checked_sub(out_start_seq)
                .and_then(|i| out_slice.get(i))
                .copied()
                .unwrap_or_default();
            let meta = WidthSampleMeta {
                timestamp_s: self.last_sample_ts,
                clean_frozen: true,
                ..WidthSampleMeta::default()
            };
            let _ = self.width_stage.push_sample(clean, meta);
        }

        let refresh_start = out_start_seq.max(width_frozen);
        for seq in refresh_start..new_total_usize {
            if let Some(&clean) = seq
                .checked_sub(out_start_seq)
                .and_then(|i| out_slice.get(i))
            {
                let _ = self.width_stage.update_unfrozen_sample(seq, clean, None);
            }
        }
        self.width_stage.recompute_unfrozen_from(refresh_start);
        let _ = self.width_stage.finish();
        let _ = self.feed_newly_frozen_to_rdp();
        let _ = self
            .rdp_stage
            .finish_into_ring(self.last_zoom_scale, &mut self.scratch.rdp_window);

        for _ in 0..delta {
            let _ = self
                .scratch
                .clean_tail
                .push_overwrite(CleanSample::default());
        }
        sync_clean_tail_suffix(
            &mut self.scratch.clean_tail,
            self.width_stage.clean_samples(),
        );
        self.synced_clean_total = new_total;
        self.state = PipelineState::Ended;
        Ok(self.scratch.clean_tail.len())
    }

    /// Cancels the active stroke and resets scratch buffers in place without deallocating capacity.
    pub fn cancel_stroke(&mut self) {
        self.scratch.reset();
        self.clean_stage.reset();
        self.width_stage.reset();
        self.rdp_stage.reset();
        self.tessellator.reset();
        self.stroke_id_lo = 0;
        self.stroke_id_hi = 0;
        self.sample_count = 0;
        self.synced_clean_total = 0;
        self.clean_frozen_total = 0;
        self.rdp_fed_total = 0;
        self.last_sample_ts = 0.0;
        self.last_zoom_scale = 1.0;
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

    /// Returns a shared reference to the 3-channel [`CleanStage`] owned by this pipeline.
    #[must_use]
    pub const fn clean_stage(&self) -> &CleanStage {
        &self.clean_stage
    }

    /// Returns a mutable reference to the 3-channel [`CleanStage`] owned by this pipeline.
    pub fn clean_stage_mut(&mut self) -> &mut CleanStage {
        &mut self.clean_stage
    }

    /// Returns a shared reference to the dynamic width and force-reconciliation [`WidthStage`].
    #[must_use]
    pub const fn width_stage(&self) -> &WidthStage {
        &self.width_stage
    }

    /// Returns a mutable reference to the dynamic width and force-reconciliation [`WidthStage`].
    pub fn width_stage_mut(&mut self) -> &mut WidthStage {
        &mut self.width_stage
    }

    /// Returns a shared reference to the online 3D RDP simplification stage (`T-004`).
    #[must_use]
    pub const fn rdp_stage(&self) -> &OnlineRdp3D {
        &self.rdp_stage
    }

    /// Returns a mutable reference to the online 3D RDP simplification stage (`T-004`).
    pub fn rdp_stage_mut(&mut self) -> &mut OnlineRdp3D {
        &mut self.rdp_stage
    }

    /// Returns a shared reference to the pre-allocated variable-width [`RibbonTessellator`] (`T-005`).
    #[must_use]
    pub const fn tessellator(&self) -> &RibbonTessellator {
        &self.tessellator
    }

    /// Returns a mutable reference to the pre-allocated variable-width [`RibbonTessellator`] (`T-005`).
    pub fn tessellator_mut(&mut self) -> &mut RibbonTessellator {
        &mut self.tessellator
    }

    /// Zero-copy, zero-allocation tessellation of `points` into caller-provided compact 24-byte
    /// [`InkRibbonVertex`] and `u32` index slices using the active stroke's brush color and flags.
    pub fn tessellate_ribbon_into(
        &mut self,
        points: &[StrokePoint],
        out_vertices: &mut [InkRibbonVertex],
        out_indices: &mut [u32],
    ) -> Result<StrokeMeshCounts, InkError> {
        self.tessellator.tessellate_ribbon_into(
            points,
            self.brush.rgba_packed,
            self.brush.flags,
            out_vertices,
            out_indices,
        )
    }

    /// Zero-copy, zero-allocation tessellation of `points` into caller-provided full 56-byte
    /// [`InkVertex`] and `u32` index slices using the active stroke's brush color and flags.
    pub fn tessellate_full_into(
        &mut self,
        points: &[StrokePoint],
        out_vertices: &mut [InkVertex],
        out_indices: &mut [u32],
    ) -> Result<StrokeMeshCounts, InkError> {
        self.tessellator.tessellate_full_into(
            points,
            self.brush.rgba_packed,
            self.brush.flags,
            out_vertices,
            out_indices,
        )
    }

    /// Returns cumulative 3D RDP simplification statistics for the current or most recent stroke.
    #[must_use]
    pub const fn rdp_stats(&self) -> SimplifyStats {
        self.rdp_stage.stats()
    }

    /// Returns the live open-window tail of [`OnlineRdp3D`] without mutating state.
    #[must_use]
    pub fn rdp_preview_tail(&self) -> &[StrokePoint] {
        self.rdp_stage.preview_tail()
    }

    /// Returns the monotonic count of frozen [`StrokePoint`] samples fed into [`OnlineRdp3D`].
    #[must_use]
    pub const fn rdp_fed_count(&self) -> usize {
        self.rdp_fed_total
    }

    /// Returns the total number of accepted samples ingested during the current/last stroke.
    #[must_use]
    pub const fn sample_count(&self) -> u64 {
        self.sample_count
    }

    fn sync_width_stage_after_push(
        &mut self,
        raw: RawTouchSample,
        outcome: MergeOutcome,
        prev_total: usize,
        new_total: usize,
    ) {
        let out_slice = self.clean_stage.last_output();
        let out_start_seq = new_total.saturating_sub(out_slice.len());
        let clean_at = |seq: usize| -> CleanSample {
            seq.checked_sub(out_start_seq)
                .and_then(|i| out_slice.get(i))
                .copied()
                .unwrap_or_default()
        };

        let delta = new_total.saturating_sub(prev_total);
        let raw_meta = width_meta_from_raw(&raw);

        match outcome {
            MergeOutcome::Ignored => return,
            MergeOutcome::Merged => {
                if delta == 0 {
                    if let Some(last_seq) = new_total.checked_sub(1) {
                        let _ = self.width_stage.update_unfrozen_sample(
                            last_seq,
                            clean_at(last_seq),
                            Some(raw_meta),
                        );
                    }
                } else {
                    for seq in prev_total..new_total {
                        let _ = self.width_stage.push_sample(clean_at(seq), raw_meta);
                    }
                }
            }
            MergeOutcome::Emitted(first) => {
                let first_meta = width_meta_from_merged(&first);
                if delta == 0 {
                    if let Some(last_seq) = new_total.checked_sub(1) {
                        let _ = self.width_stage.update_unfrozen_sample(
                            last_seq,
                            clean_at(last_seq),
                            Some(first_meta),
                        );
                    }
                } else if delta == 1 {
                    let is_same_as_raw = first.timestamp_sec.to_bits()
                        == raw.timestamp_sec.to_bits()
                        && first.phase == raw.phase;
                    if is_same_as_raw {
                        let _ = self
                            .width_stage
                            .push_sample(clean_at(prev_total), first_meta);
                    } else {
                        if let Some(prev_seq) = prev_total.checked_sub(1) {
                            let _ = self.width_stage.update_unfrozen_sample(
                                prev_seq,
                                clean_at(prev_seq),
                                Some(first_meta),
                            );
                        }
                        let _ = self.width_stage.push_sample(clean_at(prev_total), raw_meta);
                    }
                } else {
                    let _ = self
                        .width_stage
                        .push_sample(clean_at(prev_total), first_meta);
                    for seq in (prev_total + 1)..new_total {
                        let _ = self.width_stage.push_sample(clean_at(seq), raw_meta);
                    }
                }
            }
            MergeOutcome::EmittedTwo(first, second) => {
                let first_meta = width_meta_from_merged(&first);
                let second_meta = width_meta_from_merged(&second);
                if delta == 1 {
                    if let Some(prev_seq) = prev_total.checked_sub(1) {
                        let _ = self.width_stage.update_unfrozen_sample(
                            prev_seq,
                            clean_at(prev_seq),
                            Some(first_meta),
                        );
                    }
                    let _ = self
                        .width_stage
                        .push_sample(clean_at(prev_total), second_meta);
                } else if delta >= 2 {
                    let _ = self
                        .width_stage
                        .push_sample(clean_at(prev_total), first_meta);
                    let _ = self
                        .width_stage
                        .push_sample(clean_at(prev_total + 1), second_meta);
                    for seq in (prev_total + 2)..new_total {
                        let _ = self.width_stage.push_sample(clean_at(seq), raw_meta);
                    }
                }
            }
        }

        self.refresh_unfrozen_width_tail(new_total);
    }

    fn refresh_unfrozen_width_tail(&mut self, new_total: usize) {
        let out_slice = self.clean_stage.last_output();
        let out_start_seq = new_total.saturating_sub(out_slice.len());
        let width_frozen = self.width_stage.frozen_point_count();
        let refresh_start = out_start_seq.max(width_frozen);
        for seq in refresh_start..new_total {
            if let Some(&clean) = seq
                .checked_sub(out_start_seq)
                .and_then(|i| out_slice.get(i))
            {
                let _ = self.width_stage.update_unfrozen_sample(seq, clean, None);
            }
        }
        self.width_stage.recompute_unfrozen_from(refresh_start);
        let _ = self
            .width_stage
            .advance_freeze_frontier(self.clean_frozen_total, self.last_sample_ts);
    }

    fn feed_newly_frozen_to_rdp(&mut self) -> usize {
        let frozen_now = self.width_stage.frozen_point_count();
        if frozen_now <= self.rdp_fed_total {
            return 0;
        }
        let start_seq = self.rdp_fed_total.max(self.width_stage.base_seq());
        let zoom = self.last_zoom_scale;
        let mut emitted = 0_usize;
        for seq in start_seq..frozen_now {
            if let Some(&pt) = self.width_stage.get_stroke_point(seq) {
                emitted = emitted.saturating_add(self.rdp_stage.push_frozen_into_ring(
                    pt,
                    zoom,
                    &mut self.scratch.rdp_window,
                ));
            }
        }
        self.rdp_fed_total = frozen_now;
        emitted
    }
}

fn width_meta_from_raw(raw: &RawTouchSample) -> WidthSampleMeta {
    WidthSampleMeta {
        timestamp_s: raw.timestamp_sec,
        input_kind: TouchInputKind::from_u8(raw.input_kind).unwrap_or(TouchInputKind::Stylus),
        max_force: 1.0,
        estimation_update_index: raw.estimation_update_index,
        awaits_force: (raw.flags & touch_flags::ESTIMATED_FORCE) != 0,
        has_roll: (raw.flags & touch_flags::HAS_ROLL) != 0,
        clean_frozen: false,
    }
}

fn width_meta_from_merged(merged: &MergedSample) -> WidthSampleMeta {
    WidthSampleMeta {
        timestamp_s: merged.timestamp_sec,
        input_kind: TouchInputKind::from_u8(merged.input_kind).unwrap_or(TouchInputKind::Stylus),
        max_force: 1.0,
        estimation_update_index: merged.estimation_update_index,
        awaits_force: (merged.flags & touch_flags::ESTIMATED_FORCE) != 0,
        has_roll: (merged.flags & touch_flags::HAS_ROLL) != 0,
        clean_frozen: false,
    }
}

fn merge_brush_into_width_options(base: WidthOptions, brush: &BrushConfigC) -> WidthOptions {
    let mut opts = base;
    if brush.base_width > 0.0 && brush.base_width.is_finite() {
        opts.base_pen_width_pt = f64::from(brush.base_width);
    }
    if brush.min_width_mul > 0.0
        && brush.min_width_mul.is_finite()
        && brush.max_width_mul.is_finite()
        && brush.max_width_mul >= brush.min_width_mul
    {
        opts.min_width_ratio = f64::from(brush.min_width_mul);
        opts.max_width_ratio = f64::from(brush.max_width_mul);
    }
    match brush.width_source {
        1 => opts.source = WidthSource::Force,
        2 => opts.source = WidthSource::Speed,
        3 => opts.source = WidthSource::ForceAndSpeed,
        4 => opts.source = WidthSource::Nib,
        _ => {}
    }
    match brush.nib_rule {
        1 => opts.nib_rule = NibRule::DownStroke,
        2 => opts.nib_rule = NibRule::BroadEdge,
        _ => {}
    }
    if (brush.nib_angle_rad != 0.0 || brush.nib_rule != 0) && brush.nib_angle_rad.is_finite() {
        opts.nib_angle_deg = f64::from(brush.nib_angle_rad).to_degrees();
    }
    if brush.nib_thin > 0.0 && brush.nib_thin <= 1.0 && brush.nib_thin.is_finite() {
        opts.nib_thin_ratio = f64::from(brush.nib_thin);
    }
    opts
}

fn sync_clean_tail_suffix(
    clean_tail: &mut FixedRing<CleanSample, CLEAN_TAIL_CAPACITY>,
    suffix: &[CleanSample],
) {
    let tail_len = clean_tail.len();
    let copy_count = suffix.len().min(tail_len);
    if copy_count == 0 {
        return;
    }
    let src_start = suffix.len() - copy_count;
    let dst_start = tail_len - copy_count;
    for offset in 0..copy_count {
        if let (Some(src), Some(dst)) = (
            suffix.get(src_start + offset),
            clean_tail.get_mut(dst_start + offset),
        ) {
            *dst = *src;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TouchPhase;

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
