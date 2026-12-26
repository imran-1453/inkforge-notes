//! Unified brush engine, deterministic scatter, parametric patterns, hardware-instanced stamps,
//! ephemeral laser pointer, masking tape study overlays, 0-ms pure geometric shape recognition,
//! and 0-ms pure geometric scribble-to-erase detection (`T-007`..`T-010`).
//!
//! Owned by Dev A (Imran). See `docs/specs/02_brushes_geometry_and_sandbox.md` (`T-007`..`T-010`).

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used)
)]
#![deny(clippy::panic)]
#![warn(missing_docs)]

use ink_contracts::StrokePoint;

pub mod descriptor;
pub mod laser;
pub mod pattern_brushes;
pub mod ribbon_brushes;
pub mod scatter;
pub mod scribble;
pub mod shape;
pub mod stamp_brushes;
pub mod tape;

pub use descriptor::{
    c_flags, decode_c_flags, encode_c_flags, map_tip_sharpness, resolve_stamp_spacing,
    slider_to_width_pt, BrushCapabilities, BrushDescriptor, BrushFeelPreset, BrushKind,
    BrushPresetMetadata, BrushRenderError, BrushRenderOutput, DecodedCFlags, HighlighterBlendMode,
    PredictedStrokeContinuation, StampRotationMode, TipSharpnessMapping, UnderlinePattern,
    MAX_STAMP_SPACING_RATIO, MIN_STAMP_SPACING_RATIO,
};
pub use laser::EphemeralLaserState;
pub use scatter::{deterministic_lcg_scatter, deterministic_lcg_scatter_2d, RandomAnglePool};
pub use scribble::{
    evaluate_scribble, InkHitQuery, PolylineInkScene, ScribbleConfig, ScribbleDecision,
    ScribbleDetector, ScribbleMetrics, DEFAULT_MAX_PROGRESSION_RATIO,
    DEFAULT_MAX_STROKE_DURATION_S, DEFAULT_MIN_BBOX_OVERLAP_RATIO, DEFAULT_MIN_INK_PASS_RATIO,
    DEFAULT_MIN_REVERSAL_ANGLE_DEG, DEFAULT_MIN_TURNS, DEFAULT_MIN_TURN_REACH_PT,
};
pub use shape::{
    rebuild_shape_from_anchor, recognize_shape, shape_from_drag, AnchorKind, HoldDetectorConfig,
    HoldStillDetector, RecognizedShape, ReplaceStrokeWithShape, ShapeAnchor, ShapeKind,
    ShapeRecognizerOptions,
};
pub use tape::{
    MaskingTapeEntity, TapeCodecError, TapeDrawMode, TapeGeometry, TapeId, TapePatternKind,
    TapeStudyController, DEFAULT_HIT_SLOP_SCREEN_PT, DEFAULT_REVEALED_OPACITY,
    MAX_REVEALED_OPACITY, MAX_TAPE_WIDTH_PT, MIN_REVEALED_OPACITY, MIN_TAPE_WIDTH_PT,
    TAPE_CODEC_VERSION,
};

/// Fixed deterministic seed used when rendering live UI popover brush previews.
const PREVIEW_STROKE_SEED: u64 = 0x494E_4B5F_5052_4556;

/// Fallback per-point time step (`240 Hz`) when rendering [`BrushKind::LaserPointer`] from
/// [`StrokePoint`] samples whose `dt_micros == 0`.
const LASER_FALLBACK_DT_SEC: f64 = 1.0 / 240.0;

/// Default capacity for the pre-allocated predicted-sample continuation scratch buffer.
const DEFAULT_PREDICTED_POINTS_CAPACITY: usize = 256;

