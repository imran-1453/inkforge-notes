//! Vector ribbon brushes (`Fountain`, `Flow`, `Ballpoint`, `ItalicCalligraphy`, `Highlighter`)
//! and live `BrushPreviewCanvas` stroke generation (`T-007`).
//!
//! All hot-path rendering operates over caller-owned, fixed-capacity [`RibbonBrushScratch`]
//! buffers using [`RibbonTessellator::tessellate_ribbon_into`] with zero hot-path heap
//! allocations, zero silent truncation (`Err(BrushRenderError::BufferTooSmall)` on overflow),
//! zero `NaN` emission, and zero panics.
//!
//! `ink-brushes`' own geometry and math helpers use pure IEEE-754 arithmetic (zero direct
//! platform `libm` calls), while variable-width curve evaluation and ribbon tessellation delegate
//! to the locked `ink-math` (`T-003` / `T-005`) crate.

use core::f64::consts::{PI, TAU};

use ink_contracts::{pack_premul_rgba8, unpack_premul_rgba8, InkRibbonVertex, StrokePoint};
use ink_math::geometry::{RibbonTessellator, RibbonVertexFrame};
use ink_math::options::{CapStyle, CentreLineCurve, CentreLineOptions, OutlineOptions};
use ink_math::width::{
    back_adjust_tail, clamp_radius_cone, clamp_width_rate, force_and_speed_multiplier,
    force_multiplier, nib_multiplier, pack_tilt, speed_multiplier, unpack_tilt, WidthOptions,
    WidthSource, DEFAULT_BACK_ADJUST_EPS, DEFAULT_CONE_BACKWARD_DEG, DEFAULT_CONE_FORWARD_DEG,
    DIRECTION_EPSILON_SQ,
};

use crate::descriptor::{
    BrushCapabilities, BrushDescriptor, BrushKind, BrushRenderError, BrushRenderOutput,
    HighlighterBlendMode, PredictedStrokeContinuation, UnderlinePattern,
};
use crate::pattern_brushes;
use crate::scatter::{det_atan2_f64, det_hypot_f64, det_sin_f64};

/// Default pre-allocated stroke point scratch capacity (`RibbonBrushScratch::new`).
pub const DEFAULT_RIBBON_POINT_CAPACITY: usize = 16_384;

/// Default pre-allocated output vertex scratch capacity (`RibbonBrushScratch::new`).
///
/// Sized (`65_536`) to accommodate long hatching and fine streaming `Wave` previews (`W = 0.2 pt, spacing = 0.0`
/// across `250×66 pt`) without reallocation or overflow.
pub const DEFAULT_RIBBON_VERTEX_CAPACITY: usize = 65_536;

/// Default pre-allocated output index scratch capacity (`RibbonBrushScratch::new`).
pub const DEFAULT_RIBBON_INDEX_CAPACITY: usize = 196_608;

/// Centerline samples one [`RibbonTessellator`] pass can hold, whatever the point capacity.
const MAX_TESSELLATOR_SAMPLES: usize = 16_384;

/// Sharp turns one [`RibbonTessellator`] pass can hold.
const MAX_TESSELLATOR_SUB_RIBBONS: usize = 2048;

/// Samples a stroke may use before its segments get longer than 1 pt. Longer strokes only lose
/// samples on long, nearly straight spans: curves are still subdivided to the flatness tolerance.
const FINE_SAMPLE_BUDGET: usize = 4096;

/// How much longer segments and how much more deviation from the curve each try allows. The plan
/// can only guess how a curve is split. The last try takes one sample per point, which always fits.
const TESSELLATION_TRIES: [(f64, f64); 3] = [(1.0, 1.0), (2.0, 4.0), (1e9, 1e9)];

/// A stroke whose bounding box diagonal is below this share of the pen width is a tap.
const TAP_EXTENT_RATIO: f64 = 0.25;

/// Hand tremor in page points that still counts as a tap, up to the pen width itself.
const TAP_TREMOR_PT: f64 = 1.0;

/// Vertex flag bit 0: `HIGHLIGHTER` (`docs/CONTRACTS.md` §2.3).
pub(crate) const VERTEX_FLAG_HIGHLIGHTER: u32 = 1 << 0;

/// Vertex flag bit 2: `TAPE` (`docs/CONTRACTS.md` §2.3).
const VERTEX_FLAG_TAPE: u32 = 1 << 2;

/// Minimum allowed brush base width in PDF points (`docs/specs/02_brushes_geometry_and_sandbox.md`).
const MIN_WIDTH_PT: f32 = 0.2;

/// Maximum allowed brush base width in PDF points.
const MAX_WIDTH_PT: f32 = 60.0;

/// Start-of-stroke taper factor at `s = 0` when `begin_grow_length_pt > 0.0`.
const BEGIN_GROW_START_MUL: f64 = 0.45;

/// Spatial width derivative clamp (`|dw/ds| <= 0.30 pt/pt`) matching `T-003`.
const MAX_WIDTH_RATE: f64 = 0.30;

/// Number of deterministic sample points generated for `BrushPreviewCanvas` S-curves.
const PREVIEW_POINT_COUNT: usize = 48;

/// Stack scratch length for standalone [`bake_ribbon_widths`] `back_adjust_tail` invocation.
const STANDALONE_CONE_STACK_CAP: usize = 512;

/// Squared distance threshold below which start and end points are considered coincident.
const COINCIDENT_LEN_SQ_EPS: f64 = 1e-12;

/// Fixed-capacity scratch workspace shared by vector ribbon and parametric pattern brushes.
///
/// Construct once per engine/canvas via [`RibbonBrushScratch::new`] or
/// [`RibbonBrushScratch::with_capacities`] and reuse across frames to guarantee zero hot-path
/// heap allocations and explicit [`BrushRenderError::BufferTooSmall`] reporting on overflow.
#[derive(Debug)]
pub struct RibbonBrushScratch {
    /// Primary sanitized/transformed stroke point scratch buffer.
    pub points_buf: Vec<StrokePoint>,
    /// Secondary auxiliary stroke point buffer (straight-snap, offset strips, wave/zigzag curves).
    pub aux_buf: Vec<StrokePoint>,
    /// Reusable `ink-math` variable-width ribbon tessellator.
    pub tessellator: RibbonTessellator,
    /// Output 24-byte vector ribbon vertices for the most recent render call.
    pub vertices: Vec<InkRibbonVertex>,
    /// Normal and local width of the vertex at the same index of `vertices`.
    pub frames: Vec<RibbonVertexFrame>,
    /// Output CCW triangle indices for the most recent render call.
    pub indices: Vec<u32>,
    /// Hard upper bound on point scratch buffers (`points_buf`, `aux_buf`, `seg_buf`).
    pub(crate) max_points: usize,
    /// Hard upper bound on output vertex count (`vertices`).
    pub(crate) max_vertices: usize,
    /// Hard upper bound on output index count (`indices`).
    pub(crate) max_indices: usize,
    /// Internal segment accumulator for multi-part pattern brushes (e.g. `Dashed`).
    pub(crate) seg_buf: Vec<StrokePoint>,
    /// Internal smoothed unit normals buffer for offset pattern brushes (`Wave`/`ZigZag`/`Double`).
    pub(crate) normals_buf: Vec<[f64; 2]>,
    /// Internal radii scratch buffer for zero-allocation `back_adjust_tail`.
    pub(crate) radii_buf: Vec<f64>,
    /// Internal `(x, y)` scratch buffer for zero-allocation `back_adjust_tail`.
    pub(crate) positions_buf: Vec<(f64, f64)>,
    /// Pre-filled zero-copy slice buffer passed to `RibbonTessellator::tessellate_framed_into`.
    pub(crate) sub_vertices: Vec<InkRibbonVertex>,
    /// Pre-filled zero-copy frame slice buffer passed to `RibbonTessellator::tessellate_framed_into`.
    pub(crate) sub_frames: Vec<RibbonVertexFrame>,
    /// Pre-filled zero-copy index slice buffer passed to `RibbonTessellator::tessellate_framed_into`.
    pub(crate) sub_indices: Vec<u32>,
}

impl Default for RibbonBrushScratch {
    fn default() -> Self {
        Self::new()
    }
}

impl RibbonBrushScratch {
    /// Allocates all hot-path scratch buffers once with canonical default capacities
    /// (`16_384` points, `65_536` vertices, `196_608` indices).
    #[must_use]
    pub fn new() -> Self {
        Self::with_capacities(
            DEFAULT_RIBBON_POINT_CAPACITY,
            DEFAULT_RIBBON_VERTEX_CAPACITY,
            DEFAULT_RIBBON_INDEX_CAPACITY,
        )
    }

    /// Allocates all hot-path scratch buffers once with explicit fixed capacities.
    ///
    /// No hot-path render call will ever grow these buffers past their configured capacities;
    /// exceeding any cap returns [`BrushRenderError::BufferTooSmall`].
    #[must_use]
    pub fn with_capacities(max_points: usize, max_vertices: usize, max_indices: usize) -> Self {
        Self {
            points_buf: Vec::with_capacity(max_points),
            aux_buf: Vec::with_capacity(max_points),
            tessellator: RibbonTessellator::with_capacities(
                CentreLineOptions::default(),
                OutlineOptions::default(),
                // `plan_tessellation` never plans for more.
                fine_sample_budget(max_points).min(MAX_TESSELLATOR_SAMPLES),
                MAX_TESSELLATOR_SUB_RIBBONS,
            ),
            vertices: Vec::with_capacity(max_vertices),
            frames: Vec::with_capacity(max_vertices),
            indices: Vec::with_capacity(max_indices),
            max_points,
            max_vertices,
            max_indices,
            seg_buf: Vec::with_capacity(max_points),
            normals_buf: Vec::with_capacity(max_points),
            radii_buf: Vec::with_capacity(max_points),
            positions_buf: Vec::with_capacity(max_points),
            sub_vertices: vec![InkRibbonVertex::default(); max_vertices],
            sub_frames: vec![RibbonVertexFrame::default(); max_vertices],
            sub_indices: vec![0_u32; max_indices],
        }
    }

    /// Clears all working and output buffers while preserving their allocated capacities.
    pub fn clear(&mut self) {
        self.points_buf.clear();
        self.aux_buf.clear();
        self.tessellator.reset();
        self.vertices.clear();
        self.frames.clear();
        self.indices.clear();
        self.seg_buf.clear();
        self.normals_buf.clear();
        self.radii_buf.clear();
        self.positions_buf.clear();
    }

    /// Tessellates `self.points_buf` into `self.vertices` / `self.indices` with zero heap
    /// reallocation, returning [`BrushRenderError::BufferTooSmall`] on capacity overflow.
    pub(crate) fn tessellate_points_buf_append(
        &mut self,
        rgba_packed: u32,
        vertex_flags: u32,
        arc_offset: f32,
    ) -> Result<(), BrushRenderError> {
        tessellate_slice_append(
            &self.points_buf,
            rgba_packed,
            vertex_flags,
            arc_offset,
            &mut self.tessellator,
            &mut self.sub_vertices,
            &mut self.sub_frames,
            &mut self.sub_indices,
            &mut self.vertices,
            &mut self.frames,
            &mut self.indices,
            self.max_vertices,
            self.max_indices,
        )
    }

    /// Tessellates `self.aux_buf` into `self.vertices` / `self.indices` with zero heap
    /// reallocation, returning [`BrushRenderError::BufferTooSmall`] on capacity overflow.
    pub(crate) fn tessellate_aux_buf_append(
        &mut self,
        rgba_packed: u32,
        vertex_flags: u32,
        arc_offset: f32,
    ) -> Result<(), BrushRenderError> {
        tessellate_slice_append(
            &self.aux_buf,
            rgba_packed,
            vertex_flags,
            arc_offset,
            &mut self.tessellator,
            &mut self.sub_vertices,
            &mut self.sub_frames,
            &mut self.sub_indices,
            &mut self.vertices,
            &mut self.frames,
            &mut self.indices,
            self.max_vertices,
            self.max_indices,
        )
    }

    /// Tessellates `self.seg_buf` into `self.vertices` / `self.indices` with zero heap
    /// reallocation, returning [`BrushRenderError::BufferTooSmall`] on capacity overflow.
    pub(crate) fn tessellate_seg_buf_append(
        &mut self,
        rgba_packed: u32,
        vertex_flags: u32,
        arc_offset: f32,
    ) -> Result<(), BrushRenderError> {
        tessellate_slice_append(
            &self.seg_buf,
            rgba_packed,
            vertex_flags,
            arc_offset,
            &mut self.tessellator,
            &mut self.sub_vertices,
            &mut self.sub_frames,
            &mut self.sub_indices,
            &mut self.vertices,
            &mut self.frames,
            &mut self.indices,
            self.max_vertices,
            self.max_indices,
        )
    }
}

/// Decodes a canonical 32-bit `StrokePoint::tilt_packed` word into
/// `(altitude_rad, azimuth_rad, roll_rad)`.
///
/// Bit layout matches `ink_math::width::unpack_tilt` and `docs/CONTRACTS.md` §2.2
/// (`altitude_u10 | azimuth_u11 << 10 | roll_u11 << 21`).
#[must_use]
pub fn decode_packed_tilt(tilt_packed: u32) -> (f32, f32, f32) {
    unpack_tilt(tilt_packed)
}

/// Projects all intermediate points onto the exact straight line segment between the first and
/// last finite stroke points into caller-owned pre-allocated `out` with zero heap reallocation.
///
/// Safe for empty, single-point, two-point, coincident, and non-finite inputs; guarantees zero
/// `NaN` coordinates and monotonic progression along the segment so ribbon tessellation never
/// self-folds. Returns [`BrushRenderError::BufferTooSmall`] if `out.capacity()` cannot hold the
/// output without reallocating.
pub fn apply_straight_line_snap(
    points: &[StrokePoint],
    out: &mut Vec<StrokePoint>,
) -> Result<(), BrushRenderError> {
    let limit = out.capacity();
    apply_straight_line_snap_bounded(points, limit, out)
}

/// Bounded zero-allocation straight-line snap writing into a pre-allocated buffer `out`.
pub(crate) fn apply_straight_line_snap_bounded(
    points: &[StrokePoint],
    limit: usize,
    out: &mut Vec<StrokePoint>,
) -> Result<(), BrushRenderError> {
    out.clear();
    if points.is_empty() {
        return Ok(());
    }

    let Some((first_idx, first)) = points
        .iter()
        .enumerate()
        .find(|(_, p)| p.x.is_finite() && p.y.is_finite())
    else {
        return Ok(());
    };

    let Some((last_idx, last)) = points
        .iter()
        .enumerate()
        .rev()
        .find(|(_, p)| p.x.is_finite() && p.y.is_finite())
    else {
        return Ok(());
    };

    if first_idx == last_idx {
        return push_bounded(out, limit, sanitize_stroke_point(*first, first.x, first.y));
    }

    let x0 = f64::from(first.x);
    let y0 = f64::from(first.y);
    let x1 = f64::from(last.x);
    let y1 = f64::from(last.y);
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len_sq = dx.mul_add(dx, dy * dy);

    let Some(span) = points.get(first_idx..=last_idx) else {
        return Ok(());
    };
    let span_len = span.len();
    let mut prev_t = 0.0_f64;

    for (idx, pt) in span.iter().enumerate() {
        let t = if idx == 0 {
            0.0
        } else if idx + 1 == span_len {
            1.0
        } else if len_sq > COINCIDENT_LEN_SQ_EPS && pt.x.is_finite() && pt.y.is_finite() {
            let px = f64::from(pt.x) - x0;
            let py = f64::from(pt.y) - y0;
            let raw_t = px.mul_add(dx, py * dy) / len_sq;
            if raw_t.is_finite() {
                raw_t.clamp(prev_t, 1.0)
            } else {
                prev_t
            }
        } else {
            prev_t
        };

        prev_t = t;
        let sx = dx.mul_add(t, x0) as f32;
        let sy = dy.mul_add(t, y0) as f32;
        if sx.is_finite() && sy.is_finite() {
            push_bounded(out, limit, sanitize_stroke_point(*pt, sx, sy))?;
        }
    }
    Ok(())
}

/// The dot left by a stroke that is very short for the pen's width, or `None` for a real stroke.
///
/// A pen held still trembles by a fraction of a point. Drawn as a line, flat-ended brushes would
/// leave a sliver and the fountain pen its thin start taper instead of a full stop.
pub(crate) fn tap_dot(desc: &BrushDescriptor, points: &[StrokePoint]) -> Option<StrokePoint> {
    let base_w = f64::from(sanitize_base_width(desc.base_width_pt, 2.5));
    let limit = (TAP_EXTENT_RATIO * base_w).max(TAP_TREMOR_PT.min(base_w));
    let mut dot: Option<StrokePoint> = None;
    let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for pt in points {
        if !pt.x.is_finite() || !pt.y.is_finite() {
            continue;
        }
        lo = [lo[0].min(pt.x), lo[1].min(pt.y)];
        hi = [hi[0].max(pt.x), hi[1].max(pt.y)];
        let extent = det_hypot_f64(
            f64::from(hi[0]) - f64::from(lo[0]),
            f64::from(hi[1]) - f64::from(lo[1]),
        );
        if extent > limit {
            return None;
        }
        let force = sanitize_unit(pt.force, 0.5);
        let dot = dot.get_or_insert(sanitize_stroke_point(*pt, pt.x, pt.y));
        dot.force = dot.force.max(force);
    }
    let mut dot = dot?;
    dot.x = lo[0].midpoint(hi[0]);
    dot.y = lo[1].midpoint(hi[1]);
    dot.width = tap_width(desc, base_w, dot) as f32;
    Some(dot)
}

/// Pen width at rest: pressure counts, but not the nib angle, which needs a direction.
fn tap_width(desc: &BrushDescriptor, base_w: f64, dot: StrokePoint) -> f64 {
    let (is_dynamic, _, min_mul, max_mul) = desc.resolved_width_params();
    let varies = matches!(
        desc.kind,
        BrushKind::Fountain | BrushKind::Flow | BrushKind::ItalicCalligraphy
    );
    if !is_dynamic || !varies {
        return base_w;
    }
    let opts = WidthOptions {
        base_pen_width_pt: base_w,
        source: desc.width_source,
        min_width_ratio: f64::from(min_mul),
        max_width_ratio: f64::from(max_mul),
        ..WidthOptions::default()
    };
    let sensitivity = f64::from(sanitize_unit(desc.pressure_sensitivity, 0.8));
    let min_w = (base_w * f64::from(min_mul)).max(0.1);
    let max_w = (base_w * f64::from(max_mul)).max(min_w);
    let mul = eval_dynamic_multiplier(desc.width_source, dot, 0.0, sensitivity, &opts);
    (base_w * mul).clamp(min_w, max_w)
}

/// Evaluates live dynamic widths (`Fountain`, `Flow`, `ItalicCalligraphy`, `Ballpoint`,
/// `Highlighter`, and dynamic stamp brushes) from raw/cleaned stroke samples and writes pre-baked
/// finite [`StrokePoint`]s into caller-provided `out` with zero heap allocation.
///
/// Drops non-finite `(x, y)` samples identically to the live [`render_ribbon_brush`] path and
/// returns the exact number of valid finite points written (`Ok(written)`): one for a tap,
/// however many samples it has. For dynamic stamp
/// brushes (`GraphitePencil`, `Watercolor`, `SoftBrush`), preserves valid positive `pt.width`
/// values so persisted replay matches live strokes bit-for-bit. Returns
/// [`BrushRenderError::BufferTooSmall`] if `out.len()` cannot fit all finite input points.
pub fn bake_ribbon_widths(
    desc: &BrushDescriptor,
    points: &[StrokePoint],
    out: &mut [StrokePoint],
) -> Result<usize, BrushRenderError> {
    if points.is_empty() {
        return Ok(0);
    }
    let is_stamp = matches!(
        desc.kind,
        BrushKind::GraphitePencil | BrushKind::Watercolor | BrushKind::SoftBrush
    );
    if let Some(dot) = tap_dot(desc, points).filter(|_| !is_stamp) {
        let slot = out.first_mut().ok_or(BrushRenderError::BufferTooSmall)?;
        *slot = dot;
        return Ok(1);
    }

    let mut written = 0_usize;
    for src in points {
        if src.x.is_finite() && src.y.is_finite() {
            let Some(slot) = out.get_mut(written) else {
                return Err(BrushRenderError::BufferTooSmall);
            };
            *slot = sanitize_stroke_point(*src, src.x, src.y);
            written += 1;
        }
    }
    if written == 0 {
        return Ok(0);
    }

    let Some(target) = out.get_mut(..written) else {
        return Err(BrushRenderError::BufferTooSmall);
    };
    let base_w = sanitize_base_width(desc.base_width_pt, 2.5);

    match desc.kind {
        BrushKind::Fountain | BrushKind::Flow => {
            bake_fountain_or_flow_in_place(desc, base_w, target, 0.0, None, None, None)?;
        }
        BrushKind::ItalicCalligraphy => {
            bake_calligraphy_in_place(desc, base_w, target, None, None, None)?;
        }
        BrushKind::GraphitePencil | BrushKind::Watercolor | BrushKind::SoftBrush => {
            let (is_dynamic, _, _, _) = desc.resolved_width_params();
            if is_dynamic {
                for pt in target.iter_mut() {
                    if !pt.width.is_finite() || pt.width <= 0.0 {
                        pt.width = base_w;
                    }
                }
            } else {
                set_uniform_width(target, base_w);
            }
        }
        BrushKind::TechnicalUnderline if desc.horizontal_lock => {
            lock_slice_horizontal(target);
            set_uniform_width(target, base_w);
        }
        BrushKind::Ballpoint
        | BrushKind::Highlighter
        | BrushKind::TechnicalUnderline
        | BrushKind::DashedPen
        | BrushKind::DottedPen
            if desc.straight_line_snap =>
        {
            snap_slice_straight_line(target);
            set_uniform_width(target, base_w);
        }
        _ => {
            set_uniform_width(target, base_w);
        }
    }
    Ok(written)
}

fn lock_slice_horizontal(points: &mut [StrokePoint]) {
    let Some(y0) = points.first().map(|p| p.y) else {
        return;
    };
    for pt in points {
        pt.y = y0;
    }
}

fn snap_slice_straight_line(points: &mut [StrokePoint]) {
    let count = points.len();
    if count < 2 {
        return;
    }
    let (Some(first), Some(last)) = (points.first().copied(), points.last().copied()) else {
        return;
    };
    let x0 = f64::from(first.x);
    let y0 = f64::from(first.y);
    let x1 = f64::from(last.x);
    let y1 = f64::from(last.y);
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len_sq = dx.mul_add(dx, dy * dy);

    let mut prev_t = 0.0_f64;
    for (idx, pt) in points.iter_mut().enumerate() {
        let t = if idx == 0 {
            0.0
        } else if idx + 1 == count {
            1.0
        } else if len_sq > COINCIDENT_LEN_SQ_EPS {
            let px = f64::from(pt.x) - x0;
            let py = f64::from(pt.y) - y0;
            let raw_t = px.mul_add(dx, py * dy) / len_sq;
            if raw_t.is_finite() {
                raw_t.clamp(prev_t, 1.0)
            } else {
                prev_t
            }
        } else {
            prev_t
        };
        prev_t = t;
        pt.x = dx.mul_add(t, x0) as f32;
        pt.y = dy.mul_add(t, y0) as f32;
    }
}

/// Renders live vector ribbon brushes (`Fountain`, `Flow`, `Ballpoint`, `ItalicCalligraphy`,
/// `Highlighter`) into compact 24-byte [`InkRibbonVertex`] triangles inside `scratch`.
///
/// Pattern-mode `Ballpoint` / `Highlighter` (`Dotted` / `Dashed`) and pattern brush kinds
/// delegate directly to [`pattern_brushes::render_pattern_brush`]. Returns
/// [`BrushRenderError::BufferTooSmall`] if `scratch` or the internal tessellator lacks capacity.
pub fn render_ribbon_brush<'a>(
    desc: &BrushDescriptor,
    points: &[StrokePoint],
    scratch: &'a mut RibbonBrushScratch,
) -> Result<BrushRenderOutput<'a>, BrushRenderError> {
    match desc.kind {
        BrushKind::TechnicalUnderline | BrushKind::DashedPen | BrushKind::DottedPen => {
            return pattern_brushes::render_pattern_brush(desc, points, scratch);
        }
        BrushKind::Ballpoint | BrushKind::Highlighter
            if desc.underline_pattern != UnderlinePattern::Single =>
        {
            return pattern_brushes::render_pattern_brush(desc, points, scratch);
        }
        _ => {}
    }

    if let Some(dot) = tap_dot(desc, points) {
        return render_ribbon_brush_baked(desc, &[dot], scratch);
    }

    scratch.clear();
    if points.is_empty() {
        return Ok(empty_ribbon_output(desc, scratch));
    }

    let base_w = sanitize_base_width(desc.base_width_pt, 2.5);
    let rgba_packed = modulate_premul_rgba8(desc.color_rgba8, desc.opacity);

    match desc.kind {
        BrushKind::Fountain | BrushKind::Flow => {
            render_fountain_or_flow(desc, points, base_w, rgba_packed, None, scratch)
        }
        BrushKind::Ballpoint => {
            render_ballpoint(desc, points, base_w, rgba_packed, false, 0.0, scratch)
        }
        BrushKind::ItalicCalligraphy => {
            render_calligraphy(desc, points, base_w, rgba_packed, None, scratch)
        }
        BrushKind::Highlighter => {
            render_highlighter(desc, points, base_w, rgba_packed, false, 0.0, scratch)
        }
        _ => render_fallback_ribbon(desc, points, base_w, rgba_packed, 0.0, scratch),
    }
}