/// Pre-allocated unified brush rendering engine dispatching all `T-007` brush families with zero
/// hot-path reallocations, zero panics, and explicit [`BrushRenderError`] checks.
#[derive(Debug)]
pub struct BrushEngine {
    ribbon_scratch: ribbon_brushes::RibbonBrushScratch,
    stamp_scratch: stamp_brushes::StampBrushScratch,
    laser_state: laser::EphemeralLaserState,
    batch_laser_state: laser::EphemeralLaserState,
    preview_laser_state: laser::EphemeralLaserState,
    preview_points: Vec<StrokePoint>,
    predicted_points_buf: Vec<StrokePoint>,
}

impl BrushEngine {
    /// Creates a new [`BrushEngine`] with generous default pre-allocated ribbon, stamp, laser,
    /// preview, and predicted-continuation buffers.
    #[must_use]
    pub fn new() -> Self {
        Self {
            ribbon_scratch: ribbon_brushes::RibbonBrushScratch::new(),
            stamp_scratch: stamp_brushes::StampBrushScratch::new(),
            laser_state: laser::EphemeralLaserState::new(),
            batch_laser_state: laser::EphemeralLaserState::new(),
            preview_laser_state: laser::EphemeralLaserState::new(),
            preview_points: Vec::with_capacity(64),
            predicted_points_buf: Vec::with_capacity(DEFAULT_PREDICTED_POINTS_CAPACITY),
        }
    }

    /// Creates a new [`BrushEngine`] with explicit fixed scratch capacities (`max_points`,
    /// `max_vertices`, `max_indices`, `max_stamps`).
    ///
    /// Hot-path rendering calls never reallocate past these capacities and return
    /// [`BrushRenderError::BufferTooSmall`] if an output exceeds the configured limit.
    #[must_use]
    pub fn with_capacities(
        max_points: usize,
        max_vertices: usize,
        max_indices: usize,
        max_stamps: usize,
    ) -> Self {
        Self {
            ribbon_scratch: ribbon_brushes::RibbonBrushScratch::with_capacities(
                max_points,
                max_vertices,
                max_indices,
            ),
            stamp_scratch: stamp_brushes::StampBrushScratch::with_capacity(max_stamps),
            laser_state: laser::EphemeralLaserState::new(),
            batch_laser_state: laser::EphemeralLaserState::new(),
            preview_laser_state: laser::EphemeralLaserState::new(),
            preview_points: Vec::with_capacity(64),
            predicted_points_buf: Vec::with_capacity(max_points),
        }
    }

    /// Clears all internal scratch buffers and ephemeral laser states while retaining allocated
    /// capacities.
    pub fn reset(&mut self) {
        self.ribbon_scratch.clear();
        self.stamp_scratch.clear();
        self.laser_state.clear();
        self.batch_laser_state.clear();
        self.preview_laser_state.clear();
        self.preview_points.clear();
        self.predicted_points_buf.clear();
    }

    /// Evaluates live ribbon widths for `points`, skips non-finite `(x, y)` inputs identically to
    /// [`Self::render_stroke`], writes pre-baked [`StrokePoint`] samples into caller-provided `out`,
    /// and returns the count of finite baked points written.
    pub fn bake_ribbon_widths(
        &self,
        desc: &BrushDescriptor,
        points: &[StrokePoint],
        out: &mut [StrokePoint],
    ) -> Result<usize, BrushRenderError> {
        let _ = self;
        ribbon_brushes::bake_ribbon_widths(desc, points, out)
    }