/// Renders a temporary predicted tail continuing seamlessly from a committed stroke's
/// [`PredictedStrokeContinuation`] (`anchor_point`, `prior_arc_length_pt`, `prior_width_pt`)
/// without restarting `begin_grow_length_pt` or breaking pattern phase continuity.
pub fn render_ribbon_brush_predicted<'a>(
    desc: &BrushDescriptor,
    points: &[StrokePoint],
    continuation: PredictedStrokeContinuation,
    scratch: &'a mut RibbonBrushScratch,
) -> Result<BrushRenderOutput<'a>, BrushRenderError> {
    match desc.kind {
        BrushKind::TechnicalUnderline | BrushKind::DashedPen | BrushKind::DottedPen => {
            return pattern_brushes::render_pattern_brush_predicted(
                desc,
                points,
                continuation,
                scratch,
            );
        }
        BrushKind::Ballpoint | BrushKind::Highlighter
            if desc.underline_pattern != UnderlinePattern::Single =>
        {
            return pattern_brushes::render_pattern_brush_predicted(
                desc,
                points,
                continuation,
                scratch,
            );
        }
        _ => {}
    }

    scratch.clear();
    if points.is_empty() {
        return Ok(empty_ribbon_output(desc, scratch));
    }

    let base_w = sanitize_base_width(desc.base_width_pt, 2.5);
    let rgba_packed = modulate_premul_rgba8(desc.color_rgba8, desc.opacity);

    match desc.kind {
        BrushKind::Fountain | BrushKind::Flow => render_fountain_or_flow(
            desc,
            points,
            base_w,
            rgba_packed,
            Some(continuation),
            scratch,
        ),
        BrushKind::ItalicCalligraphy => render_calligraphy(
            desc,
            points,
            base_w,
            rgba_packed,
            Some(continuation),
            scratch,
        ),
        _ => render_predicted_constant_width(
            desc,
            points,
            base_w,
            rgba_packed,
            continuation,
            scratch,
        ),
    }
}

fn render_predicted_constant_width<'a>(
    desc: &BrushDescriptor,
    points: &[StrokePoint],
    base_w: f32,
    rgba_packed: u32,
    continuation: PredictedStrokeContinuation,
    scratch: &'a mut RibbonBrushScratch,
) -> Result<BrushRenderOutput<'a>, BrushRenderError> {
    let prior_s = sanitize_prior_arc(continuation.prior_arc_length_pt);
    collect_with_anchor_bounded(
        points,
        continuation.anchor_point,
        scratch.max_points,
        &mut scratch.seg_buf,
    )?;
    if scratch.seg_buf.is_empty() {
        return Ok(empty_ribbon_output(desc, scratch));
    }

    let snap = desc.straight_line_snap
        && matches!(desc.kind, BrushKind::Ballpoint | BrushKind::Highlighter);
    if snap {
        apply_straight_line_snap_bounded(
            &scratch.seg_buf,
            scratch.max_points,
            &mut scratch.aux_buf,
        )?;
        sanitize_points_constant_width_bounded(
            &scratch.aux_buf,
            base_w,
            scratch.max_points,
            &mut scratch.points_buf,
        )?;
    } else {
        sanitize_points_constant_width_bounded(
            &scratch.seg_buf,
            base_w,
            scratch.max_points,
            &mut scratch.points_buf,
        )?;
    }

    let cl_opts = if snap {
        CentreLineOptions {
            curve: CentreLineCurve::Lines,
            ..CentreLineOptions::default()
        }
    } else {
        CentreLineOptions::default()
    };
    let (flags, cap_style, no_buildup, blend) = match desc.kind {
        BrushKind::Highlighter => (
            VERTEX_FLAG_HIGHLIGHTER,
            CapStyle::Flat,
            true,
            desc.highlighter_blend,
        ),
        BrushKind::Ballpoint => (0, CapStyle::Round, false, HighlighterBlendMode::Normal),
        BrushKind::MaskingTape => (
            VERTEX_FLAG_TAPE,
            CapStyle::Flat,
            desc.capabilities.contains(BrushCapabilities::NO_BUILDUP),
            HighlighterBlendMode::Normal,
        ),
        _ => (
            0,
            CapStyle::Round,
            desc.capabilities.contains(BrushCapabilities::NO_BUILDUP),
            HighlighterBlendMode::Normal,
        ),
    };

    scratch.tessellator.reconfigure(
        cl_opts,
        OutlineOptions {
            cap_style,
            ..OutlineOptions::default()
        },
    );
    scratch.tessellate_points_buf_append(rgba_packed, flags, prior_s as f32)?;
    Ok(BrushRenderOutput::Ribbon {
        vertices: &scratch.vertices,
        frames: &scratch.frames,
        indices: &scratch.indices,
        no_buildup,
        blend,
    })
}

/// Renders persisted `.lnote` vector ribbon strokes consuming pre-baked [`StrokePoint::width`]
/// and already-projected coordinates directly without recomputing width from `force`,
/// `tilt_packed`, or `dt_micros`, and without re-running `straight_line_snap` / `horizontal_lock`.
///
/// Pure vector pens (`Fountain`, `Flow`, `ItalicCalligraphy`) and snapped constant-width brushes
/// tessellate their persisted points bit-for-bit identically to the baked live stroke.
pub fn render_ribbon_brush_baked<'a>(
    desc: &BrushDescriptor,
    points: &[StrokePoint],
    scratch: &'a mut RibbonBrushScratch,
) -> Result<BrushRenderOutput<'a>, BrushRenderError> {
    match desc.kind {
        BrushKind::TechnicalUnderline | BrushKind::DashedPen | BrushKind::DottedPen => {
            return pattern_brushes::render_pattern_brush_baked(desc, points, scratch);
        }
        BrushKind::Ballpoint | BrushKind::Highlighter
            if desc.underline_pattern != UnderlinePattern::Single =>
        {
            return pattern_brushes::render_pattern_brush_baked(desc, points, scratch);
        }
        _ => {}
    }

    scratch.clear();
    if points.is_empty() {
        return Ok(empty_ribbon_output(desc, scratch));
    }

    let base_w = sanitize_base_width(desc.base_width_pt, 2.5);
    let rgba_packed = modulate_premul_rgba8(desc.color_rgba8, desc.opacity);

    match desc.kind {
        BrushKind::Fountain | BrushKind::Flow => {
            copy_baked_points_bounded(points, scratch.max_points, &mut scratch.points_buf)?;
            let out_opts = OutlineOptions {
                cap_style: CapStyle::Round,
                ..OutlineOptions::default()
            };
            scratch
                .tessellator
                .reconfigure(CentreLineOptions::default(), out_opts);
            scratch.tessellate_points_buf_append(rgba_packed, 0, 0.0)?;
            Ok(BrushRenderOutput::Ribbon {
                vertices: &scratch.vertices,
                frames: &scratch.frames,
                indices: &scratch.indices,
                no_buildup: desc.capabilities.contains(BrushCapabilities::NO_BUILDUP),
                blend: HighlighterBlendMode::Normal,
            })
        }
        BrushKind::ItalicCalligraphy => {
            copy_baked_points_bounded(points, scratch.max_points, &mut scratch.points_buf)?;
            let out_opts = OutlineOptions {
                cap_style: CapStyle::Flat,
                ..OutlineOptions::default()
            };
            scratch
                .tessellator
                .reconfigure(CentreLineOptions::default(), out_opts);
            scratch.tessellate_points_buf_append(rgba_packed, 0, 0.0)?;
            Ok(BrushRenderOutput::Ribbon {
                vertices: &scratch.vertices,
                frames: &scratch.frames,
                indices: &scratch.indices,
                no_buildup: desc.capabilities.contains(BrushCapabilities::NO_BUILDUP),
                blend: HighlighterBlendMode::Normal,
            })
        }
        BrushKind::Ballpoint => {
            render_ballpoint(desc, points, base_w, rgba_packed, true, 0.0, scratch)
        }
        BrushKind::Highlighter => {
            render_highlighter(desc, points, base_w, rgba_packed, true, 0.0, scratch)
        }
        _ => render_fallback_ribbon(desc, points, base_w, rgba_packed, 0.0, scratch),
    }
}

fn render_fountain_or_flow<'a>(
    desc: &BrushDescriptor,
    points: &[StrokePoint],
    base_w: f32,
    rgba_packed: u32,
    continuation: Option<PredictedStrokeContinuation>,
    scratch: &'a mut RibbonBrushScratch,
) -> Result<BrushRenderOutput<'a>, BrushRenderError> {
    let prior_s = continuation.map_or(0.0, |c| sanitize_prior_arc(c.prior_arc_length_pt));
    let prior_w = continuation.and_then(|c| sanitize_prior_width(c.prior_width_pt));
    let anchor = continuation.and_then(|c| c.anchor_point);

    collect_with_anchor_bounded(points, anchor, scratch.max_points, &mut scratch.points_buf)?;
    if scratch.points_buf.is_empty() {
        return Ok(empty_ribbon_output(desc, scratch));
    }

    bake_fountain_or_flow_in_place(
        desc,
        base_w,
        &mut scratch.points_buf,
        prior_s,
        prior_w,
        Some(&mut scratch.radii_buf),
        Some(&mut scratch.positions_buf),
    )?;
    let out_opts = OutlineOptions {
        cap_style: CapStyle::Round,
        ..OutlineOptions::default()
    };
    scratch
        .tessellator
        .reconfigure(CentreLineOptions::default(), out_opts);
    scratch.tessellate_points_buf_append(rgba_packed, 0, prior_s as f32)?;
    Ok(BrushRenderOutput::Ribbon {
        vertices: &scratch.vertices,
        frames: &scratch.frames,
        indices: &scratch.indices,
        no_buildup: desc.capabilities.contains(BrushCapabilities::NO_BUILDUP),
        blend: HighlighterBlendMode::Normal,
    })
}

fn render_ballpoint<'a>(
    desc: &BrushDescriptor,
    points: &[StrokePoint],
    base_w: f32,
    rgba_packed: u32,
    prebaked: bool,
    arc_offset: f32,
    scratch: &'a mut RibbonBrushScratch,
) -> Result<BrushRenderOutput<'a>, BrushRenderError> {
    if !prebaked && desc.straight_line_snap {
        apply_straight_line_snap_bounded(points, scratch.max_points, &mut scratch.aux_buf)?;
        sanitize_points_constant_width_bounded(
            &scratch.aux_buf,
            base_w,
            scratch.max_points,
            &mut scratch.points_buf,
        )?;
    } else {
        sanitize_points_constant_width_bounded(
            points,
            base_w,
            scratch.max_points,
            &mut scratch.points_buf,
        )?;
    }
    let cl_opts = if desc.straight_line_snap {
        CentreLineOptions {
            curve: CentreLineCurve::Lines,
            ..CentreLineOptions::default()
        }
    } else {
        CentreLineOptions::default()
    };
    let out_opts = OutlineOptions {
        cap_style: CapStyle::Round,
        ..OutlineOptions::default()
    };
    scratch.tessellator.reconfigure(cl_opts, out_opts);
    scratch.tessellate_points_buf_append(rgba_packed, 0, arc_offset)?;
    Ok(BrushRenderOutput::Ribbon {
        vertices: &scratch.vertices,
        frames: &scratch.frames,
        indices: &scratch.indices,
        no_buildup: false,
        blend: HighlighterBlendMode::Normal,
    })
}

fn render_calligraphy<'a>(
    desc: &BrushDescriptor,
    points: &[StrokePoint],
    base_w: f32,
    rgba_packed: u32,
    continuation: Option<PredictedStrokeContinuation>,
    scratch: &'a mut RibbonBrushScratch,
) -> Result<BrushRenderOutput<'a>, BrushRenderError> {
    let prior_s = continuation.map_or(0.0, |c| sanitize_prior_arc(c.prior_arc_length_pt));
    let prior_w = continuation.and_then(|c| sanitize_prior_width(c.prior_width_pt));
    let anchor = continuation.and_then(|c| c.anchor_point);

    collect_with_anchor_bounded(points, anchor, scratch.max_points, &mut scratch.points_buf)?;
    if scratch.points_buf.is_empty() {
        return Ok(empty_ribbon_output(desc, scratch));
    }

    bake_calligraphy_in_place(
        desc,
        base_w,
        &mut scratch.points_buf,
        prior_w,
        Some(&mut scratch.radii_buf),
        Some(&mut scratch.positions_buf),
    )?;
    let out_opts = OutlineOptions {
        cap_style: CapStyle::Flat,
        ..OutlineOptions::default()
    };
    scratch
        .tessellator
        .reconfigure(CentreLineOptions::default(), out_opts);
    scratch.tessellate_points_buf_append(rgba_packed, 0, prior_s as f32)?;
    Ok(BrushRenderOutput::Ribbon {
        vertices: &scratch.vertices,
        frames: &scratch.frames,
        indices: &scratch.indices,
        no_buildup: desc.capabilities.contains(BrushCapabilities::NO_BUILDUP),
        blend: HighlighterBlendMode::Normal,
    })
}

fn render_highlighter<'a>(
    desc: &BrushDescriptor,
    points: &[StrokePoint],
    base_w: f32,
    rgba_packed: u32,
    prebaked: bool,
    arc_offset: f32,
    scratch: &'a mut RibbonBrushScratch,
) -> Result<BrushRenderOutput<'a>, BrushRenderError> {
    if !prebaked && desc.straight_line_snap {
        apply_straight_line_snap_bounded(points, scratch.max_points, &mut scratch.aux_buf)?;
        sanitize_points_constant_width_bounded(
            &scratch.aux_buf,
            base_w,
            scratch.max_points,
            &mut scratch.points_buf,
        )?;
    } else {
        sanitize_points_constant_width_bounded(
            points,
            base_w,
            scratch.max_points,
            &mut scratch.points_buf,
        )?;
    }
    let cl_opts = if desc.straight_line_snap {
        CentreLineOptions {
            curve: CentreLineCurve::Lines,
            ..CentreLineOptions::default()
        }
    } else {
        CentreLineOptions::default()
    };
    let out_opts = OutlineOptions {
        cap_style: CapStyle::Flat,
        ..OutlineOptions::default()
    };
    scratch.tessellator.reconfigure(cl_opts, out_opts);
    scratch.tessellate_points_buf_append(rgba_packed, VERTEX_FLAG_HIGHLIGHTER, arc_offset)?;
    Ok(BrushRenderOutput::Ribbon {
        vertices: &scratch.vertices,
        frames: &scratch.frames,
        indices: &scratch.indices,
        no_buildup: true,
        blend: desc.highlighter_blend,
    })
}

fn render_fallback_ribbon<'a>(
    desc: &BrushDescriptor,
    points: &[StrokePoint],
    base_w: f32,
    rgba_packed: u32,
    arc_offset: f32,
    scratch: &'a mut RibbonBrushScratch,
) -> Result<BrushRenderOutput<'a>, BrushRenderError> {
    sanitize_points_constant_width_bounded(
        points,
        base_w,
        scratch.max_points,
        &mut scratch.points_buf,
    )?;
    let flags = if desc.kind == BrushKind::MaskingTape {
        VERTEX_FLAG_TAPE
    } else {
        0
    };
    let out_opts = OutlineOptions {
        cap_style: if desc.kind == BrushKind::MaskingTape {
            CapStyle::Flat
        } else {
            CapStyle::Round
        },
        ..OutlineOptions::default()
    };
    scratch
        .tessellator
        .reconfigure(CentreLineOptions::default(), out_opts);
    scratch.tessellate_points_buf_append(rgba_packed, flags, arc_offset)?;
    Ok(BrushRenderOutput::Ribbon {
        vertices: &scratch.vertices,
        frames: &scratch.frames,
        indices: &scratch.indices,
        no_buildup: desc.capabilities.contains(BrushCapabilities::NO_BUILDUP),
        blend: HighlighterBlendMode::Normal,
    })
}

/// Generates a deterministic S-curve stroke for `BrushPreviewCanvas` (`~250x66 pt`) into
/// caller-owned pre-allocated `out` with zero heap reallocation.
///
/// Incorporates the descriptor's resolved bipolar `tip_sharpness` mapping, smooth pressure ramp,
/// and barrel roll using pure IEEE-754 trigonometry. Safe for arbitrarily small, zero, negative,
/// or non-finite canvas dimensions; returns [`BrushRenderError::BufferTooSmall`] if
/// `out.capacity() < 48`.
pub fn build_preview_stroke_points(
    desc: &BrushDescriptor,
    width_pt: f32,
    height_pt: f32,
    out: &mut Vec<StrokePoint>,
) -> Result<(), BrushRenderError> {
    out.clear();
    let cap = out.capacity();
    if cap < PREVIEW_POINT_COUNT {
        return Err(BrushRenderError::BufferTooSmall);
    }

    let canvas_w = if width_pt.is_finite() && width_pt > 1.0 {
        f64::from(width_pt)
    } else {
        250.0
    };
    let canvas_h = if height_pt.is_finite() && height_pt > 1.0 {
        f64::from(height_pt)
    } else {
        66.0
    };

    let max_margin_x = canvas_w * 0.25;
    let min_margin_x = 4.0_f64.min(max_margin_x);
    let margin_x = (canvas_w * 0.08).clamp(min_margin_x, max_margin_x);
    let span_x = (canvas_w - 2.0 * margin_x).max(0.0);

    let mid_y = canvas_h * 0.5;
    let max_amp_y = canvas_h * 0.42;
    let min_amp_y = 2.0_f64.min(max_amp_y);
    let amp_y = (canvas_h * 0.30).clamp(min_amp_y, max_amp_y);

    let base_w = f64::from(sanitize_base_width(desc.base_width_pt, 2.5));
    let (is_dynamic, nib_thin, min_mul, max_mul) = desc.resolved_width_params();
    let width_opts = WidthOptions {
        base_pen_width_pt: base_w,
        min_width_ratio: f64::from(min_mul),
        max_width_ratio: f64::from(max_mul),
        nib_thin_ratio: f64::from(nib_thin),
        ..WidthOptions::default()
    };

    let dynamic_width = is_dynamic
        && matches!(
            desc.kind,
            BrushKind::Fountain
                | BrushKind::Flow
                | BrushKind::ItalicCalligraphy
                | BrushKind::GraphitePencil
                | BrushKind::Watercolor
                | BrushKind::SoftBrush
        );

    let denom = (PREVIEW_POINT_COUNT - 1) as f64;
    for i in 0..PREVIEW_POINT_COUNT {
        let t = (i as f64) / denom;
        let x = span_x.mul_add(t, margin_x);
        let y = (-amp_y).mul_add(det_sin_f64(TAU * t), mid_y);
        let force = 0.80_f64.mul_add(det_sin_f64(PI * t), 0.15).clamp(0.0, 1.0);

        let pt_width = if dynamic_width {
            let ps = f64::from(sanitize_unit(desc.pressure_sensitivity, 0.8));
            let fm = force_multiplier(force, &width_opts);
            let blended = (fm - 1.0).mul_add(ps, 1.0);
            (base_w * blended).clamp(base_w * f64::from(min_mul), base_w * f64::from(max_mul))
        } else {
            base_w
        };

        let (alt, roll) = match desc.kind {
            BrushKind::GraphitePencil => (0.75_f32, 0.0_f32),
            BrushKind::ItalicCalligraphy | BrushKind::Fountain | BrushKind::Flow => {
                (1.25_f32, (0.25 * det_sin_f64(PI * t)) as f32)
            }
            _ => (1.40_f32, 0.0_f32),
        };

        push_bounded(
            out,
            cap,
            StrokePoint {
                x: x as f32,
                y: y as f32,
                width: pt_width as f32,
                force: force as f32,
                tilt_packed: pack_tilt(alt, 0.0, roll),
                dt_micros: if i == 0 { 0 } else { 4_167 },
            },
        )?;
    }
    Ok(())
}

/// Prepends an optional finite `anchor` point before finite elements of `points` into `out`
/// without reallocating, deduplicating when the first finite point coincides with `anchor`.
pub(crate) fn collect_with_anchor_bounded(
    points: &[StrokePoint],
    anchor: Option<StrokePoint>,
    limit: usize,
    out: &mut Vec<StrokePoint>,
) -> Result<(), BrushRenderError> {
    out.clear();
    let mut anchor_pos: Option<(f64, f64)> = None;
    if let Some(a) = anchor {
        if a.x.is_finite() && a.y.is_finite() {
            push_bounded(out, limit, sanitize_stroke_point(a, a.x, a.y))?;
            anchor_pos = Some((f64::from(a.x), f64::from(a.y)));
        }
    }
    for pt in points {
        if pt.x.is_finite() && pt.y.is_finite() {
            if let Some((ax, ay)) = anchor_pos.take() {
                if det_hypot_f64(f64::from(pt.x) - ax, f64::from(pt.y) - ay) <= 1e-6 {
                    continue;
                }
            }
            push_bounded(out, limit, sanitize_stroke_point(*pt, pt.x, pt.y))?;
        }
    }
    Ok(())
}

/// Pushes `val` into `buf` only if `buf.len() < limit && buf.len() < buf.capacity()`, guaranteeing
/// zero hot-path reallocation.
#[inline]
pub(crate) fn push_bounded<T>(
    buf: &mut Vec<T>,
    limit: usize,
    val: T,
) -> Result<(), BrushRenderError> {
    if buf.len() >= limit || buf.len() >= buf.capacity() {
        return Err(BrushRenderError::BufferTooSmall);
    }
    buf.push(val);
    Ok(())
}

/// Scales a canonical premultiplied little-endian `RGBA8` color (`0xAA_BB_GG_RR`) by `opacity`.
#[must_use]
pub(crate) fn modulate_premul_rgba8(rgba_packed: u32, opacity: f32) -> u32 {
    let op = sanitize_unit(opacity, 1.0);
    if (op - 1.0).abs() <= 1e-6 {
        return rgba_packed;
    }
    let [r, g, b, a] = unpack_premul_rgba8(rgba_packed);
    let a_out = (f32::from(a) * op).round().clamp(0.0, 255.0) as u8;
    let r_out = ((f32::from(r) * op).round().clamp(0.0, 255.0) as u8).min(a_out);
    let g_out = ((f32::from(g) * op).round().clamp(0.0, 255.0) as u8).min(a_out);
    let b_out = ((f32::from(b) * op).round().clamp(0.0, 255.0) as u8).min(a_out);
    pack_premul_rgba8(r_out, g_out, b_out, a_out)
}

/// Sanitizes a brush base width into `[0.2, 60.0]` PDF points, falling back on non-finite or
/// non-positive values.
#[must_use]
pub(crate) fn sanitize_base_width(base_width_pt: f32, fallback: f32) -> f32 {
    if base_width_pt.is_finite() && base_width_pt > 0.0 {
        base_width_pt.clamp(MIN_WIDTH_PT, MAX_WIDTH_PT)
    } else {
        fallback.clamp(MIN_WIDTH_PT, MAX_WIDTH_PT)
    }
}

/// Sanitizes a unit scalar into `[0.0, 1.0]`, returning `fallback` when `NaN`.
#[must_use]
pub(crate) fn sanitize_unit(value: f32, fallback: f32) -> f32 {
    if value.is_nan() {
        fallback.clamp(0.0, 1.0)
    } else {
        value.clamp(0.0, 1.0)
    }
}

#[inline]
pub(crate) fn sanitize_prior_arc(prior_arc_length_pt: f32) -> f64 {
    if prior_arc_length_pt.is_finite() && prior_arc_length_pt > 0.0 {
        f64::from(prior_arc_length_pt)
    } else {
        0.0
    }
}