    /// Dispatches a batch stroke point slice to the appropriate brush family renderer and returns a
    /// zero-copy [`BrushRenderOutput`] borrowing fixed internal scratch storage.
    ///
    /// Batch [`BrushKind::LaserPointer`] rendering uses an isolated scratch laser state and never
    /// clears or mutates the live streaming [`Self::laser_state`].
    pub fn render_stroke<'a>(
        &'a mut self,
        desc: &BrushDescriptor,
        points: &[StrokePoint],
        stroke_seed: u64,
    ) -> Result<BrushRenderOutput<'a>, BrushRenderError> {
        Self::render_stroke_inner(
            &mut self.ribbon_scratch,
            &mut self.stamp_scratch,
            &mut self.batch_laser_state,
            desc,
            points,
            stroke_seed,
            false,
        )
    }

    /// Replays a persisted `.lnote` stroke whose vector ribbon/pattern points already carry
    /// pre-baked coordinates and widths (without re-applying `straight_line_snap` /
    /// `horizontal_lock` or requiring elided `force` / `tilt_packed` / `dt_micros` channels).
    ///
    /// Rejects non-persistent tools (such as [`BrushKind::LaserPointer`]) with
    /// [`BrushRenderError::NonPersistentBrush`] without modifying live laser state.
    pub fn render_persisted_stroke<'a>(
        &'a mut self,
        desc: &BrushDescriptor,
        points: &[StrokePoint],
        stroke_seed: u64,
    ) -> Result<BrushRenderOutput<'a>, BrushRenderError> {
        if !desc.is_persistent() {
            return Err(BrushRenderError::NonPersistentBrush);
        }
        Self::render_stroke_inner(
            &mut self.ribbon_scratch,
            &mut self.stamp_scratch,
            &mut self.batch_laser_state,
            desc,
            points,
            stroke_seed,
            true,
        )
    }

    /// Renders transient OS-predicted stylus samples (`UITouch.predictedTouches`) continuing from
    /// `continuation` when [`BrushDescriptor::accepts_predicted_samples`] is enabled, returning
    /// `Ok(None)` when handwriting prediction is disabled, `predicted_points` is empty, or the
    /// brush is non-persistent.
    pub fn render_predicted_stroke<'a>(
        &'a mut self,
        desc: &BrushDescriptor,
        predicted_points: &[StrokePoint],
        continuation: PredictedStrokeContinuation,
        stroke_seed: u64,
    ) -> Result<Option<BrushRenderOutput<'a>>, BrushRenderError> {
        if !desc.accepts_predicted_samples() || predicted_points.is_empty() {
            return Ok(None);
        }
        let output = match desc.kind {
            BrushKind::Fountain
            | BrushKind::Flow
            | BrushKind::Ballpoint
            | BrushKind::ItalicCalligraphy
            | BrushKind::Highlighter
            | BrushKind::MaskingTape => ribbon_brushes::render_ribbon_brush_predicted(
                desc,
                predicted_points,
                continuation,
                &mut self.ribbon_scratch,
            )?,
            BrushKind::TechnicalUnderline | BrushKind::DashedPen | BrushKind::DottedPen => {
                pattern_brushes::render_pattern_brush_predicted(
                    desc,
                    predicted_points,
                    continuation,
                    &mut self.ribbon_scratch,
                )?
            }
            BrushKind::GraphitePencil | BrushKind::Watercolor | BrushKind::SoftBrush => {
                self.predicted_points_buf.clear();
                let anchor_count = usize::from(continuation.anchor_point.is_some());
                let needed = anchor_count.checked_add(predicted_points.len());
                if needed.is_none_or(|n| n > self.predicted_points_buf.capacity()) {
                    return Err(BrushRenderError::BufferTooSmall);
                }
                if let Some(anchor) = continuation.anchor_point {
                    self.predicted_points_buf.push(anchor);
                }
                self.predicted_points_buf
                    .extend_from_slice(predicted_points);
                stamp_brushes::render_stamp_brush(
                    desc,
                    &self.predicted_points_buf,
                    stroke_seed,
                    &mut self.stamp_scratch,
                )?
            }
            BrushKind::LaserPointer => return Ok(None),
        };
        Ok(Some(output))
    }

    /// Generates and renders a deterministic S-curve preview stroke sized to `width_pt × height_pt`
    /// for the live `BrushPreviewCanvas` popover (`~250×66 pt`) without disturbing live laser state.
    pub fn render_preview_stroke<'a>(
        &'a mut self,
        desc: &BrushDescriptor,
        width_pt: f32,
        height_pt: f32,
    ) -> Result<BrushRenderOutput<'a>, BrushRenderError> {
        ribbon_brushes::build_preview_stroke_points(
            desc,
            width_pt,
            height_pt,
            &mut self.preview_points,
        )?;
        Self::render_stroke_inner(
            &mut self.ribbon_scratch,
            &mut self.stamp_scratch,
            &mut self.preview_laser_state,
            desc,
            &self.preview_points,
            PREVIEW_STROKE_SEED,
            false,
        )
    }

    /// Returns a shared reference to the engine's live streaming ephemeral laser state.
    #[must_use]
    pub fn laser_state(&self) -> &EphemeralLaserState {
        &self.laser_state
    }

    /// Returns a mutable reference to the engine's live streaming ephemeral laser state.
    pub fn laser_state_mut(&mut self) -> &mut EphemeralLaserState {
        &mut self.laser_state
    }

    /// Appends a live laser pointer sample at `(x, y)` timestamped at `now_sec`.
    pub fn push_laser_sample(&mut self, x: f32, y: f32, now_sec: f64) {
        self.laser_state.push(x, y, now_sec);
    }

    /// Advances the live laser TTL clock to `now_sec`, prunes expired samples, and renders the live
    /// [`BrushRenderOutput::EphemeralLaser`] output.
    #[must_use]
    pub fn tick_and_render_laser<'a>(
        &'a mut self,
        desc: &BrushDescriptor,
        now_sec: f64,
    ) -> BrushRenderOutput<'a> {
        self.laser_state.render(desc, now_sec)
    }

    fn render_stroke_inner<'a>(
        ribbon_scratch: &'a mut ribbon_brushes::RibbonBrushScratch,
        stamp_scratch: &'a mut stamp_brushes::StampBrushScratch,
        laser_state: &'a mut laser::EphemeralLaserState,
        desc: &BrushDescriptor,
        points: &[StrokePoint],
        stroke_seed: u64,
        persisted_baked: bool,
    ) -> Result<BrushRenderOutput<'a>, BrushRenderError> {
        match desc.kind {
            BrushKind::Fountain
            | BrushKind::Flow
            | BrushKind::Ballpoint
            | BrushKind::ItalicCalligraphy
            | BrushKind::Highlighter
            | BrushKind::MaskingTape => {
                if persisted_baked {
                    ribbon_brushes::render_ribbon_brush_baked(desc, points, ribbon_scratch)
                } else {
                    ribbon_brushes::render_ribbon_brush(desc, points, ribbon_scratch)
                }
            }
            BrushKind::TechnicalUnderline | BrushKind::DashedPen | BrushKind::DottedPen => {
                if persisted_baked {
                    pattern_brushes::render_pattern_brush_baked(desc, points, ribbon_scratch)
                } else {
                    pattern_brushes::render_pattern_brush(desc, points, ribbon_scratch)
                }
            }
            BrushKind::GraphitePencil | BrushKind::Watercolor | BrushKind::SoftBrush => {
                stamp_brushes::render_stamp_brush(desc, points, stroke_seed, stamp_scratch)
            }
            BrushKind::LaserPointer => {
                laser_state.clear();
                let mut now_sec = 0.0_f64;
                for (idx, pt) in points.iter().enumerate() {
                    if idx > 0 {
                        let step = if pt.dt_micros > 0 {
                            f64::from(pt.dt_micros) * 1.0e-6
                        } else {
                            LASER_FALLBACK_DT_SEC
                        };
                        now_sec += step;
                    }
                    laser_state.push(pt.x, pt.y, now_sec);
                }
                Ok(laser_state.render(desc, now_sec))
            }
        }
    }
}