#[inline]
fn sanitize_prior_width(prior_width_pt: f32) -> Option<f64> {
    if prior_width_pt.is_finite() && prior_width_pt > 0.0 {
        Some(f64::from(prior_width_pt))
    } else {
        None
    }
}

/// Copies finite points from `points` into `out` with uniform `width_pt`, bounded by `limit` and
/// `out.capacity()` with zero reallocation.
pub(crate) fn sanitize_points_constant_width_bounded(
    points: &[StrokePoint],
    width_pt: f32,
    limit: usize,
    out: &mut Vec<StrokePoint>,
) -> Result<(), BrushRenderError> {
    out.clear();
    let w = sanitize_base_width(width_pt, 2.0);
    for pt in points {
        if pt.x.is_finite() && pt.y.is_finite() {
            push_bounded(
                out,
                limit,
                StrokePoint {
                    x: pt.x,
                    y: pt.y,
                    width: w,
                    force: sanitize_unit(pt.force, 0.5),
                    tilt_packed: pt.tilt_packed,
                    dt_micros: pt.dt_micros,
                },
            )?;
        }
    }
    Ok(())
}

fn copy_baked_points_bounded(
    points: &[StrokePoint],
    limit: usize,
    out: &mut Vec<StrokePoint>,
) -> Result<(), BrushRenderError> {
    out.clear();
    for pt in points {
        if pt.x.is_finite() && pt.y.is_finite() {
            let baked_w = if pt.width.is_finite() && pt.width >= 0.0 {
                pt.width
            } else {
                0.0
            };
            push_bounded(
                out,
                limit,
                StrokePoint {
                    x: pt.x,
                    y: pt.y,
                    width: baked_w,
                    force: sanitize_unit(pt.force, 0.0),
                    tilt_packed: pt.tilt_packed,
                    dt_micros: pt.dt_micros,
                },
            )?;
        }
    }
    Ok(())
}

fn set_uniform_width(points: &mut [StrokePoint], width_pt: f32) {
    let w = sanitize_base_width(width_pt, 2.0);
    for pt in points {
        pt.width = w;
    }
}

/// Samples to spend on a stroke of `points`. Every point needs one, so longer segments save
/// samples only down to that floor.
const fn fine_sample_budget(points: usize) -> usize {
    let doubled = points.saturating_mul(2);
    if doubled > FINE_SAMPLE_BUDGET {
        doubled
    } else {
        FINE_SAMPLE_BUDGET
    }
}

/// Checks that one tessellator pass can hold `points`. Returns their length and the longest
/// allowed segment.
fn plan_tessellation(
    points: &[StrokePoint],
    tessellator: &RibbonTessellator,
) -> Result<(f64, f64), BrushRenderError> {
    let splits_turns = tessellator.outline_options().splits_turns;
    let mut sub_ribbons = 1_usize;
    let mut prev_tangent: Option<(f64, f64)> = None;
    let mut total_len = 0.0_f64;
    for pair in points.windows(2) {
        let (dx, dy, len) = segment_vector(pair);
        total_len += len;
        if !total_len.is_finite() {
            return Err(BrushRenderError::BufferTooSmall);
        }
        if splits_turns && len > 1e-9 {
            let cur = (dx / len, dy / len);
            if let Some(prev) = prev_tangent {
                if prev.0.mul_add(cur.0, prev.1 * cur.1) < 0.75 {
                    sub_ribbons += 1;
                }
            }
            prev_tangent = Some(cur);
        }
    }

    let capacity = tessellator.sample_capacity();
    if points.len() > capacity || sub_ribbons > MAX_TESSELLATOR_SUB_RIBBONS {
        return Err(BrushRenderError::BufferTooSmall);
    }
    // The budget is at least one sample per point, so segments long enough always meet it.
    let budget = fine_sample_budget(points.len()).min(capacity);
    let mut max_segment = tessellator.centerline_options().max_segment_pt.max(1e-3);
    let mut samples = estimate_samples(points, max_segment);
    while samples > budget {
        max_segment *= 2.0;
        samples = estimate_samples(points, max_segment);
    }
    Ok((total_len, max_segment))
}

/// Offset and length between the two points of a `windows(2)` pair.
#[inline]
fn segment_vector(pair: &[StrokePoint]) -> (f64, f64, f64) {
    let (Some(a), Some(b)) = (pair.first(), pair.get(1)) else {
        return (0.0, 0.0, 0.0);
    };
    let dx = f64::from(b.x) - f64::from(a.x);
    let dy = f64::from(b.y) - f64::from(a.y);
    (dx, dy, det_hypot_f64(dx, dy))
}

/// Centerline samples for `points`: `ink-math` halves each span until it fits `max_segment`.
fn estimate_samples(points: &[StrokePoint], max_segment: f64) -> usize {
    points.windows(2).fold(1_usize, |sum, pair| {
        let steps = (segment_vector(pair).2 / max_segment).ceil();
        // Any count beyond the capacity means the same, so keep the power of two in range.
        let steps = steps.clamp(1.0, (4 * MAX_TESSELLATOR_SAMPLES) as f64) as usize;
        sum.saturating_add(steps.next_power_of_two())
    })
}

fn verify_emitted_reaches_tail(
    points: &[StrokePoint],
    total_len: f64,
    src_verts: &[InkRibbonVertex],
) -> Result<(), BrushRenderError> {
    if points.len() < 2 || total_len <= 1e-3 {
        return Ok(());
    }
    if points
        .iter()
        .all(|p| !p.width.is_finite() || p.width <= 1e-6)
    {
        return Ok(());
    }
    let Some(last) = points.last() else {
        return Ok(());
    };
    if src_verts.is_empty() {
        return Err(BrushRenderError::BufferTooSmall);
    }

    let mut max_arc = 0.0_f64;
    for v in src_verts {
        let a = f64::from(v.arc_length);
        if a.is_finite() && a > max_arc {
            max_arc = a;
        }
    }
    let min_expected_arc = total_len - 1e-4_f64.mul_add(total_len, 0.05);
    if max_arc < min_expected_arc {
        return Err(BrushRenderError::BufferTooSmall);
    }

    let last_w = if last.width.is_finite() && last.width > 0.0 {
        f64::from(last.width)
    } else {
        0.0
    };
    let reach_tol = 0.5_f64.mul_add(last_w, 0.25);
    let tail_arc_floor = max_arc - (reach_tol + 0.5);
    let lx = f64::from(last.x);
    let ly = f64::from(last.y);
    let reached = src_verts.iter().rev().any(|v| {
        let [vx, vy] = v.pos;
        f64::from(v.arc_length) >= tail_arc_floor
            && det_hypot_f64(f64::from(vx) - lx, f64::from(vy) - ly) <= reach_tol
    });
    if !reached {
        return Err(BrushRenderError::BufferTooSmall);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn tessellate_slice_append(
    points: &[StrokePoint],
    rgba_packed: u32,
    vertex_flags: u32,
    arc_offset: f32,
    tessellator: &mut RibbonTessellator,
    sub_vertices: &mut [InkRibbonVertex],
    sub_frames: &mut [RibbonVertexFrame],
    sub_indices: &mut [u32],
    dst_verts: &mut Vec<InkRibbonVertex>,
    dst_frames: &mut Vec<RibbonVertexFrame>,
    dst_indices: &mut Vec<u32>,
    max_vertices: usize,
    max_indices: usize,
) -> Result<(), BrushRenderError> {
    let (total_len, max_segment_pt) = plan_tessellation(points, tessellator)?;

    let avail_v = max_vertices
        .min(dst_verts.capacity())
        .saturating_sub(dst_verts.len());
    let avail_i = max_indices
        .min(dst_indices.capacity())
        .saturating_sub(dst_indices.len());
    let Some(v_slice) = sub_vertices.get_mut(..avail_v) else {
        return Err(BrushRenderError::BufferTooSmall);
    };
    let Some(f_slice) = sub_frames.get_mut(..avail_v) else {
        return Err(BrushRenderError::BufferTooSmall);
    };
    let Some(i_slice) = sub_indices.get_mut(..avail_i) else {
        return Err(BrushRenderError::BufferTooSmall);
    };

    let (cl_opts, out_opts) = (
        *tessellator.centerline_options(),
        *tessellator.outline_options(),
    );
    let mut drawn = None;
    for (longer, coarser) in TESSELLATION_TRIES {
        tessellator.reconfigure(
            CentreLineOptions {
                max_segment_pt: max_segment_pt * longer,
                flatness_tol_pt: cl_opts.flatness_tol_pt * coarser,
                ..cl_opts
            },
            out_opts,
        );
        // A failed try leaves its mesh in the scratch slices, where the next one overwrites it.
        drawn = tessellator
            .tessellate_framed_into(points, rgba_packed, vertex_flags, v_slice, f_slice, i_slice)
            .ok();
        if drawn.is_some() {
            break;
        }
    }
    tessellator.reconfigure(cl_opts, out_opts);
    let counts = drawn.ok_or(BrushRenderError::BufferTooSmall)?;

    let Some(src_verts) = sub_vertices.get(..counts.vertex_count) else {
        return Err(BrushRenderError::BufferTooSmall);
    };
    let Some(src_frames) = sub_frames.get(..counts.vertex_count) else {
        return Err(BrushRenderError::BufferTooSmall);
    };
    let Some(src_indices) = sub_indices.get(..counts.index_count) else {
        return Err(BrushRenderError::BufferTooSmall);
    };

    verify_emitted_reaches_tail(points, total_len, src_verts)?;

    append_sub_mesh_bounded(
        dst_verts,
        dst_frames,
        dst_indices,
        max_vertices,
        max_indices,
        src_verts,
        src_frames,
        src_indices,
        arc_offset,
    )
}

/// Appends a tessellated sub-ribbon mesh into `(dst_verts, dst_indices)` with vertex index
/// rebasing and strict zero-reallocation bounds checking.
#[allow(clippy::too_many_arguments)]
fn append_sub_mesh_bounded(
    dst_verts: &mut Vec<InkRibbonVertex>,
    dst_frames: &mut Vec<RibbonVertexFrame>,
    dst_indices: &mut Vec<u32>,
    max_vertices: usize,
    max_indices: usize,
    src_verts: &[InkRibbonVertex],
    src_frames: &[RibbonVertexFrame],
    src_indices: &[u32],
    arc_offset: f32,
) -> Result<(), BrushRenderError> {
    if src_verts.is_empty() || src_indices.is_empty() {
        return Ok(());
    }
    let vert_cap = max_vertices
        .min(dst_verts.capacity())
        .min(dst_frames.capacity());
    let idx_cap = max_indices.min(dst_indices.capacity());
    if dst_verts
        .len()
        .checked_add(src_verts.len())
        .is_none_or(|n| n > vert_cap)
        || dst_indices
            .len()
            .checked_add(src_indices.len())
            .is_none_or(|n| n > idx_cap)
    {
        return Err(BrushRenderError::BufferTooSmall);
    }

    let Ok(base) = u32::try_from(dst_verts.len()) else {
        return Err(BrushRenderError::BufferTooSmall);
    };
    let Ok(src_count) = u32::try_from(src_verts.len()) else {
        return Err(BrushRenderError::BufferTooSmall);
    };
    if base.checked_add(src_count).is_none() {
        return Err(BrushRenderError::BufferTooSmall);
    }

    let safe_arc_offset = if arc_offset.is_finite() && arc_offset > 0.0 {
        arc_offset
    } else {
        0.0
    };

    for v in src_verts {
        let mut copy = *v;
        let combined_arc = copy.arc_length + safe_arc_offset;
        copy.arc_length = if combined_arc.is_finite() {
            combined_arc
        } else {
            copy.arc_length
        };
        dst_verts.push(copy);
    }
    dst_frames.extend_from_slice(src_frames);

    for &idx in src_indices {
        let Some(rebased) = base.checked_add(idx) else {
            return Err(BrushRenderError::BufferTooSmall);
        };
        dst_indices.push(rebased);
    }
    Ok(())
}

#[inline]
fn sanitize_stroke_point(pt: StrokePoint, x: f32, y: f32) -> StrokePoint {
    let width = if pt.width.is_finite() && pt.width >= 0.0 {
        pt.width
    } else {
        0.0
    };
    StrokePoint {
        x,
        y,
        width,
        force: sanitize_unit(pt.force, 0.5),
        tilt_packed: pt.tilt_packed,
        dt_micros: pt.dt_micros,
    }
}

fn empty_ribbon_output<'a>(
    desc: &BrushDescriptor,
    scratch: &'a RibbonBrushScratch,
) -> BrushRenderOutput<'a> {
    let is_highlighter = desc.kind == BrushKind::Highlighter;
    BrushRenderOutput::Ribbon {
        vertices: &scratch.vertices,
        frames: &scratch.frames,
        indices: &scratch.indices,
        no_buildup: is_highlighter || desc.capabilities.contains(BrushCapabilities::NO_BUILDUP),
        blend: if is_highlighter {
            desc.highlighter_blend
        } else {
            HighlighterBlendMode::Normal
        },
    }
}

fn bake_fountain_or_flow_in_place(
    desc: &BrushDescriptor,
    base_w: f32,
    out: &mut [StrokePoint],
    prior_s: f64,
    prior_w: Option<f64>,
    radii_scratch: Option<&mut Vec<f64>>,
    positions_scratch: Option<&mut Vec<(f64, f64)>>,
) -> Result<(), BrushRenderError> {
    let count = out.len();
    if count == 0 {
        return Ok(());
    }

    let (is_dynamic, nib_thin, min_mul, max_mul) = desc.resolved_width_params();
    if !is_dynamic {
        set_uniform_width(out, base_w);
        return Ok(());
    }

    let base_w64 = f64::from(base_w);
    let ps = f64::from(sanitize_unit(desc.pressure_sensitivity, 0.8));
    let nib_base_rad = if desc.nib_angle_deg.is_finite() {
        f64::from(desc.nib_angle_deg).to_radians()
    } else {
        0.0
    };
    let use_flat_nib = desc.capabilities.contains(BrushCapabilities::FLAT_NIB);
    let use_roll = desc.capabilities.contains(BrushCapabilities::ROLL_ANGLE);
    let grow_len = if desc.begin_grow_length_pt.is_finite() && desc.begin_grow_length_pt > 0.0 {
        f64::from(desc.begin_grow_length_pt)
    } else {
        0.0
    };

    let width_opts = WidthOptions {
        base_pen_width_pt: base_w64,
        source: desc.width_source,
        min_width_ratio: f64::from(min_mul),
        max_width_ratio: f64::from(max_mul),
        nib_rule: desc.nib_rule,
        nib_angle_deg: f64::from(desc.nib_angle_deg),
        nib_thin_ratio: f64::from(nib_thin),
        use_roll_angle: use_roll,
        ..WidthOptions::default()
    };

    let nib_thin64 = f64::from(nib_thin);
    let canon_min_w = (base_w64 * f64::from(min_mul)).max(0.1);
    let canon_max_w = (base_w64 * f64::from(max_mul)).max(canon_min_w);
    let has_active_grow = grow_len > 0.0 && prior_s < grow_len;
    let grow_floor_w = if has_active_grow {
        (canon_min_w * BEGIN_GROW_START_MUL).max(0.1)
    } else {
        canon_min_w
    };

    // Pass 1: Evaluate raw target widths clamped strictly to `[canon_min_w, canon_max_w]`,
    // permitting the `begin_grow_length_pt` start taper only while `cum_s < grow_len`.
    let mut cum_s = prior_s;
    let mut prev_dir = nib_base_rad;
    for idx in 0..count {
        let Some(&cur) = out.get(idx) else {
            break;
        };
        let (ds, dir_rad) = step_ds_and_direction(out, idx, prev_dir, nib_base_rad);
        cum_s += ds;
        prev_dir = dir_rad;

        let target_w = if let Some(pw) = prior_w.filter(|_| idx == 0) {
            pw.clamp(grow_floor_w, canon_max_w)
        } else {
            eval_fountain_target_width(
                desc,
                cur,
                ds,
                ps,
                dir_rad,
                nib_base_rad,
                nib_thin64,
                use_flat_nib,
                use_roll,
                count,
                cum_s,
                grow_len,
                base_w64,
                canon_min_w,
                canon_max_w,
                grow_floor_w,
                &width_opts,
            )
        };

        if let Some(slot) = out.get_mut(idx) {
            slot.width = target_w as f32;
        }
    }

    // Pass 2: Apply Flow width smoothing BEFORE final rate/cone guards so uneven point spacing
    // never breaks `|dw/ds| <= 0.30`.
    if desc.kind == BrushKind::Flow {
        smooth_flow_widths(
            out,
            desc.body_smoothness,
            base_w64,
            grow_floor_w,
            canon_max_w,
        );
    }

    // Pass 3: Enforce `|dw/ds| <= 0.30` and optional `85°/75°` cone-angle guard.
    apply_rate_and_cone_guard(
        out,
        grow_floor_w,
        canon_max_w,
        true,
        desc.pressure_cone_85_75,
        radii_scratch,
        positions_scratch,
    )
}

#[allow(clippy::too_many_arguments)]
fn eval_fountain_target_width(
    desc: &BrushDescriptor,
    cur: StrokePoint,
    ds: f64,
    ps: f64,
    dir_rad: f64,
    nib_base_rad: f64,
    nib_thin64: f64,
    use_flat_nib: bool,
    use_roll: bool,
    count: usize,
    cum_s: f64,
    grow_len: f64,
    base_w64: f64,
    canon_min_w: f64,
    canon_max_w: f64,
    grow_floor_w: f64,
    width_opts: &WidthOptions,
) -> f64 {
    let dyn_mul = eval_dynamic_multiplier(desc.width_source, cur, ds, ps, width_opts);
    let nib_mul = if use_flat_nib {
        let (_, _, roll_rad) = decode_packed_tilt(cur.tilt_packed);
        let eff_nib = nib_base_rad + if use_roll { f64::from(roll_rad) } else { 0.0 };
        nib_multiplier(dir_rad, eff_nib, desc.nib_rule, nib_thin64)
    } else {
        1.0
    };
    let clamped_dyn = (base_w64 * dyn_mul * nib_mul).clamp(canon_min_w, canon_max_w);
    if count > 1 && grow_len > 0.0 && cum_s < grow_len {
        let grow_mul = eval_begin_grow(count, cum_s, grow_len);
        (clamped_dyn * grow_mul).clamp(grow_floor_w, canon_max_w)
    } else {
        clamped_dyn
    }
}

#[inline]
fn det_stroke_direction_rad(dx: f64, dy: f64, fallback_rad: f64) -> f64 {
    let safe_fallback = if fallback_rad.is_finite() {
        fallback_rad
    } else {
        0.0
    };
    if !dx.is_finite() || !dy.is_finite() {
        return safe_fallback;
    }
    let dist_sq = dx.mul_add(dx, dy * dy);
    if dist_sq > DIRECTION_EPSILON_SQ {
        det_atan2_f64(dy, dx)
    } else {
        safe_fallback
    }
}

fn step_ds_and_direction(
    points: &[StrokePoint],
    idx: usize,
    prev_dir: f64,
    fallback_dir: f64,
) -> (f64, f64) {
    let Some(&cur) = points.get(idx) else {
        return (0.0, fallback_dir);
    };
    if idx > 0 {
        if let Some(&prev) = points.get(idx - 1) {
            let dx = f64::from(cur.x) - f64::from(prev.x);
            let dy = f64::from(cur.y) - f64::from(prev.y);
            return (
                det_hypot_f64(dx, dy),
                det_stroke_direction_rad(dx, dy, prev_dir),
            );
        }
    } else if let Some(&next) = points.get(1) {
        let dx = f64::from(next.x) - f64::from(cur.x);
        let dy = f64::from(next.y) - f64::from(cur.y);
        return (0.0, det_stroke_direction_rad(dx, dy, fallback_dir));
    }
    (0.0, fallback_dir)
}

#[inline]
fn eval_dynamic_multiplier(
    source: WidthSource,
    cur: StrokePoint,
    ds: f64,
    pressure_sensitivity: f64,
    width_opts: &WidthOptions,
) -> f64 {
    let force = f64::from(cur.force);
    let speed_pts = if cur.dt_micros > 0 && ds > 0.0 {
        ds / (f64::from(cur.dt_micros) * 1e-6)
    } else {
        width_opts.average_speed_pts
    };
    let raw_dyn_mul = match source {
        WidthSource::Force => force_multiplier(force, width_opts),
        WidthSource::Speed => speed_multiplier(speed_pts, width_opts),
        WidthSource::ForceAndSpeed => {
            if cur.dt_micros > 0 && ds > 0.0 {
                force_and_speed_multiplier(force, speed_pts, width_opts)
            } else {
                force_multiplier(force, width_opts)
            }
        }
        WidthSource::Nib => 1.0,
    };
    (raw_dyn_mul - 1.0).mul_add(pressure_sensitivity, 1.0)
}

#[inline]
fn eval_begin_grow(point_count: usize, cum_s: f64, grow_len: f64) -> f64 {
    if point_count > 1 && grow_len > 0.0 {
        let u = (cum_s / grow_len).clamp(0.0, 1.0);
        let smooth = u * u * 2.0_f64.mul_add(-u, 3.0);
        (1.0 - BEGIN_GROW_START_MUL).mul_add(smooth, BEGIN_GROW_START_MUL)
    } else {
        1.0
    }
}

fn smooth_flow_widths(
    out: &mut [StrokePoint],
    body_smoothness: f32,
    base_w64: f64,
    min_w: f64,
    max_w: f64,
) {
    let count = out.len();
    if count < 3 {
        return;
    }
    let smooth_alpha = f64::from(sanitize_unit(body_smoothness, 0.0));
    if smooth_alpha <= 1e-4 {
        return;
    }
    let mut prev_orig = out.first().map_or(base_w64, |p| f64::from(p.width));
    for idx in 1..(count - 1) {
        let cur_orig = out.get(idx).map_or(base_w64, |p| f64::from(p.width));
        let next_orig = out.get(idx + 1).map_or(base_w64, |p| f64::from(p.width));
        let avg = 0.25 * prev_orig + 0.50 * cur_orig + 0.25 * next_orig;
        let blended = (avg - cur_orig)
            .mul_add(smooth_alpha, cur_orig)
            .clamp(min_w, max_w);
        prev_orig = cur_orig;
        if let Some(slot) = out.get_mut(idx) {
            slot.width = blended as f32;
        }
    }
}

fn apply_rate_and_cone_guard(
    out: &mut [StrokePoint],
    min_w: f64,
    max_w: f64,
    apply_rate_clamp: bool,
    apply_cone_85_75: bool,
    radii_scratch: Option<&mut Vec<f64>>,
    positions_scratch: Option<&mut Vec<(f64, f64)>>,
) -> Result<(), BrushRenderError> {
    let count = out.len();
    if count == 0 {
        return Ok(());
    }
    let r_floor = 0.5 * min_w;

    let mut prev_w: Option<f64> = None;
    let mut prev_r: Option<f64> = None;
    let mut prev_pos: Option<(f64, f64)> = None;

    for idx in 0..count {
        let Some(&cur) = out.get(idx) else {
            break;
        };
        let cur_pos = (f64::from(cur.x), f64::from(cur.y));
        let ds = prev_pos.map_or(0.0, |pp| det_hypot_f64(cur_pos.0 - pp.0, cur_pos.1 - pp.1));
        let target_w = f64::from(cur.width).clamp(min_w, max_w);

        let rate_w = if apply_rate_clamp {
            if let Some(pw) = prev_w {
                clamp_width_rate(pw, target_w, ds, MAX_WIDTH_RATE, min_w, max_w)
            } else {
                target_w
            }
        } else {
            target_w
        };

        let mut r_cur = 0.5 * rate_w;
        if apply_cone_85_75 {
            if let Some(pr) = prev_r {
                r_cur = clamp_radius_cone(pr, r_cur, ds, DEFAULT_CONE_FORWARD_DEG, r_floor);
            }
        }

        let final_w = (2.0 * r_cur).clamp(min_w, max_w);
        prev_w = Some(final_w);
        prev_r = Some(0.5 * final_w);
        prev_pos = Some(cur_pos);

        if let Some(slot) = out.get_mut(idx) {
            slot.width = final_w as f32;
        }
    }

    if apply_cone_85_75 && count >= 2 {
        apply_backward_cone_75(out, min_w, max_w, r_floor, radii_scratch, positions_scratch)?;
    }

    Ok(())
}