impl Default for BrushEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlighter_and_watercolor_use_dual_texture_mode() {
        assert!(BrushKind::Highlighter.uses_dual_texture_compositing());
        assert!(BrushKind::Watercolor.uses_dual_texture_compositing());
        assert!(!BrushKind::Fountain.uses_dual_texture_compositing());
        assert!(!BrushKind::LaserPointer.is_persistent());
        assert!(BrushKind::Fountain.is_persistent());
    }

    #[test]
    fn laser_preview_and_batch_render_do_not_clobber_live_laser_state() {
        let mut engine = BrushEngine::new();
        let laser_desc = BrushDescriptor::preset(BrushKind::LaserPointer);

        engine.push_laser_sample(10.0, 20.0, 100.0);
        engine.push_laser_sample(30.0, 40.0, 100.05);
        assert_eq!(engine.laser_state().len(), 2);

        let preview = engine.render_preview_stroke(&laser_desc, 250.0, 66.0);
        assert!(preview.is_ok());
        assert_eq!(
            engine.laser_state().len(),
            2,
            "preview rendering must not clear live laser state"
        );

        let batch_pts = [
            StrokePoint {
                x: 1.0,
                y: 2.0,
                width: 5.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 0,
            },
            StrokePoint {
                x: 15.0,
                y: 16.0,
                width: 5.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 4167,
            },
        ];
        assert!(engine.render_stroke(&laser_desc, &batch_pts, 42).is_ok());
        assert_eq!(
            engine.laser_state().len(),
            2,
            "batch render_stroke(LaserPointer) must not clear live laser state"
        );

        let live = engine.tick_and_render_laser(&laser_desc, 100.10);
        match live {
            BrushRenderOutput::EphemeralLaser { head_center, .. } => {
                assert!((head_center[0] - 30.0).abs() < 1e-5);
                assert!((head_center[1] - 40.0).abs() < 1e-5);
            }
            other => {
                assert!(
                    matches!(other, BrushRenderOutput::EphemeralLaser { .. }),
                    "expected EphemeralLaser output"
                );
            }
        }
    }

    #[test]
    fn render_persisted_stroke_rejects_laser_without_modifying_live_state() {
        let mut engine = BrushEngine::new();
        let laser_desc = BrushDescriptor::preset(BrushKind::LaserPointer);

        engine.push_laser_sample(12.0, 34.0, 50.0);
        engine.push_laser_sample(56.0, 78.0, 50.05);
        assert_eq!(engine.laser_state().len(), 2);

        let pts = [StrokePoint {
            x: 1.0,
            y: 2.0,
            width: 5.0,
            force: 0.5,
            tilt_packed: 0,
            dt_micros: 4167,
        }];
        let res = engine.render_persisted_stroke(&laser_desc, &pts, 99);
        assert!(matches!(res, Err(BrushRenderError::NonPersistentBrush)));
        assert_eq!(
            engine.laser_state().len(),
            2,
            "rejected persisted laser render must not disturb live laser state"
        );
    }

    #[test]
    fn render_predicted_stroke_honors_handwriting_prediction_and_persistence() {
        let mut engine = BrushEngine::new();
        let pts = [
            StrokePoint {
                x: 0.0,
                y: 0.0,
                width: 2.5,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 0,
            },
            StrokePoint {
                x: 20.0,
                y: 5.0,
                width: 2.5,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 4167,
            },
        ];
        let cont = PredictedStrokeContinuation::default();

        let mut fountain = BrushDescriptor::preset(BrushKind::Fountain);
        assert!(fountain.accepts_predicted_samples());
        assert!(matches!(
            engine.render_predicted_stroke(&fountain, &pts, cont, 7),
            Ok(Some(BrushRenderOutput::Ribbon { .. }))
        ));

        fountain.handwriting_prediction = false;
        assert!(!fountain.accepts_predicted_samples());
        assert!(matches!(
            engine.render_predicted_stroke(&fountain, &pts, cont, 7),
            Ok(None)
        ));

        let mut laser = BrushDescriptor::preset(BrushKind::LaserPointer);
        laser.handwriting_prediction = true;
        assert!(!laser.accepts_predicted_samples());
        assert!(matches!(
            engine.render_predicted_stroke(&laser, &pts, cont, 7),
            Ok(None)
        ));
    }
}