fn apply_backward_cone_75(
    out: &mut [StrokePoint],
    min_w: f64,
    max_w: f64,
    r_floor: f64,
    radii_scratch: Option<&mut Vec<f64>>,
    positions_scratch: Option<&mut Vec<(f64, f64)>>,
) -> Result<(), BrushRenderError> {
    let count = out.len();
    if let (Some(radii), Some(positions)) = (radii_scratch, positions_scratch) {
        radii.clear();
        positions.clear();
        if count > radii.capacity() || count > positions.capacity() {
            return Err(BrushRenderError::BufferTooSmall);
        }
        for pt in out.iter() {
            radii.push(0.5 * f64::from(pt.width));
            positions.push((f64::from(pt.x), f64::from(pt.y)));
        }
        let _ = back_adjust_tail(
            radii,
            positions,
            0,
            DEFAULT_CONE_BACKWARD_DEG,
            DEFAULT_BACK_ADJUST_EPS,
            r_floor,
        );
        for (slot, &r) in out.iter_mut().zip(radii.iter()) {
            slot.width = (2.0 * r).clamp(min_w, max_w) as f32;
        }
        return Ok(());
    }

    if count <= STANDALONE_CONE_STACK_CAP {
        let mut r_stack = [0.0_f64; STANDALONE_CONE_STACK_CAP];
        let mut p_stack = [(0.0_f64, 0.0_f64); STANDALONE_CONE_STACK_CAP];
        if let (Some(r_slice), Some(p_slice)) = (r_stack.get_mut(..count), p_stack.get_mut(..count))
        {
            for ((pt, r_slot), p_slot) in out.iter().zip(r_slice.iter_mut()).zip(p_slice.iter_mut())
            {
                *r_slot = 0.5 * f64::from(pt.width);
                *p_slot = (f64::from(pt.x), f64::from(pt.y));
            }
            let _ = back_adjust_tail(
                r_slice,
                p_slice,
                0,
                DEFAULT_CONE_BACKWARD_DEG,
                DEFAULT_BACK_ADJUST_EPS,
                r_floor,
            );
            for (slot, &r) in out.iter_mut().zip(r_slice.iter()) {
                slot.width = (2.0 * r).clamp(min_w, max_w) as f32;
            }
            return Ok(());
        }
    }

    // Zero-allocation in-place fallback for standalone calls exceeding `STANDALONE_CONE_STACK_CAP`.
    for k in (0..=(count - 2)).rev() {
        let (Some(&cur), Some(&next)) = (out.get(k), out.get(k + 1)) else {
            break;
        };
        let r_cur = 0.5 * f64::from(cur.width);
        let r_next = 0.5 * f64::from(next.width);
        let dist = det_hypot_f64(
            f64::from(next.x) - f64::from(cur.x),
            f64::from(next.y) - f64::from(cur.y),
        );
        let r_new = clamp_radius_cone(r_next, r_cur, dist, DEFAULT_CONE_BACKWARD_DEG, r_floor);
        if (r_cur - r_new).abs() <= DEFAULT_BACK_ADJUST_EPS {
            break;
        }
        if let Some(slot) = out.get_mut(k) {
            slot.width = (2.0 * r_new).clamp(min_w, max_w) as f32;
        }
    }
    Ok(())
}

fn bake_calligraphy_in_place(
    desc: &BrushDescriptor,
    base_w: f32,
    out: &mut [StrokePoint],
    prior_w: Option<f64>,
    radii_scratch: Option<&mut Vec<f64>>,
    positions_scratch: Option<&mut Vec<(f64, f64)>>,
) -> Result<(), BrushRenderError> {
    let count = out.len();
    if count == 0 {
        return Ok(());
    }

    let (is_dynamic, nib_thin, min_mul, max_mul) = desc.resolved_width_params();
    if !is_dynamic {
        set_uniform_width(out, base_w);
        return Ok(());
    }

    let base_w64 = f64::from(base_w);
    let ps = f64::from(sanitize_unit(desc.pressure_sensitivity, 0.8));
    let thin_ratio = f64::from(nib_thin.clamp(0.05, 1.0));
    let nib_base_rad = if desc.nib_angle_deg.is_finite() {
        f64::from(desc.nib_angle_deg).to_radians()
    } else {
        35.0_f64.to_radians()
    };
    let use_flat_nib = desc.capabilities.contains(BrushCapabilities::FLAT_NIB);
    let use_roll = desc.capabilities.contains(BrushCapabilities::ROLL_ANGLE);

    let width_opts = WidthOptions {
        base_pen_width_pt: base_w64,
        source: desc.width_source,
        min_width_ratio: f64::from(min_mul),
        max_width_ratio: f64::from(max_mul),
        nib_rule: desc.nib_rule,
        nib_angle_deg: f64::from(desc.nib_angle_deg),
        nib_thin_ratio: thin_ratio,
        use_roll_angle: use_roll,
        ..WidthOptions::default()
    };

    let min_w = (base_w64 * f64::from(min_mul)).max(0.1);
    let max_w = (base_w64 * f64::from(max_mul)).max(min_w);

    let mut prev_dir = nib_base_rad;
    for idx in 0..count {
        let Some(&cur) = out.get(idx) else {
            break;
        };
        let (ds, dir_rad) = step_ds_and_direction(out, idx, prev_dir, nib_base_rad);
        prev_dir = dir_rad;

        let w = if idx == 0 {
            if let Some(pw) = prior_w {
                pw.clamp(min_w, max_w)
            } else {
                let dyn_mul = eval_dynamic_multiplier(desc.width_source, cur, ds, ps, &width_opts);
                let nib_mul = if use_flat_nib {
                    let (_, _, roll_rad) = decode_packed_tilt(cur.tilt_packed);
                    let eff_nib = nib_base_rad + if use_roll { f64::from(roll_rad) } else { 0.0 };
                    nib_multiplier(dir_rad, eff_nib, desc.nib_rule, thin_ratio)
                } else {
                    1.0
                };
                (base_w64 * dyn_mul * nib_mul).clamp(min_w, max_w)
            }
        } else {
            let dyn_mul = eval_dynamic_multiplier(desc.width_source, cur, ds, ps, &width_opts);
            let nib_mul = if use_flat_nib {
                let (_, _, roll_rad) = decode_packed_tilt(cur.tilt_packed);
                let eff_nib = nib_base_rad + if use_roll { f64::from(roll_rad) } else { 0.0 };
                nib_multiplier(dir_rad, eff_nib, desc.nib_rule, thin_ratio)
            } else {
                1.0
            };
            (base_w64 * dyn_mul * nib_mul).clamp(min_w, max_w)
        };

        if let Some(slot) = out.get_mut(idx) {
            slot.width = w as f32;
        }
    }

    if desc.pressure_cone_85_75 {
        apply_rate_and_cone_guard(
            out,
            min_w,
            max_w,
            false,
            true,
            radii_scratch,
            positions_scratch,
        )?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use core::f32::consts::{FRAC_PI_2, FRAC_PI_4};

    use super::*;

    fn make_point(x: f32, y: f32, force: f32, roll: f32) -> StrokePoint {
        StrokePoint {
            x,
            y,
            width: 3.0,
            force,
            tilt_packed: pack_tilt(1.2, 0.0, roll),
            dt_micros: 4_167,
        }
    }

    #[test]
    fn decode_packed_tilt_roundtrips_altitude_azimuth_roll() {
        let packed = pack_tilt(0.45, -1.1, 2.25);
        let (alt, az, roll) = decode_packed_tilt(packed);
        assert!((alt - 0.45).abs() < 0.01);
        assert!((az - (-1.1)).abs() < 0.01);
        assert!((roll - 2.25).abs() < 0.01);
    }

    #[test]
    fn straight_line_snap_projects_curvy_points_and_enforces_capacity() {
        let mut out = Vec::with_capacity(24);
        assert_eq!(apply_straight_line_snap(&[], &mut out), Ok(()));
        assert_eq!(out.len(), 0);

        let single = [make_point(10.0, 20.0, 0.5, 0.0)];
        assert_eq!(apply_straight_line_snap(&single, &mut out), Ok(()));
        assert_eq!(out.len(), 1);
        assert!((out[0].x - 10.0).abs() < 1e-5);
        assert!((out[0].y - 20.0).abs() < 1e-5);

        let curvy: Vec<StrokePoint> = (0..20)
            .map(|i| {
                let t = i as f32 / 19.0;
                let x = 10.0 + 100.0 * t;
                let y = 50.0 + 25.0 * (core::f32::consts::TAU * t).sin();
                make_point(x, y, 0.5, 0.0)
            })
            .collect();
        assert_eq!(apply_straight_line_snap(&curvy, &mut out), Ok(()));
        assert_eq!(out.len(), 20);
        for p in &out {
            assert!(p.x.is_finite() && p.y.is_finite());
            assert!((p.y - 50.0).abs() < 1e-4, "expected y==50.0, got {}", p.y);
        }

        let mut tiny = Vec::with_capacity(4);
        assert_eq!(
            apply_straight_line_snap(&curvy, &mut tiny),
            Err(BrushRenderError::BufferTooSmall)
        );
        assert_eq!(tiny.capacity(), 4);
    }

    #[test]
    fn calligraphy_roll_angle_modulates_width() {
        let mut desc = BrushDescriptor::preset(BrushKind::ItalicCalligraphy);
        desc.base_width_pt = 6.0;
        desc.nib_angle_deg = 0.0;
        desc.nib_thin_ratio = 0.25;

        let horizontal_no_roll: Vec<StrokePoint> = (0..10)
            .map(|i| make_point(i as f32 * 10.0, 0.0, 0.5, 0.0))
            .collect();
        let horizontal_rolled: Vec<StrokePoint> = (0..10)
            .map(|i| make_point(i as f32 * 10.0, 0.0, 0.5, FRAC_PI_2))
            .collect();

        let mut buf_a = [StrokePoint::default(); 10];
        let mut buf_b = [StrokePoint::default(); 10];
        assert_eq!(
            bake_ribbon_widths(&desc, &horizontal_no_roll, &mut buf_a),
            Ok(10)
        );
        assert_eq!(
            bake_ribbon_widths(&desc, &horizontal_rolled, &mut buf_b),
            Ok(10)
        );

        assert!(buf_a[5].width > buf_b[5].width * 3.0);
        assert!((buf_b[5].width / buf_a[5].width - 0.25).abs() < 0.02);
    }

    #[test]
    fn fountain_begin_grow_and_tip_sharpness_work() {
        let mut desc = BrushDescriptor::preset(BrushKind::Fountain);
        desc.base_width_pt = 4.0;
        desc.begin_grow_length_pt = 20.0;
        desc.tip_sharpness = 80;
        desc.pressure_sensitivity = 1.0;

        let pts: Vec<StrokePoint> = (0..12)
            .map(|i| make_point(i as f32 * 5.0, 0.0, 0.5, FRAC_PI_4))
            .collect();
        let mut out = [StrokePoint::default(); 12];
        assert_eq!(bake_ribbon_widths(&desc, &pts, &mut out), Ok(12));
        assert!(out[0].width < out[10].width);
    }

    #[test]
    fn preview_stroke_points_are_deterministic_and_safe_for_tiny_or_bad_dimensions() {
        let desc = BrushDescriptor::preset(BrushKind::Fountain);
        let mut a = Vec::with_capacity(64);
        let mut b = Vec::with_capacity(64);
        assert_eq!(
            build_preview_stroke_points(&desc, 250.0, 66.0, &mut a),
            Ok(())
        );
        assert_eq!(
            build_preview_stroke_points(&desc, 250.0, 66.0, &mut b),
            Ok(())
        );
        assert_eq!(a.len(), PREVIEW_POINT_COUNT);
        assert_eq!(a, b);

        let mut tiny = Vec::with_capacity(8);
        assert_eq!(
            build_preview_stroke_points(&desc, 250.0, 66.0, &mut tiny),
            Err(BrushRenderError::BufferTooSmall)
        );
        assert_eq!(tiny.capacity(), 8);

        for &(w, h) in &[
            (0.0_f32, 0.0_f32),
            (1.5, 1.5),
            (4.0, 2.0),
            (10.0, 2.0),
            (-5.0, -3.0),
            (f32::NAN, f32::INFINITY),
        ] {
            let mut pts = Vec::with_capacity(64);
            assert_eq!(build_preview_stroke_points(&desc, w, h, &mut pts), Ok(()));
            assert_eq!(pts.len(), PREVIEW_POINT_COUNT);
            assert!(pts.iter().all(|p| p.x.is_finite()
                && p.y.is_finite()
                && p.width.is_finite()
                && p.width > 0.0));
        }
    }

    #[test]
    fn baked_playback_matches_live_render_even_with_nan_points_and_stripped_channels() {
        let mut desc = BrushDescriptor::preset(BrushKind::Fountain);
        desc.base_width_pt = 4.0;
        desc.tip_sharpness = 60;
        desc.begin_grow_length_pt = 15.0;

        let mut live_pts: Vec<StrokePoint> = Vec::new();
        live_pts.push(make_point(f32::NAN, 10.0, 0.5, 0.0));
        for i in 0..16 {
            let t = i as f32 / 15.0;
            live_pts.push(make_point(
                t * 100.0,
                20.0 + 10.0 * t,
                0.15 + 0.8 * t,
                t * FRAC_PI_2,
            ));
            if i == 7 {
                live_pts.push(make_point(50.0, f32::INFINITY, 0.5, 0.0));
            }
        }
        live_pts.push(make_point(f32::NEG_INFINITY, 0.0, 0.5, 0.0));

        let mut baked = vec![StrokePoint::default(); live_pts.len()];
        let written = bake_ribbon_widths(&desc, &live_pts, &mut baked);
        assert_eq!(written, Ok(16));
        if let Ok(n) = written {
            for pt in &mut baked[..n] {
                pt.force = 0.0;
                pt.tilt_packed = 0;
                pt.dt_micros = 0;
            }

            let mut scratch_live = RibbonBrushScratch::new();
            let mut scratch_baked = RibbonBrushScratch::new();
            let live_res = render_ribbon_brush(&desc, &live_pts, &mut scratch_live);
            let baked_res = render_ribbon_brush_baked(&desc, &baked[..n], &mut scratch_baked);
            assert!(live_res.is_ok());
            assert!(baked_res.is_ok());

            if let (
                Ok(BrushRenderOutput::Ribbon {
                    vertices: vl,
                    indices: il,
                    ..
                }),
                Ok(BrushRenderOutput::Ribbon {
                    vertices: vb,
                    indices: ib,
                    ..
                }),
            ) = (live_res, baked_res)
            {
                assert_eq!(vl, vb);
                assert_eq!(il, ib);
            }
        }
    }

    #[test]
    fn fixed_width_source_disables_nib_and_begin_grow_on_fountain_flow_and_calligraphy() {
        let pts: Vec<StrokePoint> = (0..10)
            .map(|i| make_point(i as f32 * 5.0, 0.0, (i as f32) / 9.0, FRAC_PI_4))
            .collect();

        for kind in [
            BrushKind::Fountain,
            BrushKind::Flow,
            BrushKind::ItalicCalligraphy,
        ] {
            let mut desc = BrushDescriptor::preset(kind);
            desc.base_width_pt = 4.5;
            desc.begin_grow_length_pt = 25.0;
            desc.pressure_sensitivity = 0.0;
            desc.capabilities.remove(BrushCapabilities::PRESSURE);
            desc.capabilities.remove(BrushCapabilities::FLAT_NIB);

            let mut baked = [StrokePoint::default(); 10];
            assert_eq!(bake_ribbon_widths(&desc, &pts, &mut baked), Ok(10));
            for p in &baked {
                assert!(
                    (p.width - 4.5).abs() < 1e-5,
                    "{kind:?} in fixed mode must keep exact base_width_pt=4.5, got {}",
                    p.width
                );
            }
        }
    }

    #[test]
    fn flow_smoothing_preserves_width_rate_limit_on_uneven_spacing() {
        let mut desc = BrushDescriptor::preset(BrushKind::Flow);
        desc.base_width_pt = 4.0;
        desc.body_smoothness = 1.0;
        desc.pressure_cone_85_75 = false;

        let pts = vec![
            make_point(0.0, 0.0, 0.1, 0.0),
            make_point(0.1, 0.0, 0.1, 0.0),
            make_point(20.0, 0.0, 1.0, 0.0),
            make_point(20.1, 0.0, 1.0, 0.0),
        ];
        let mut baked = vec![StrokePoint::default(); pts.len()];
        assert_eq!(bake_ribbon_widths(&desc, &pts, &mut baked), Ok(4));
        for pair in baked.windows(2) {
            let ds = det_hypot_f64(
                f64::from(pair[1].x - pair[0].x),
                f64::from(pair[1].y - pair[0].y),
            );
            let dw = f64::from((pair[1].width - pair[0].width).abs());
            assert!(
                dw <= MAX_WIDTH_RATE * ds + 1e-4,
                "dw={dw} exceeded 0.30*ds ({}) on ds={ds}",
                MAX_WIDTH_RATE * ds
            );
        }
    }

    #[test]
    fn flat_nib_flag_and_cone_guard_control_width_behavior() {
        let mut desc = BrushDescriptor::preset(BrushKind::Fountain);
        desc.base_width_pt = 5.0;
        desc.pressure_sensitivity = 1.0;
        desc.capabilities.remove(BrushCapabilities::FLAT_NIB);
        desc.pressure_cone_85_75 = false;

        let pts_no_roll: Vec<StrokePoint> = (0..8)
            .map(|i| make_point(i as f32 * 4.0, 0.0, 0.5, 0.0))
            .collect();
        let pts_rolled: Vec<StrokePoint> = (0..8)
            .map(|i| make_point(i as f32 * 4.0, 0.0, 0.5, FRAC_PI_2))
            .collect();

        let mut out_a = [StrokePoint::default(); 8];
        let mut out_b = [StrokePoint::default(); 8];
        assert_eq!(bake_ribbon_widths(&desc, &pts_no_roll, &mut out_a), Ok(8));
        assert_eq!(bake_ribbon_widths(&desc, &pts_rolled, &mut out_b), Ok(8));
        for (a, b) in out_a.iter().zip(out_b.iter()) {
            assert_eq!(
                a.width.to_bits(),
                b.width.to_bits(),
                "FLAT_NIB=false must ignore nib/roll modulation"
            );
        }

        // Steep jump tests 85° cone guard (< 0.30 rate clamp).
        let steep = vec![
            make_point(0.0, 0.0, 0.0, 0.0),
            make_point(2.0, 0.0, 1.0, 0.0),
        ];
        let mut no_cone = [StrokePoint::default(); 2];
        let mut with_cone = [StrokePoint::default(); 2];
        desc.pressure_cone_85_75 = false;
        assert_eq!(bake_ribbon_widths(&desc, &steep, &mut no_cone), Ok(2));
        desc.pressure_cone_85_75 = true;
        assert_eq!(bake_ribbon_widths(&desc, &steep, &mut with_cone), Ok(2));
        assert!(
            with_cone[1].width < no_cone[1].width,
            "85° cone guard ({}) must be stricter than rate clamp ({})",
            with_cone[1].width,
            no_cone[1].width
        );
    }

    #[test]
    fn fixed_capacity_and_tessellator_limit_return_buffer_too_small() {
        let desc = BrushDescriptor::preset(BrushKind::Fountain);
        let pts: Vec<StrokePoint> = (0..20)
            .map(|i| make_point(i as f32 * 5.0, 0.0, 0.5, 0.0))
            .collect();
        let mut tiny = RibbonBrushScratch::with_capacities(4, 8, 12);
        let orig_pt_cap = tiny.points_buf.capacity();
        let orig_vert_cap = tiny.vertices.capacity();
        let orig_idx_cap = tiny.indices.capacity();

        let res = render_ribbon_brush(&desc, &pts, &mut tiny);
        assert_eq!(res.err(), Some(BrushRenderError::BufferTooSmall));
        assert_eq!(tiny.points_buf.capacity(), orig_pt_cap);
        assert_eq!(tiny.vertices.capacity(), orig_vert_cap);
        assert_eq!(tiny.indices.capacity(), orig_idx_cap);

        let mut tiny_bake = [StrokePoint::default(); 2];
        assert_eq!(
            bake_ribbon_widths(&desc, &pts, &mut tiny_bake),
            Err(BrushRenderError::BufferTooSmall)
        );

        // Beyond the capacity of a full-size scratch a stroke is refused, never cut off.
        let mut big_scratch = RibbonBrushScratch::new();
        let too_many_points: Vec<StrokePoint> = (0..20_000)
            .map(|i| make_point(i as f32 * 0.5, 0.0, 0.5, 0.0))
            .collect();
        let mut tech = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
        tech.horizontal_lock = false;
        let too_many_turns: Vec<StrokePoint> = (0..3_000)
            .map(|i| make_point(i as f32 * 0.5, if i % 2 == 0 { 0.0 } else { 2.0 }, 0.5, 0.0))
            .collect();
        for (desc, points) in [(&desc, &too_many_points), (&tech, &too_many_turns)] {
            assert_eq!(
                render_ribbon_brush(desc, points, &mut big_scratch).err(),
                Some(BrushRenderError::BufferTooSmall)
            );
        }
    }

    #[test]
    fn strokes_longer_than_the_fine_sample_budget_reach_their_end() {
        let desc = BrushDescriptor::preset(BrushKind::Fountain);
        let mut scratch = RibbonBrushScratch::new();
        let there_and_back = vec![
            make_point(0.0, 0.0, 0.5, 0.0),
            make_point(2500.0, 0.0, 0.5, 0.0),
            make_point(0.0, 0.0, 0.5, 0.0),
        ];
        let many_points: Vec<StrokePoint> = (0..6_000)
            .map(|i| make_point(i as f32 * 3.0, 0.0, 0.5, 0.0))
            .collect();
        for (points, length) in [(there_and_back, 5_000.0_f32), (many_points, 17_997.0)] {
            render_ribbon_brush(&desc, &points, &mut scratch).expect("long strokes must draw");
            let reach = scratch
                .vertices
                .iter()
                .map(|v| v.arc_length)
                .fold(0.0, f32::max);
            assert!((reach - length).abs() < 1.0, "{reach} of {length}");
        }
    }

    #[test]
    fn oblique_straight_snap_live_vs_baked_replay_is_bit_exact() {
        let oblique = vec![
            make_point(0.0, 0.0, 0.5, 0.0),
            make_point(2.0, 5.0, 0.5, 0.0),
            make_point(21.0, 10.0, 0.5, 0.0),
        ];
        for (kind, pattern) in [
            (BrushKind::Highlighter, UnderlinePattern::Single),
            (BrushKind::Ballpoint, UnderlinePattern::Single),
            (BrushKind::Ballpoint, UnderlinePattern::Dotted),
        ] {
            let mut desc = BrushDescriptor::preset(kind);
            desc.straight_line_snap = true;
            desc.underline_pattern = pattern;

            let mut baked = [StrokePoint::default(); 3];
            assert_eq!(bake_ribbon_widths(&desc, &oblique, &mut baked), Ok(3));

            let mut live_s = RibbonBrushScratch::new();
            let mut baked_s = RibbonBrushScratch::new();
            let live_out = render_ribbon_brush(&desc, &oblique, &mut live_s);
            let baked_out = render_ribbon_brush_baked(&desc, &baked, &mut baked_s);
            assert!(live_out.is_ok());
            assert!(baked_out.is_ok());
            if let (
                Ok(BrushRenderOutput::Ribbon {
                    vertices: vl,
                    indices: il,
                    ..
                }),
                Ok(BrushRenderOutput::Ribbon {
                    vertices: vb,
                    indices: ib,
                    ..
                }),
            ) = (live_out, baked_out)
            {
                assert_eq!(vl, vb, "{kind:?}/{pattern:?} vertices drifted on replay");
                assert_eq!(il, ib, "{kind:?}/{pattern:?} indices drifted on replay");
            }
        }
    }

    #[test]
    fn fountain_predicted_continuation_does_not_restart_begin_grow() {
        let mut desc = BrushDescriptor::preset(BrushKind::Fountain);
        desc.base_width_pt = 4.0;
        desc.begin_grow_length_pt = 20.0;
        desc.pressure_sensitivity = 1.0;

        let anchor = make_point(30.0, 0.0, 0.5, 0.0);
        let tail = vec![
            make_point(35.0, 0.0, 0.5, 0.0),
            make_point(40.0, 0.0, 0.5, 0.0),
        ];
        let cont = PredictedStrokeContinuation {
            anchor_point: Some(anchor),
            prior_arc_length_pt: 30.0,
            prior_width_pt: 4.5,
        };
        let mut scratch = RibbonBrushScratch::new();
        let res = render_ribbon_brush_predicted(&desc, &tail, cont, &mut scratch);
        assert!(res.is_ok());
        assert!(
            scratch.points_buf[0].width >= 4.0,
            "predicted continuation must not taper down to begin_grow_start"
        );
    }
}
