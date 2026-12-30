//! Zero-copy `extern "C"` hot-path FFI bridge for `Swift 6` / `Metal 3` (`iPadOS`) & Android JNI.
//!
//! Owned by Dev A (Imran). See `docs/CONTRACTS.md` & `docs/specs/03_rust_c_abi_and_metal3_renderer.md`.
//! STRICT INVARIANT: Never allocate on the 240 Hz hot path and never let a panic unwind across C-ABI.

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used)
)]
#![warn(missing_docs)]

#[path = "android_jni.rs"]
pub mod android_jni;
#[path = "guard.rs"]
pub mod guard;
#[path = "packing.rs"]
pub mod packing;

use core::cell::Cell;
use core::mem::size_of;
use core::slice;
use std::alloc::{alloc, dealloc, Layout};
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};

use ink_brushes::ribbon_brushes::{
    DEFAULT_RIBBON_INDEX_CAPACITY, DEFAULT_RIBBON_POINT_CAPACITY, DEFAULT_RIBBON_VERTEX_CAPACITY,
};
use ink_brushes::{
    recognize_shape, BrushDescriptor, BrushEngine, BrushKind, BrushRenderError, BrushRenderOutput,
    HoldDetectorConfig, InkHitQuery, PredictedStrokeContinuation, ScribbleDetector,
    ShapeRecognizerOptions,
};
use ink_contracts::{
    BrushConfigC, EraserSplitDescriptorC, InkFfiStatus, InkRibbonVertex, InkVertex, RawTouchSample,
    StampInstance, StrokePatchHeader, StrokePoint, ABI_VERSION, ERASER_FLAG_SPLIT_REPLACEMENT,
    ERASER_FLAG_WHOLE_REMOVED,
};
use ink_eraser::{
    build_eraser_capsule, index_stroke_chunks, slice_stroke_points_by_capsule,
    slice_stroke_polygon, stroke_points_to_ribbon_polygon, EntityKind, EraserConfig,
    EraserContentFilter, EraserEngine, EraserMode, PageSpatialIndex, SplitStrokePiece,
    SplitStrokeResult,
};
use ink_math::width::pack_tilt;
use ink_math::{
    force_update_flags, touch_flags, ForceUpdate, InkError, InkPipelineOptions, LiveStrokePipeline,
    RibbonVertexFrame, TouchPhase,
};

use self::guard::{
    is_valid_brush_config, is_valid_stroke_point, is_valid_touch_sample, valid_buffer_len,
    validate_handle_ptr, validate_input_ptr, validate_optional_output_ptr, validate_output_ptr,
    validate_slice_input, validate_slice_output, with_engine_const_status, with_engine_packed,
    with_engine_status, write_optional_uninit, write_scalar_uninit, write_slice_uninit,
};
use self::packing::pack_delta_checked;

const MIN_PENDING_CAPACITY: usize = 256;
const DEFAULT_PREDICTED_CAPACITY: usize = 256;
const DEFAULT_SPLIT_CAPACITY: usize = 64;
/// Smallest number of centerline samples an engine has room to draw, even if it takes few points:
/// long segments are split.
const MIN_MESH_SAMPLES: usize = 4096;
/// Strokes no longer than this many pen widths keep the points they were drawn with.
const SHORT_STROKE_WIDTHS: f32 = 4.0;
const MIN_STAMP_SCRATCH_CAPACITY: usize = 512;
const MAX_STAMP_SCRATCH_CAPACITY: usize = 8192;
const DEFAULT_BASE_WIDTH_PT: f32 = 2.5;

/// `InkVertex::brush_flags` / `InkRibbonVertex::flags` bit 1: transient predicted sample geometry.
const VERTEX_FLAG_PREDICTED: u32 = 1 << 1;

/// `ink_stroke_end` `out_gesture_kind`: standard ink stroke (`0`).
const GESTURE_NORMAL_STROKE: u8 = 0;
/// `ink_stroke_end` `out_gesture_kind`: snapped geometric shape (`1`).
const GESTURE_AUTO_SHAPE_SNAPPED: u8 = 1;
/// `ink_stroke_end` `out_gesture_kind`: scribble-to-erase gesture (`2`).
const GESTURE_SCRIBBLE_ERASED: u8 = 2;

/// `ink_eraser_move_slice` mode: remove whole intersecting strokes (`0`).
const ERASER_MODE_WHOLE_STROKE: u8 = 0;
/// `ink_eraser_move_slice` mode: precision `i_overlay` vector slicing (`1`).
const ERASER_MODE_PRECISION_VECTOR_SLICE: u8 = 1;
/// `ink_eraser_move_slice` mode: remove intersecting highlighter strokes only (`2`).
const ERASER_MODE_HIGHLIGHTER_ONLY: u8 = 2;

/// Non-zero high 64 bits assigned to replacement sub-strokes synthesized during precision erasing.
const REPLACEMENT_UUID_HI_PREFIX: u64 = 0x5350_4C49_5400_0001;

/// Maximum vertex/sample capacity representable both in the `u32` C-ABI patch header
/// (`StrokePatchHeader::vertex_count`, bit-packed `u64` delta count) and within Rust's
/// `isize::MAX` single-allocation byte limit.
const MAX_ABI_VERTEX_CAPACITY: usize = {
    let by_isize = (isize::MAX as usize) / size_of::<InkVertex>();
    let by_u32 = u32::MAX as usize;
    if by_isize < by_u32 {
        by_isize
    } else {
        by_u32
    }
};

/// Maximum stamp capacity representable both in `u32` ABI counters and `isize::MAX` byte bounds.
const MAX_ABI_STAMP_CAPACITY: usize = {
    let by_isize = (isize::MAX as usize) / size_of::<StampInstance>();
    let by_u32 = u32::MAX as usize;
    if by_isize < by_u32 {
        by_isize
    } else {
        by_u32
    }
};

// `InkVertex` is the largest per-vertex hot-path struct, so bounding by `MAX_ABI_VERTEX_CAPACITY`
// also bounds `RawTouchSample`, `StrokePoint`, and `InkRibbonVertex` buffers under `isize::MAX`.
const _: () = assert!(size_of::<InkVertex>() >= size_of::<RawTouchSample>());
const _: () = assert!(size_of::<InkVertex>() >= size_of::<StrokePoint>());
const _: () = assert!(size_of::<InkVertex>() >= size_of::<InkRibbonVertex>());

#[derive(Debug, Clone)]
struct StrokeRenderState {
    id_lo: u64,
    id_hi: u64,
    layer_id: u32,
    brush: BrushConfigC,
    desc: BrushDescriptor,
    stroke_seed: u64,
}

impl StrokeRenderState {
    fn new(id_lo: u64, id_hi: u64, layer_id: u32, brush: BrushConfigC) -> Self {
        Self {
            id_lo,
            id_hi,
            layer_id,
            brush,
            desc: BrushDescriptor::from_brush_config_c(&brush),
            stroke_seed: id_lo ^ id_hi.rotate_left(17),
        }
    }
}

#[derive(Debug, Clone)]
struct StoredPageStroke {
    id_lo: u64,
    id_hi: u64,
    layer_id: u32,
    brush: BrushConfigC,
    points: Vec<StrokePoint>,
}

#[derive(Copy, Clone)]
struct EraserOutputBuffers {
    ids_lo: *mut u64,
    ids_hi: *mut u64,
    cap: usize,
    written: *mut usize,
}

#[derive(Debug, Clone)]
struct PendingStrokeEnd {
    gesture_kind: u8,
    final_points: Vec<StrokePoint>,
    scribble_targets: Vec<u64>,
    /// Known once drawn. The vertices themselves are drawn again when the caller has room.
    vertex_count: usize,
}

/// Spatial hit-query adapter bridging [`PageSpatialIndex`] into `ink-brushes` [`ScribbleDetector`].
struct EngineInkHitQuery<'a> {
    spatial_index: &'a PageSpatialIndex,
}

impl InkHitQuery for EngineInkHitQuery<'_> {
    fn query_segment_hits(
        &self,
        p0: [f32; 2],
        p1: [f32; 2],
        radius_pt: f32,
        out_ids: &mut Vec<u64>,
    ) {
        let hits = self.spatial_index.query_capsule(p0, p1, radius_pt);
        for entity in hits {
            if matches!(
                entity.kind,
                EntityKind::Handwriting | EntityKind::Highlighter
            ) {
                out_ids.push(entity.id);
            }
        }
    }

    fn stroke_bounding_box(&self, stroke_id: u64) -> Option<([f32; 2], [f32; 2])> {
        self.spatial_index.stroke_aabb(stroke_id)
    }
}

fn transient(sample: &RawTouchSample) -> bool {
    sample.phase == TouchPhase::Predicted as u8 || sample.flags & touch_flags::HOVER != 0
}

/// Return the drawing prefix, excluding the stationary samples and the lift itself.
fn held_prefix(samples: &[RawTouchSample]) -> Option<(usize, f32)> {
    let (lift, movement) = samples.split_last()?;
    if lift.phase != TouchPhase::Ended as u8 {
        return None;
    }
    let cfg = HoldDetectorConfig::default();
    let zoom = f64::from(lift.zoom_scale);
    let mut nearest = f64::INFINITY;
    let mut end = None;
    for (i, sample) in movement.iter().enumerate().rev() {
        let drift = f64::from(sample.x - lift.x).hypot(f64::from(sample.y - lift.y)) * zoom;
        if drift > cfg.max_drift_screen_pt {
            break;
        }
        // A stationary Pencil may send nothing between the last move and the lift.
        if sample.timestamp_sec + cfg.hold_duration_s <= lift.timestamp_sec && drift <= nearest {
            nearest = drift;
            end = Some(i + 1);
        }
    }
    let count = end?;
    let mut length = 0.0;
    for pair in movement.get(..count)?.windows(2) {
        let [a, b] = pair else { continue };
        length += f64::from(a.x - b.x).hypot(f64::from(a.y - b.y)) * zoom;
        if length >= cfg.min_stroke_length_pt {
            return Some((count, lift.zoom_scale));
        }
    }
    None
}

/// Opaque engine handle owned by the native host shell (`Swift` / `Kotlin`).
#[derive(Debug)]
pub struct InkEngine {
    pipeline: Box<LiveStrokePipeline>,
    brush_engine: Box<BrushEngine>,
    active_stroke: Option<StrokeRenderState>,
    pending: Vec<RawTouchSample>,
    predicted_samples: Vec<RawTouchSample>,
    predicted_points: Vec<StrokePoint>,
    committed_rdp_points: Vec<StrokePoint>,
    live_raw_points: Vec<StrokePoint>,
    scratch_live_points: Vec<StrokePoint>,
    /// `scratch_live_points` with the brush's own widths and line snapping applied.
    baked_live_points: Vec<StrokePoint>,
    last_sample_timestamp: Option<f64>,
    last_finished_points: Vec<StrokePoint>,
    /// The mesh of the current call. Every call draws its own.
    scratch_out_ribbon: Vec<InkRibbonVertex>,
    /// Frames of `scratch_out_ribbon`, for calls that write [`InkVertex`].
    scratch_out_frames: Vec<RibbonVertexFrame>,
    scratch_out_stamps: Vec<StampInstance>,
    pending_end: Option<PendingStrokeEnd>,
    pending_eraser_splits: Vec<EraserSplitDescriptorC>,
    pending_eraser_points: Vec<StrokePoint>,
    spatial_index: PageSpatialIndex,
    stored_strokes: HashMap<u64, StoredPageStroke>,
    id_to_internal: HashMap<(u64, u64), u64>,
    next_internal_id: u64,
    next_replacement_lo: u64,
    max_pending_capacity: usize,
    scribble_to_erase: bool,
    last_error: Cell<InkFfiStatus>,
}

const _: () = assert!(size_of::<InkEngine>() > 0);

#[inline]
const fn entity_kind_for_brush(brush: &BrushConfigC) -> EntityKind {
    match brush.brush_kind {
        5 => EntityKind::Highlighter,
        9 => EntityKind::Tape,
        _ => EntityKind::Handwriting,
    }
}

#[inline]
fn effective_stroke_width(brush: &BrushConfigC) -> f32 {
    if brush.base_width.is_finite() && brush.base_width > 0.0 {
        brush.base_width
    } else {
        DEFAULT_BASE_WIDTH_PT
    }
}

/// Pencil and brushes made of [`StampInstance`]s. They have no triangle geometry: a ribbon in
/// their place would be a solid line of the wrong shape and opacity.
#[inline]
const fn is_stamp_brush(kind: BrushKind) -> bool {
    matches!(
        kind,
        BrushKind::GraphitePencil | BrushKind::Watercolor | BrushKind::SoftBrush
    )
}

/// The brush engine ran out of its own fixed space. That is never `BufferTooSmall`: the caller
/// would grow its buffer and try again for ever.
const fn status_from_render_error(err: BrushRenderError) -> InkFfiStatus {
    match err {
        BrushRenderError::BufferTooSmall => InkFfiStatus::OutOfMemory,
        BrushRenderError::NonPersistentBrush => InkFfiStatus::InvalidArgument,
    }
}

/// Expanded triangle list in engine memory of fixed size.
trait MeshBuffer {
    /// Vertex layout the caller gets.
    type Vertex: Copy;

    fn vertices(&self) -> &[InkRibbonVertex];
    fn capacity(&self) -> usize;
    fn push(&mut self, vertex: InkRibbonVertex, frame: RibbonVertexFrame);
    fn clear(&mut self);

    /// # Safety
    /// `out` must be aligned, writable for all `vertices` and must not overlap them.
    unsafe fn write_to(&self, out: *mut Self::Vertex);
}

impl MeshBuffer for Vec<InkRibbonVertex> {
    type Vertex = InkRibbonVertex;

    fn vertices(&self) -> &[InkRibbonVertex] {
        self
    }

    fn capacity(&self) -> usize {
        self.capacity()
    }

    #[inline]
    fn push(&mut self, vertex: InkRibbonVertex, _frame: RibbonVertexFrame) {
        self.push(vertex);
    }

    fn clear(&mut self) {
        self.clear();
    }

    unsafe fn write_to(&self, out: *mut InkRibbonVertex) {
        // SAFETY: Upheld by the caller.
        let _ = unsafe { write_slice_uninit(out, self) };
    }
}

/// Mesh for [`InkVertex`] output. Kept as ribbon vertices and frames, which take 36 instead of 56
/// bytes and share their memory with the ribbon path.
struct FullMesh<'a> {
    vertices: &'a mut Vec<InkRibbonVertex>,
    frames: &'a mut Vec<RibbonVertexFrame>,
}

impl<'a> FullMesh<'a> {
    fn cleared(
        vertices: &'a mut Vec<InkRibbonVertex>,
        frames: &'a mut Vec<RibbonVertexFrame>,
    ) -> Self {
        vertices.clear();
        frames.clear();
        Self { vertices, frames }
    }
}

impl MeshBuffer for FullMesh<'_> {
    type Vertex = InkVertex;

    fn vertices(&self) -> &[InkRibbonVertex] {
        self.vertices
    }

    fn capacity(&self) -> usize {
        self.vertices.capacity().min(self.frames.capacity())
    }

    #[inline]
    fn push(&mut self, vertex: InkRibbonVertex, frame: RibbonVertexFrame) {
        self.vertices.push(vertex);
        self.frames.push(frame);
    }

    fn clear(&mut self) {
        self.vertices.clear();
        self.frames.clear();
    }

    unsafe fn write_to(&self, out: *mut InkVertex) {
        for (i, (&vertex, frame)) in self.vertices.iter().zip(self.frames.iter()).enumerate() {
            // SAFETY: `i` is below the number of vertices, which `out` holds per caller contract.
            unsafe { out.add(i).write(frame.widen(vertex)) };
        }
    }
}

fn compute_aabb(positions: impl Iterator<Item = [f32; 2]>) -> ([f32; 2], [f32; 2]) {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut any = false;
    for [x, y] in positions {
        if x.is_finite() && y.is_finite() {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
            any = true;
        }
    }
    if any {
        ([min_x, min_y], [max_x, max_y])
    } else {
        ([0.0, 0.0], [0.0, 0.0])
    }
}

fn compute_aabb_stamps(stamps: &[StampInstance]) -> ([f32; 2], [f32; 2]) {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut any = false;
    for s in stamps {
        let [cx, cy] = s.center;
        let [rx, ry] = s.size;
        if cx.is_finite() && cy.is_finite() && rx.is_finite() && ry.is_finite() {
            let ax = rx.abs();
            let ay = ry.abs();
            min_x = min_x.min(cx - ax);
            min_y = min_y.min(cy - ay);
            max_x = max_x.max(cx + ax);
            max_y = max_y.max(cy + ay);
            any = true;
        }
    }
    if any {
        ([min_x, min_y], [max_x, max_y])
    } else {
        ([0.0, 0.0], [0.0, 0.0])
    }
}

fn compute_polyline_arc_length(points: &[StrokePoint]) -> f32 {
    let mut total = 0.0_f64;
    for pair in points.windows(2) {
        if let (Some(a), Some(b)) = (pair.first(), pair.get(1)) {
            let dx = f64::from(b.x) - f64::from(a.x);
            let dy = f64::from(b.y) - f64::from(a.y);
            let seg = dx.hypot(dy);
            if seg.is_finite() {
                total += seg;
            }
        }
    }
    total as f32
}

fn distribute_duration_across_snapped(snapped: &mut [StrokePoint], total_dt_us: u64) {
    if total_dt_us == 0 || snapped.len() < 2 {
        return;
    }
    let segments = (snapped.len() - 1) as u64;
    let per_seg = total_dt_us / segments;
    let remainder = total_dt_us % segments;
    if let Some(first) = snapped.first_mut() {
        first.dt_micros = 0;
    }
    if let Some(tail) = snapped.get_mut(1..) {
        let last_idx = tail.len().saturating_sub(1);
        for (idx, pt) in tail.iter_mut().enumerate() {
            let extra = if idx == last_idx { remainder } else { 0 };
            let dt = per_seg.saturating_add(extra);
            pt.dt_micros = u32::try_from(dt).unwrap_or(u32::MAX);
        }
    }
}

fn stroke_hits_circle(points: &[StrokePoint], center: [f32; 2], radius: f32) -> bool {
    let Some(first) = points.first() else {
        return false;
    };
    if points.len() == 1 {
        let dx = f64::from(first.x) - f64::from(center[0]);
        let dy = f64::from(first.y) - f64::from(center[1]);
        let half_w = if first.width.is_finite() && first.width > 0.0 {
            0.5 * f64::from(first.width)
        } else {
            0.0
        };
        let reach = f64::from(radius) + half_w;
        return dx * dx + dy * dy <= reach * reach;
    }

    let (pts_hit, _) = slice_stroke_points_by_capsule(points, center, center, radius);
    if pts_hit {
        return true;
    }
    let capsule = build_eraser_capsule(center, center, radius);
    if capsule.is_empty() {
        return false;
    }
    stroke_points_to_ribbon_polygon(points)
        .is_some_and(|ribbon| slice_stroke_polygon(&[ribbon], &capsule).0)
}

/// Frame of a laser trail vertex. The trail is a list of left/right border pairs, so a vertex's
/// partner lies straight across the line.
fn laser_trail_frame(verts: &[InkRibbonVertex], idx: usize) -> Option<RibbonVertexFrame> {
    let [x, y] = verts.get(idx)?.pos;
    let [across_x, across_y] = verts.get(idx ^ 1)?.pos;
    let (dx, dy) = (x - across_x, y - across_y);
    let width = dx.hypot(dy);
    let normal = if width > 0.0 {
        [dx / width, dy / width]
    } else {
        [0.0, 1.0]
    };
    Some(RibbonVertexFrame { normal, width })
}

/// Appends the triangles of `output` to `dst` as an expanded list, without growing `dst`, which
/// is engine memory of fixed size.
///
/// Stamps are not triangles, so [`BrushRenderOutput::Stamps`] appends nothing.
fn append_triangles<M: MeshBuffer>(
    output: &BrushRenderOutput<'_>,
    extra_flags: u32,
    dst: &mut M,
) -> Result<(), InkFfiStatus> {
    let (verts, frames, indices) = match *output {
        BrushRenderOutput::Ribbon {
            vertices,
            frames,
            indices,
            ..
        } => (vertices, Some(frames), indices),
        BrushRenderOutput::EphemeralLaser {
            trail_vertices,
            trail_indices,
            ..
        } => (trail_vertices, None, trail_indices),
        BrushRenderOutput::Stamps { .. } => return Ok(()),
    };
    let Some(new_len) = dst.vertices().len().checked_add(indices.len()) else {
        return Err(InkFfiStatus::OutOfMemory);
    };
    if new_len > dst.capacity() {
        return Err(InkFfiStatus::OutOfMemory);
    }
    for &idx in indices {
        let idx = idx as usize;
        let frame = match frames {
            Some(frames) => frames.get(idx).copied(),
            None => laser_trail_frame(verts, idx),
        };
        let (Some(&vertex), Some(frame)) = (verts.get(idx), frame) else {
            return Err(InkFfiStatus::InvalidArgument);
        };
        let mut vertex = vertex;
        vertex.flags |= extra_flags;
        dst.push(vertex, frame);
    }
    Ok(())
}

/// Draws points that already carry the brush's widths, exactly as a reopened document does.
fn append_baked_stroke<M: MeshBuffer>(
    brush_engine: &mut BrushEngine,
    state: &StrokeRenderState,
    points: &[StrokePoint],
    dst: &mut M,
) -> Result<(), InkFfiStatus> {
    let output = brush_engine
        .render_persisted_stroke(&state.desc, points, state.stroke_seed)
        .map_err(status_from_render_error)?;
    append_triangles(&output, 0, dst)
}

/// Writes the brush's own widths and line snapping for `points` into `baked`, whose capacity must
/// hold them all.
fn bake_points(
    brush_engine: &BrushEngine,
    desc: &BrushDescriptor,
    points: &[StrokePoint],
    baked: &mut Vec<StrokePoint>,
) -> Result<(), InkFfiStatus> {
    baked.clear();
    if points.len() > baked.capacity() {
        return Err(InkFfiStatus::OutOfMemory);
    }
    baked.resize(points.len(), StrokePoint::default());
    let written = brush_engine
        .bake_ribbon_widths(desc, points, baked)
        .map_err(status_from_render_error)?;
    baked.truncate(written);
    Ok(())
}

/// Triangles of the stroke in progress plus its predicted tail. Returns how many vertices belong
/// to the real stroke.
///
/// Both vertex layouts and `ink_stroke_end` share this route (bake, then draw the baked points),
/// so lifting the pen or reopening the document cannot change a stroke's look.
fn append_live_stroke<M: MeshBuffer>(
    brush_engine: &mut BrushEngine,
    active: &StrokeRenderState,
    points: &[StrokePoint],
    predicted: &[StrokePoint],
    baked: &mut Vec<StrokePoint>,
    dst: &mut M,
) -> Result<usize, InkFfiStatus> {
    let desc = &active.desc;
    if points.is_empty() || is_stamp_brush(desc.kind) {
        return Ok(0);
    }
    if !desc.is_persistent() {
        let output = brush_engine
            .render_stroke(desc, points, active.stroke_seed)
            .map_err(status_from_render_error)?;
        append_triangles(&output, 0, dst)?;
        return Ok(dst.vertices().len());
    }

    bake_points(brush_engine, desc, points, baked)?;
    append_baked_stroke(brush_engine, active, baked, dst)?;
    let committed = dst.vertices().len();

    if !predicted.is_empty() && desc.accepts_predicted_samples() {
        let anchor = baked.last().copied();
        let continuation = PredictedStrokeContinuation {
            anchor_point: anchor,
            prior_arc_length_pt: compute_polyline_arc_length(baked),
            prior_width_pt: anchor.map_or(effective_stroke_width(&active.brush), |p| p.width),
        };
        if let Ok(Some(output)) =
            brush_engine.render_predicted_stroke(desc, predicted, continuation, active.stroke_seed)
        {
            append_triangles(&output, VERTEX_FLAG_PREDICTED, dst)?;
        }
    }
    Ok(committed)
}

/// Copies a triangle mesh and its patch header to the caller.
///
/// # Safety
/// `out_verts` must be non-null, aligned, valid for writes of `out_cap` elements and must not
/// overlap `mesh`. When non-null, `out_patch` must be aligned and writable.
unsafe fn write_mesh<M: MeshBuffer>(
    state: &StrokeRenderState,
    mesh: &M,
    committed: usize,
    out_verts: *mut M::Vertex,
    out_cap: usize,
    out_patch: *mut StrokePatchHeader,
) -> Result<u64, InkFfiStatus> {
    let verts = mesh.vertices();
    if verts.len() > out_cap {
        return Err(InkFfiStatus::BufferTooSmall);
    }
    let packed = pack_delta_checked(0, verts.len()).ok_or(InkFfiStatus::InvalidArgument)?;
    let vertex_count = u32::try_from(verts.len()).map_err(|_| InkFfiStatus::InvalidArgument)?;
    let frozen_vertex_count =
        u32::try_from(committed).map_err(|_| InkFfiStatus::InvalidArgument)?;

    // SAFETY: `out_verts` holds `out_cap >= verts.len()` elements per caller contract.
    unsafe { mesh.write_to(out_verts) };
    let (dirty_min, dirty_max) = compute_aabb(verts.iter().map(|v| v.pos));
    // SAFETY: Caller verified `out_patch` is null or aligned and writable.
    unsafe {
        write_optional_uninit(
            out_patch,
            StrokePatchHeader {
                stroke_id_lo: state.id_lo,
                stroke_id_hi: state.id_hi,
                first_vertex_offset: 0,
                vertex_count,
                frozen_vertex_count,
                stamp_count: 0,
                dirty_min,
                dirty_max,
            },
        );
    }
    Ok(packed)
}

/// Copies stamp instances and their patch header to the caller.
///
/// # Safety
/// The output must hold `out_cap` aligned, writable elements. A non-null patch must
/// be aligned and writable. Both outputs must be disjoint from each other and the engine.
unsafe fn write_stamps(
    state: &StrokeRenderState,
    stamps: &[StampInstance],
    out_stamps: *mut StampInstance,
    out_cap: usize,
    out_patch: *mut StrokePatchHeader,
) -> Result<u64, InkFfiStatus> {
    let required = stamps.len();
    if required > out_cap {
        return Err(InkFfiStatus::BufferTooSmall);
    }
    let packed = pack_delta_checked(0, required).ok_or(InkFfiStatus::InvalidArgument)?;
    let written_u32 = u32::try_from(required).map_err(|_| InkFfiStatus::InvalidArgument)?;

    // SAFETY: Caller verified `out_stamps` is non-null, aligned, non-overlapping, and valid
    // for `out_cap >= required` writes.
    let _ = unsafe { write_slice_uninit(out_stamps, stamps) };
    let (dirty_min, dirty_max) = compute_aabb_stamps(stamps);
    // SAFETY: Caller verified `out_patch` is null or aligned and writable.
    unsafe {
        write_optional_uninit(
            out_patch,
            StrokePatchHeader {
                stroke_id_lo: state.id_lo,
                stroke_id_hi: state.id_hi,
                first_vertex_offset: 0,
                vertex_count: 0,
                frozen_vertex_count: 0,
                stamp_count: written_u32,
                dirty_min,
                dirty_max,
            },
        );
    }
    Ok(packed)
}

/// Borrows only the page maps so the brush engine and output scratch remain available.
fn stored_render_inputs<'a>(
    ids: &HashMap<(u64, u64), u64>,
    strokes: &'a HashMap<u64, StoredPageStroke>,
    id: (u64, u64),
) -> Result<(StrokeRenderState, &'a [StrokePoint]), InkFfiStatus> {
    let stroke = ids
        .get(&id)
        .and_then(|internal| strokes.get(internal))
        .ok_or(InkFfiStatus::InvalidArgument)?;
    let state = StrokeRenderState::new(stroke.id_lo, stroke.id_hi, stroke.layer_id, stroke.brush);
    Ok((state, &stroke.points))
}

impl InkEngine {
    fn try_new(max_vertex_capacity: usize, max_stamp_capacity: usize) -> Option<Self> {
        fn preallocate<T>(capacity: usize) -> Option<Vec<T>> {
            let mut vec = Vec::new();
            vec.try_reserve_exact(capacity).ok()?;
            Some(vec)
        }

        if max_vertex_capacity > MAX_ABI_VERTEX_CAPACITY
            || max_stamp_capacity > MAX_ABI_STAMP_CAPACITY
        {
            return None;
        }

        let max_pending_capacity = max_vertex_capacity.max(MIN_PENDING_CAPACITY);
        let stamp_cap =
            max_stamp_capacity.clamp(MIN_STAMP_SCRATCH_CAPACITY, MAX_STAMP_SCRATCH_CAPACITY);
        // Two samples per point, up to what the largest brush engine draws. An engine that takes
        // fewer points gets a proportional share of the default mesh.
        let brush_points = max_pending_capacity.min(DEFAULT_RIBBON_POINT_CAPACITY);
        let mesh_samples =
            (2 * brush_points).clamp(MIN_MESH_SAMPLES, DEFAULT_RIBBON_POINT_CAPACITY);
        let mesh_share = |capacity: usize| capacity / DEFAULT_RIBBON_POINT_CAPACITY * mesh_samples;
        let index_cap = mesh_share(DEFAULT_RIBBON_INDEX_CAPACITY);

        let pending = preallocate(max_pending_capacity)?;
        let predicted_samples = preallocate(DEFAULT_PREDICTED_CAPACITY)?;
        let predicted_points = preallocate(DEFAULT_PREDICTED_CAPACITY)?;
        let committed_rdp_points = preallocate(max_pending_capacity)?;
        let live_raw_points = preallocate(max_pending_capacity)?;
        let scratch_live_points = preallocate(max_pending_capacity)?;
        let baked_live_points = preallocate(max_pending_capacity)?;
        let last_finished_points = preallocate(max_pending_capacity)?;
        let scratch_out_ribbon = preallocate(index_cap)?;
        let scratch_out_frames = preallocate(index_cap)?;
        let scratch_out_stamps = preallocate(stamp_cap)?;
        let pending_eraser_splits = preallocate(DEFAULT_SPLIT_CAPACITY)?;
        let pending_eraser_points = preallocate(max_pending_capacity)?;

        let pipeline = Box::new(LiveStrokePipeline::new(InkPipelineOptions::default()).ok()?);
        let brush_engine = Box::new(BrushEngine::with_capacities(
            brush_points,
            mesh_share(DEFAULT_RIBBON_VERTEX_CAPACITY),
            index_cap,
            stamp_cap,
        ));

        Some(Self {
            pipeline,
            brush_engine,
            active_stroke: None,
            pending,
            predicted_samples,
            predicted_points,
            committed_rdp_points,
            live_raw_points,
            scratch_live_points,
            baked_live_points,
            last_sample_timestamp: None,
            last_finished_points,
            scratch_out_ribbon,
            scratch_out_frames,
            scratch_out_stamps,
            pending_end: None,
            pending_eraser_splits,
            pending_eraser_points,
            spatial_index: PageSpatialIndex::new(),
            stored_strokes: HashMap::new(),
            id_to_internal: HashMap::new(),
            next_internal_id: 1,
            next_replacement_lo: 1,
            max_pending_capacity,
            scribble_to_erase: true,
            last_error: Cell::new(InkFfiStatus::Ok),
        })
    }

    #[inline]
    pub(crate) fn set_last_error(&self, status: InkFfiStatus) {
        self.last_error.set(status);
    }

    fn drain_rdp_window(&mut self) {
        while let Some(pt) = self.pipeline.scratch_mut().rdp_window.pop_front() {
            if self.committed_rdp_points.len() < self.committed_rdp_points.capacity() {
                self.committed_rdp_points.push(pt);
            }
        }
    }

    /// Assembles the full live stroke polyline (frozen 3D-RDP prefix + open RDP window + unfrozen
    /// width-stage tail) into `self.scratch_live_points` with zero heap allocations.
    fn collect_live_points(&mut self) {
        self.scratch_live_points.clear();
        let cap = self.scratch_live_points.capacity();

        for &pt in &self.committed_rdp_points {
            if self.scratch_live_points.len() >= cap {
                break;
            }
            self.scratch_live_points.push(pt);
        }

        let rdp_tail = self.pipeline.rdp_preview_tail();
        let tail_slice = if self.committed_rdp_points.is_empty() {
            rdp_tail
        } else {
            rdp_tail.get(1..).unwrap_or(&[])
        };
        for &pt in tail_slice {
            if self.scratch_live_points.len() >= cap {
                break;
            }
            self.scratch_live_points.push(pt);
        }

        let width_stage = self.pipeline.width_stage();
        let base_seq = width_stage.base_seq();
        let rdp_fed = self.pipeline.rdp_fed_count();
        let skip = rdp_fed.saturating_sub(base_seq);
        if let Some(unfrozen) = width_stage.stroke_points().get(skip..) {
            for &pt in unfrozen {
                if self.scratch_live_points.len() >= cap {
                    break;
                }
                self.scratch_live_points.push(pt);
            }
        }

        if self.scratch_live_points.is_empty() && !self.live_raw_points.is_empty() {
            for &pt in &self.live_raw_points {
                if self.scratch_live_points.len() >= cap {
                    break;
                }
                self.scratch_live_points.push(pt);
            }
        }
    }

    fn alloc_internal_id(&mut self) -> Option<u64> {
        let id = self.next_internal_id;
        self.next_internal_id = id.checked_add(1)?;
        Some(id)
    }

    fn alloc_replacement_uuid(&mut self) -> Option<(u64, u64)> {
        let lo = self.next_replacement_lo;
        self.next_replacement_lo = lo.checked_add(1)?;
        Some((lo, REPLACEMENT_UUID_HI_PREFIX))
    }

    fn upsert_page_stroke_internal(
        &mut self,
        id_lo: u64,
        id_hi: u64,
        layer_id: u32,
        brush: BrushConfigC,
        points: &[StrokePoint],
    ) -> InkFfiStatus {
        let key = (id_lo, id_hi);
        let internal_id = if let Some(&existing) = self.id_to_internal.get(&key) {
            let _ = self.spatial_index.remove_by_id(existing);
            existing
        } else {
            let Some(new_id) = self.alloc_internal_id() else {
                return InkFfiStatus::OutOfMemory;
            };
            self.id_to_internal.insert(key, new_id);
            new_id
        };

        let kind = entity_kind_for_brush(&brush);
        for chunk in index_stroke_chunks(internal_id, layer_id, kind, points) {
            self.spatial_index.insert(chunk);
        }
        self.stored_strokes.insert(
            internal_id,
            StoredPageStroke {
                id_lo,
                id_hi,
                layer_id,
                brush,
                points: points.to_vec(),
            },
        );
        InkFfiStatus::Ok
    }

    fn remove_page_stroke_by_internal_id(&mut self, internal_id: u64) -> Option<StoredPageStroke> {
        let _ = self.spatial_index.remove_by_id(internal_id);
        let removed = self.stored_strokes.remove(&internal_id)?;
        let _ = self.id_to_internal.remove(&(removed.id_lo, removed.id_hi));
        Some(removed)
    }

    fn clear_active_stroke_state(&mut self) {
        self.pipeline.cancel_stroke();
        self.active_stroke = None;
        self.pending.clear();
        self.predicted_samples.clear();
        self.predicted_points.clear();
        self.committed_rdp_points.clear();
        self.live_raw_points.clear();
        self.scratch_live_points.clear();
        self.baked_live_points.clear();
        self.last_sample_timestamp = None;
        self.pending_end = None;
    }

    /// Tessellates the active stroke (+ optional transient predicted continuation) into `out_verts`.
    ///
    /// Writes nothing for stamp brushes; see [`ink_tessellate_stamps_into`].
    ///
    /// # Safety
    /// `out_verts` must be non-null, aligned for `InkVertex`, non-overlapping with engine buffers,
    /// and valid for writes of `out_cap` elements (`out_cap * size_of::<InkVertex>() <= isize::MAX`).
    /// When non-null, `out_patch` must be aligned and writable.
    unsafe fn tessellate_active_full(
        &mut self,
        out_verts: *mut InkVertex,
        out_cap: usize,
        out_patch: *mut StrokePatchHeader,
    ) -> Result<u64, InkFfiStatus> {
        let Some(active) = self.active_stroke.clone() else {
            return Err(InkFfiStatus::StrokeNotActive);
        };
        self.collect_live_points();
        let mut mesh =
            FullMesh::cleared(&mut self.scratch_out_ribbon, &mut self.scratch_out_frames);
        let committed = append_live_stroke(
            &mut self.brush_engine,
            &active,
            &self.scratch_live_points,
            &self.predicted_points,
            &mut self.baked_live_points,
            &mut mesh,
        )?;
        // SAFETY: Upheld by the caller.
        unsafe { write_mesh(&active, &mesh, committed, out_verts, out_cap, out_patch) }
    }

    /// [`Self::tessellate_active_full`] in the lightweight 24-byte `InkRibbonVertex` layout.
    ///
    /// # Safety
    /// `out_verts` must be non-null, aligned for `InkRibbonVertex`, non-overlapping with engine
    /// buffers, and valid for writes of `out_cap` elements. When non-null, `out_patch` must be
    /// aligned and writable.
    unsafe fn tessellate_active_ribbon(
        &mut self,
        out_verts: *mut InkRibbonVertex,
        out_cap: usize,
        out_patch: *mut StrokePatchHeader,
    ) -> Result<u64, InkFfiStatus> {
        let Some(active) = self.active_stroke.clone() else {
            return Err(InkFfiStatus::StrokeNotActive);
        };
        self.collect_live_points();
        self.scratch_out_ribbon.clear();
        let committed = append_live_stroke(
            &mut self.brush_engine,
            &active,
            &self.scratch_live_points,
            &self.predicted_points,
            &mut self.baked_live_points,
            &mut self.scratch_out_ribbon,
        )?;
        let verts = &self.scratch_out_ribbon;
        // SAFETY: Upheld by the caller.
        unsafe { write_mesh(&active, verts, committed, out_verts, out_cap, out_patch) }
    }

    /// Tessellates stamp instances for stamp-family brushes (`GraphitePencil`, `Watercolor`,
    /// `SoftBrush`) via `ink-brushes::BrushEngine` into `out_stamps`.
    ///
    /// # Safety
    /// `out_stamps` must be non-null, aligned for `StampInstance`, non-overlapping with engine
    /// buffers, and valid for writes of `out_cap` elements. When non-null, `out_patch` must be
    /// aligned and writable.
    unsafe fn tessellate_active_stamps(
        &mut self,
        out_stamps: *mut StampInstance,
        out_cap: usize,
        out_patch: *mut StrokePatchHeader,
    ) -> Result<u64, InkFfiStatus> {
        let Some(active) = self.active_stroke.clone() else {
            return Err(InkFfiStatus::StrokeNotActive);
        };

        self.collect_live_points();
        self.scratch_out_stamps.clear();

        let draws_stamps = is_stamp_brush(active.desc.kind);
        if draws_stamps && !self.scratch_live_points.is_empty() {
            let output = self
                .brush_engine
                .render_stroke(&active.desc, &self.scratch_live_points, active.stroke_seed)
                .map_err(status_from_render_error)?;

            if let BrushRenderOutput::Stamps { instances, .. } = output {
                if instances.len() > self.scratch_out_stamps.capacity() {
                    return Err(InkFfiStatus::OutOfMemory);
                }
                self.scratch_out_stamps.extend_from_slice(instances);
            }
        }

        if draws_stamps
            && !self.predicted_points.is_empty()
            && active.desc.accepts_predicted_samples()
        {
            let continuation = PredictedStrokeContinuation {
                anchor_point: self.scratch_live_points.last().copied(),
                prior_arc_length_pt: compute_polyline_arc_length(&self.scratch_live_points),
                prior_width_pt: self
                    .scratch_live_points
                    .last()
                    .map_or(effective_stroke_width(&active.brush), |p| p.width),
            };
            if let Ok(Some(BrushRenderOutput::Stamps { instances, .. })) =
                self.brush_engine.render_predicted_stroke(
                    &active.desc,
                    &self.predicted_points,
                    continuation,
                    active.stroke_seed,
                )
            {
                let remaining = self
                    .scratch_out_stamps
                    .capacity()
                    .saturating_sub(self.scratch_out_stamps.len());
                if instances.len() > remaining {
                    return Err(InkFfiStatus::OutOfMemory);
                }
                self.scratch_out_stamps.extend_from_slice(instances);
            }
        }

        // SAFETY: Upheld by the caller.
        unsafe {
            write_stamps(
                &active,
                &self.scratch_out_stamps,
                out_stamps,
                out_cap,
                out_patch,
            )
        }
    }

    /// Fills the scratch mesh with the finished stroke and returns the area it changes.
    ///
    /// A stroke too large for the engine's fixed buffers yields no vertices and `OutOfMemory`,
    /// but it is finished all the same: left open, it could never be saved.
    fn draw_finished_stroke(
        &mut self,
        active: &StrokeRenderState,
        points: &[StrokePoint],
    ) -> ([f32; 2], [f32; 2], InkFfiStatus) {
        let mut mesh =
            FullMesh::cleared(&mut self.scratch_out_ribbon, &mut self.scratch_out_frames);
        if points.is_empty() {
            return ([0.0; 2], [0.0; 2], InkFfiStatus::Ok);
        }
        if is_stamp_brush(active.desc.kind) {
            // This call has no stamp output. The caller draws the exported points as stamps and
            // still needs to know where.
            if let Ok(BrushRenderOutput::Stamps { instances, .. }) = self
                .brush_engine
                .render_persisted_stroke(&active.desc, points, active.stroke_seed)
            {
                let (lo, hi) = compute_aabb_stamps(instances);
                return (lo, hi, InkFfiStatus::Ok);
            }
        } else {
            let drawn = if active.desc.is_persistent() {
                append_baked_stroke(&mut self.brush_engine, active, points, &mut mesh)
            } else {
                append_live_stroke(
                    &mut self.brush_engine,
                    active,
                    points,
                    &[],
                    &mut self.baked_live_points,
                    &mut mesh,
                )
                .map(|_| ())
            };
            if drawn.is_ok() {
                let (lo, hi) = compute_aabb(mesh.vertices.iter().map(|v| v.pos));
                return (lo, hi, InkFfiStatus::Ok);
            }
            mesh.clear();
        }
        // A flat pencil, the widest case, reaches 3.3 widths off its path.
        let base = effective_stroke_width(&active.brush);
        let margin = 4.0 * points.iter().map(|p| p.width).fold(base, f32::max);
        let ([min_x, min_y], [max_x, max_y]) = compute_aabb(points.iter().map(|p| [p.x, p.y]));
        (
            [min_x - margin, min_y - margin],
            [max_x + margin, max_y + margin],
            InkFfiStatus::OutOfMemory,
        )
    }

    /// Points of the finished freehand stroke, with the brush's own widths.
    fn finished_points(
        &self,
        active: &StrokeRenderState,
    ) -> Result<Vec<StrokePoint>, InkFfiStatus> {
        let mut points = if self.committed_rdp_points.is_empty() {
            &self.live_raw_points
        } else {
            &self.committed_rdp_points
        };
        if !active.desc.is_persistent() {
            return Ok(points.clone());
        }
        // Simplifying moves points by a fraction of a point. That is invisible along a line, but
        // it turns the flat end of a stroke shorter than the pen is wide.
        let (lo, hi) = compute_aabb(self.scratch_live_points.iter().map(|p| [p.x, p.y]));
        let short = SHORT_STROKE_WIDTHS * effective_stroke_width(&active.brush);
        let extent = (hi[0] - lo[0]).hypot(hi[1] - lo[1]);
        if extent <= short && !self.scratch_live_points.is_empty() {
            points = &self.scratch_live_points;
        }
        // Exported points are drawn as they are when the document is reopened.
        let mut baked = Vec::with_capacity(points.len());
        bake_points(&self.brush_engine, &active.desc, points, &mut baked)?;
        Ok(baked)
    }

    /// The hold has already affected smoothing and pressure. Replay only if recognition failed.
    fn finish_without_hold(
        &mut self,
        active: &StrokeRenderState,
        count: usize,
    ) -> Result<(), InkFfiStatus> {
        self.pipeline
            .begin_stroke(active.id_lo, active.id_hi, active.brush)
            .map_err(|_| InkFfiStatus::InvalidArgument)?;
        self.committed_rdp_points.clear();
        self.live_raw_points.truncate(count);
        for i in 0..count {
            let sample = self.pending.get(i).ok_or(InkFfiStatus::InvalidArgument)?;
            self.pipeline
                .push_sample(*sample)
                .map_err(|_| InkFfiStatus::InvalidArgument)?;
            self.drain_rdp_window();
        }
        self.collect_live_points();
        self.pipeline
            .end_stroke()
            .map_err(|_| InkFfiStatus::InvalidArgument)?;
        self.drain_rdp_window();
        Ok(())
    }

    fn prepare_stroke_end(&mut self, active: &StrokeRenderState) -> Result<(), InkFfiStatus> {
        if self.pending_end.is_some() {
            return Ok(());
        }

        self.collect_live_points();
        let _ = self.pipeline.end_stroke();
        self.drain_rdp_window();

        let total_dt_us: u64 = self
            .live_raw_points
            .iter()
            .map(|pt| u64::from(pt.dt_micros))
            .sum();

        // 1. 0-ms pure geometric ScribbleToErase check over existing page ink.
        let hit_query = EngineInkHitQuery {
            spatial_index: &self.spatial_index,
        };
        let scribble = ScribbleDetector::with_defaults().evaluate_for_brush(
            &self.live_raw_points,
            &active.desc,
            &hit_query,
        );

        let (gesture_kind, final_points, scribble_targets) = if self.scribble_to_erase
            && scribble.is_scribble
            && !scribble.target_stroke_ids.is_empty()
        {
            (
                GESTURE_SCRIBBLE_ERASED,
                Vec::new(),
                scribble.target_stroke_ids,
            )
        } else {
            let hold = held_prefix(&self.pending).filter(|_| {
                active.desc.is_persistent() && active.desc.kind != BrushKind::MaskingTape
            });
            let recognized = if let Some((count, zoom)) = hold {
                let outline = self
                    .live_raw_points
                    .get(..count)
                    .ok_or(InkFfiStatus::InvalidArgument)?;
                bake_points(
                    &self.brush_engine,
                    &active.desc,
                    outline,
                    &mut self.baked_live_points,
                )?;
                // Recognition thresholds are screen distances. Keep pen widths in page points.
                for (point, raw) in self.baked_live_points.iter_mut().zip(outline) {
                    point.x = raw.x * zoom;
                    point.y = raw.y * zoom;
                }
                let mut options = ShapeRecognizerOptions::default();
                if self
                    .pending
                    .last()
                    .is_some_and(|s| s.flags & touch_flags::RULER_GUIDED != 0)
                {
                    options.snap_angles_deg = 0.0;
                }
                recognize_shape(&self.baked_live_points, options).map(|mut shape| {
                    for pt in &mut shape.snapped_points {
                        pt.x /= zoom;
                        pt.y /= zoom;
                    }
                    shape
                })
            } else {
                None
            };

            if let Some(shape) = recognized {
                // Bare corners would make the brush's curve bulge between them, here and in
                // every reopened document.
                let mut points = shape.render_points();
                distribute_duration_across_snapped(&mut points, total_dt_us);
                (GESTURE_AUTO_SHAPE_SNAPPED, points, Vec::new())
            } else {
                if let Some((count, _)) = hold {
                    self.finish_without_hold(active, count)?;
                }
                let points = self.finished_points(active)?;
                (GESTURE_NORMAL_STROKE, points, Vec::new())
            }
        };

        self.pending_end = Some(PendingStrokeEnd {
            gesture_kind,
            final_points,
            scribble_targets,
            vertex_count: 0,
        });
        Ok(())
    }

    fn execute_whole_or_highlighter_erase(
        &mut self,
        center: [f32; 2],
        radius: f32,
        highlighter_only: bool,
        out: EraserOutputBuffers,
    ) -> InkFfiStatus {
        let filter = EraserContentFilter {
            erase_highlighter_only: highlighter_only,
            erase_masking_tapes: false,
        };
        let candidates = self.spatial_index.query_capsule(center, center, radius);
        let mut internal_ids: Vec<u64> = candidates
            .into_iter()
            .filter(|entity| filter.allows(entity.kind))
            .map(|entity| entity.id)
            .collect();
        internal_ids.sort_unstable();
        internal_ids.dedup();

        let mut hit_records: Vec<(u64, u64, u64)> = Vec::new();
        for internal_id in internal_ids {
            if let Some(stroke) = self.stored_strokes.get(&internal_id) {
                if stroke_hits_circle(&stroke.points, center, radius) {
                    hit_records.push((internal_id, stroke.id_lo, stroke.id_hi));
                }
            }
        }
        hit_records.sort_unstable_by_key(|&(_, lo, hi)| (hi, lo));

        if hit_records.len() > out.cap {
            // SAFETY: Caller verified `out.written` is non-null, aligned, and writable.
            unsafe {
                write_scalar_uninit(out.written, hit_records.len());
            }
            return InkFfiStatus::BufferTooSmall;
        }

        let mut lo_out = Vec::with_capacity(hit_records.len());
        let mut hi_out = Vec::with_capacity(hit_records.len());
        for (internal_id, id_lo, id_hi) in hit_records {
            let _ = self.remove_page_stroke_by_internal_id(internal_id);
            self.pending_eraser_splits.push(EraserSplitDescriptorC {
                removed_id_lo: id_lo,
                removed_id_hi: id_hi,
                replacement_id_lo: 0,
                replacement_id_hi: 0,
                first_point_offset: 0,
                point_count: 0,
                flags: ERASER_FLAG_WHOLE_REMOVED,
                reserved: 0,
            });
            lo_out.push(id_lo);
            hi_out.push(id_hi);
        }

        // SAFETY: Caller verified non-null, aligned, non-overlapping buffers cover `lo_out.len()`.
        unsafe {
            let w_lo = write_slice_uninit(out.ids_lo, &lo_out);
            let _ = write_slice_uninit(out.ids_hi, &hi_out);
            write_scalar_uninit(out.written, w_lo);
        }
        InkFfiStatus::Ok
    }

    fn collect_precision_splits(&self, center: [f32; 2], radius: f32) -> Vec<SplitStrokeResult> {
        let eraser = EraserEngine::new(EraserConfig {
            mode: EraserMode::Precision,
            radius_pt: radius,
            filter: EraserContentFilter::default(),
            auto_deselect_after_use: false,
            pressure_sensitive: false,
        });
        let mut local_piece_seq = 1u64;
        let mut splits: Vec<SplitStrokeResult> = eraser.erase_precision_stroke_points(
            &self.spatial_index,
            center,
            center,
            radius,
            |internal_id| {
                self.stored_strokes
                    .get(&internal_id)
                    .map(|s| s.points.clone())
            },
            || {
                let id = local_piece_seq;
                local_piece_seq = local_piece_seq.saturating_add(1);
                id
            },
        );

        let single_candidates = self.spatial_index.query_capsule(center, center, radius);
        let mut single_ids: Vec<u64> = single_candidates
            .into_iter()
            .filter(|entity| EraserContentFilter::default().allows(entity.kind))
            .map(|entity| entity.id)
            .collect();
        single_ids.sort_unstable();
        single_ids.dedup();
        for internal_id in single_ids {
            let already_in = splits.iter().any(|s| s.removed_stroke_id == internal_id);
            if !already_in {
                if let Some(stroke) = self.stored_strokes.get(&internal_id) {
                    if stroke.points.len() == 1
                        && stroke_hits_circle(&stroke.points, center, radius)
                    {
                        splits.push(SplitStrokeResult {
                            removed_stroke_id: internal_id,
                            layer_id: stroke.layer_id,
                            whole_removed: true,
                            remaining_polygons: Vec::new(),
                            replacement_strokes: Vec::new(),
                        });
                    }
                }
            }
        }
        splits
    }

    fn execute_precision_vector_erase(
        &mut self,
        center: [f32; 2],
        radius: f32,
        out: EraserOutputBuffers,
    ) -> InkFfiStatus {
        let splits = self.collect_precision_splits(center, radius);
        self.apply_splits(splits, out)
    }

    fn reserve_splits(
        &mut self,
        splits: &[SplitStrokeResult],
        out: EraserOutputBuffers,
    ) -> Result<(Vec<u64>, Vec<u64>), InkFfiStatus> {
        let (mut affected, mut rep_uuids, mut internal_ids, mut split_descs, mut pts) =
            (0usize, 0usize, 0usize, 0usize, 0usize);
        for split in splits {
            if !self.stored_strokes.contains_key(&split.removed_stroke_id) {
                continue;
            }
            affected = affected.saturating_add(1);
            if split.whole_removed
                || (split.replacement_strokes.is_empty() && split.remaining_polygons.is_empty())
            {
                split_descs = split_descs.saturating_add(1);
            } else if !split.replacement_strokes.is_empty() {
                let count = split.replacement_strokes.len();
                rep_uuids = rep_uuids.saturating_add(count);
                internal_ids = internal_ids.saturating_add(count);
                split_descs = split_descs.saturating_add(count);
                for piece in &split.replacement_strokes {
                    pts = pts.saturating_add(piece.points.len());
                }
            } else {
                internal_ids = internal_ids.saturating_add(1);
            }
        }
        if affected > out.cap {
            // SAFETY: Caller verified `out.written` is non-null, aligned, and writable.
            unsafe {
                write_scalar_uninit(out.written, affected);
            }
            return Err(InkFfiStatus::BufferTooSmall);
        }
        let ids_ok = u64::try_from(rep_uuids)
            .ok()
            .and_then(|n| self.next_replacement_lo.checked_add(n))
            .is_some()
            && u64::try_from(internal_ids)
                .ok()
                .and_then(|n| self.next_internal_id.checked_add(n))
                .is_some()
            && self
                .pending_eraser_points
                .len()
                .checked_add(pts)
                .and_then(|n| u32::try_from(n).ok())
                .is_some();
        let (mut lo_out, mut hi_out) = (Vec::new(), Vec::new());
        if !ids_ok
            || lo_out.try_reserve_exact(affected).is_err()
            || hi_out.try_reserve_exact(affected).is_err()
            || self.pending_eraser_splits.try_reserve(split_descs).is_err()
            || self.pending_eraser_points.try_reserve(pts).is_err()
        {
            return Err(InkFfiStatus::OutOfMemory);
        }
        Ok((lo_out, hi_out))
    }

    fn apply_splits(
        &mut self,
        splits: Vec<SplitStrokeResult>,
        out: EraserOutputBuffers,
    ) -> InkFfiStatus {
        let (mut lo_out, mut hi_out) = match self.reserve_splits(&splits, out) {
            Ok(vecs) => vecs,
            Err(status) => return status,
        };

        for split in splits {
            let Some(orig) = self.remove_page_stroke_by_internal_id(split.removed_stroke_id) else {
                continue;
            };
            lo_out.push(orig.id_lo);
            hi_out.push(orig.id_hi);

            if split.whole_removed
                || (split.replacement_strokes.is_empty() && split.remaining_polygons.is_empty())
            {
                self.pending_eraser_splits.push(EraserSplitDescriptorC {
                    removed_id_lo: orig.id_lo,
                    removed_id_hi: orig.id_hi,
                    replacement_id_lo: 0,
                    replacement_id_hi: 0,
                    first_point_offset: 0,
                    point_count: 0,
                    flags: ERASER_FLAG_WHOLE_REMOVED,
                    reserved: 0,
                });
            } else if !split.replacement_strokes.is_empty() {
                for piece in split.replacement_strokes {
                    let Some((rep_lo, rep_hi)) = self.alloc_replacement_uuid() else {
                        return InkFfiStatus::OutOfMemory;
                    };
                    let status = self.upsert_page_stroke_internal(
                        rep_lo,
                        rep_hi,
                        orig.layer_id,
                        orig.brush,
                        &piece.points,
                    );
                    if status != InkFfiStatus::Ok {
                        return status;
                    }
                    let first_point_offset =
                        u32::try_from(self.pending_eraser_points.len()).unwrap_or(u32::MAX);
                    let point_count = u32::try_from(piece.points.len()).unwrap_or(u32::MAX);
                    self.pending_eraser_points.extend_from_slice(&piece.points);
                    self.pending_eraser_splits.push(EraserSplitDescriptorC {
                        removed_id_lo: orig.id_lo,
                        removed_id_hi: orig.id_hi,
                        replacement_id_lo: rep_lo,
                        replacement_id_hi: rep_hi,
                        first_point_offset,
                        point_count,
                        flags: ERASER_FLAG_SPLIT_REPLACEMENT,
                        reserved: 0,
                    });
                }
            } else {
                let _ = self.upsert_page_stroke_internal(
                    orig.id_lo,
                    orig.id_hi,
                    orig.layer_id,
                    orig.brush,
                    &orig.points,
                );
            }
        }

        // SAFETY: Caller verified non-null, aligned, non-overlapping buffers cover `lo_out.len()`.
        unsafe {
            let w_lo = write_slice_uninit(out.ids_lo, &lo_out);
            let _ = write_slice_uninit(out.ids_hi, &hi_out);
            write_scalar_uninit(out.written, w_lo);
        }
        InkFfiStatus::Ok
    }

    fn execute_eraser_move_slice(
        &mut self,
        center: [f32; 2],
        radius: f32,
        mode: u8,
        out: EraserOutputBuffers,
    ) -> InkFfiStatus {
        match mode {
            ERASER_MODE_WHOLE_STROKE => {
                self.execute_whole_or_highlighter_erase(center, radius, false, out)
            }
            ERASER_MODE_HIGHLIGHTER_ONLY => {
                self.execute_whole_or_highlighter_erase(center, radius, true, out)
            }
            ERASER_MODE_PRECISION_VECTOR_SLICE => {
                self.execute_precision_vector_erase(center, radius, out)
            }
            _ => InkFfiStatus::InvalidArgument,
        }
    }
}

/// Returns the compiled C-ABI version so `Swift` / `Kotlin` can assert header/library parity.
#[no_mangle]
pub extern "C" fn ink_core_abi_version() -> u32 {
    catch_unwind(|| ABI_VERSION).unwrap_or(0)
}

/// Allocates a new opaque [`InkEngine`] with pre-reserved hot-path capacities.
///
/// Returns null if `max_vertex_capacity` / `max_stamp_capacity` exceed ABI representable limits
/// or if fallible pre-allocation of any hot-path buffer or the engine object itself fails.
#[no_mangle]
pub extern "C" fn ink_engine_create(
    max_vertex_capacity: usize,
    max_stamp_capacity: usize,
) -> *mut InkEngine {
    catch_unwind(|| {
        let Some(engine) = InkEngine::try_new(max_vertex_capacity, max_stamp_capacity) else {
            return core::ptr::null_mut();
        };
        let layout = Layout::new::<InkEngine>();
        // SAFETY: `size_of::<InkEngine>() > 0` is verified at compile time; `alloc` returns a
        // pointer aligned to `layout.align() == align_of::<InkEngine>()`.
        #[allow(clippy::cast_ptr_alignment)]
        let raw = unsafe { alloc(layout) }.cast::<InkEngine>();
        if raw.is_null() {
            return core::ptr::null_mut();
        }
        // SAFETY: `raw` is non-null, properly aligned for `InkEngine`, and valid for writes.
        unsafe {
            raw.write(engine);
        }
        raw
    })
    .unwrap_or(core::ptr::null_mut())
}

/// Destroys an [`InkEngine`] allocated by [`ink_engine_create`]. Null pointers are safely ignored.
///
/// # Safety
/// `eng` must either be null or a valid pointer previously returned by [`ink_engine_create`]
/// that has not already been destroyed. Callers must enforce unique ownership (destroy at most
/// once and never dereference after destroy).
#[no_mangle]
pub unsafe extern "C" fn ink_engine_destroy(eng: *mut InkEngine) {
    if validate_handle_ptr(eng).is_err() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees `eng` came from `ink_engine_create` (allocated via global
        // `alloc(Layout::new::<InkEngine>())`) and is destroyed at most once.
        unsafe {
            core::ptr::drop_in_place(eng);
            dealloc(eng.cast::<u8>(), Layout::new::<InkEngine>());
        }
    }));
}

/// Returns the last hot-path status recorded on `eng` without mutating it.
///
/// # Safety
/// `eng` must be null or a valid live pointer from [`ink_engine_create`].
#[no_mangle]
pub unsafe extern "C" fn ink_get_last_error(eng: *const InkEngine) -> InkFfiStatus {
    if let Err(status) = validate_handle_ptr(eng) {
        return status;
    }
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees `eng` is a live, aligned, serialized engine pointer.
        let engine = unsafe { &*eng };
        engine.last_error.get()
    }))
    .unwrap_or(InkFfiStatus::InternalPanic)
}

/// Starts a new active stroke. The previously committed stroke remains exportable via
/// [`ink_stroke_export_points`] until the new stroke is committed by [`ink_stroke_end`].
///
/// Returns [`InkFfiStatus::InvalidArgument`] if a stroke is already active or `brush` contains
/// invalid/non-finite fields.
///
/// # Safety
/// `eng` must be a valid exclusively-owned pointer from [`ink_engine_create`]; `brush` must
/// point to a valid aligned [`BrushConfigC`].
#[no_mangle]
pub unsafe extern "C" fn ink_stroke_begin(
    eng: *mut InkEngine,
    stroke_id_lo: u64,
    stroke_id_hi: u64,
    layer_id: u32,
    brush: *const BrushConfigC,
) -> InkFfiStatus {
    let op = |engine: &mut InkEngine| {
        if let Err(status) = validate_input_ptr(brush) {
            return status;
        }
        // SAFETY: `brush` is non-null, aligned, and valid for reads per caller contract.
        let brush_cfg = unsafe { *brush };
        if !is_valid_brush_config(&brush_cfg) {
            return InkFfiStatus::InvalidArgument;
        }
        if engine.active_stroke.is_some() || !engine.pending.is_empty() {
            return InkFfiStatus::InvalidArgument;
        }
        if engine
            .pipeline
            .begin_stroke(stroke_id_lo, stroke_id_hi, brush_cfg)
            .is_err()
        {
            return InkFfiStatus::InvalidArgument;
        }

        engine.pending.clear();
        engine.predicted_samples.clear();
        engine.predicted_points.clear();
        engine.committed_rdp_points.clear();
        engine.live_raw_points.clear();
        engine.scratch_live_points.clear();
        engine.last_sample_timestamp = None;
        engine.pending_end = None;
        engine.active_stroke = Some(StrokeRenderState::new(
            stroke_id_lo,
            stroke_id_hi,
            layer_id,
            brush_cfg,
        ));
        InkFfiStatus::Ok
    };
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe { with_engine_status(eng, op) }
}

/// Pushes a 240 Hz `coalescedTouches` batch into the pre-allocated fixed-capacity pipeline and
/// scratch buffers without heap growth.
///
/// Requires an active stroke started with [`ink_stroke_begin`]; otherwise returns
/// [`InkFfiStatus::StrokeNotActive`]. Atomically validates finiteness of all float fields,
/// `zoom_scale > 0.0`, and monotonic bounded timestamp deltas before pushing ANY sample.
///
/// # Safety
/// `eng` must be a valid live pointer; when `sample_count > 0`, `samples` must be non-null,
/// aligned for [`RawTouchSample`], non-overlapping with engine buffers, and valid for reads of
/// `sample_count` items (`sample_count * size_of::<RawTouchSample>() <= isize::MAX`).
#[no_mangle]
pub unsafe extern "C" fn ink_push_samples(
    eng: *mut InkEngine,
    samples: *const RawTouchSample,
    sample_count: usize,
) -> InkFfiStatus {
    let op =
        |engine: &mut InkEngine| {
            if let Err(status) = validate_slice_input(samples, sample_count) {
                return status;
            }
            let Some(active_brush) = engine.active_stroke.as_ref().map(|a| a.brush) else {
                return InkFfiStatus::StrokeNotActive;
            };
            if engine.pending_end.is_some() {
                return InkFfiStatus::InvalidArgument;
            }
            if engine.pending.len().saturating_add(sample_count) > engine.max_pending_capacity {
                return InkFfiStatus::BufferTooSmall;
            }
            if sample_count == 0 {
                return InkFfiStatus::Ok;
            }

            // SAFETY: `samples` is non-null, aligned, within `isize::MAX` bytes, and valid for reads.
            let batch = unsafe { slice::from_raw_parts(samples, sample_count) };
            let mut prev = engine.last_sample_timestamp;
            for sample in batch {
                if !is_valid_touch_sample(sample) {
                    return InkFfiStatus::InvalidArgument;
                }
                if transient(sample) {
                    continue;
                }
                let timestamp = sample.timestamp_sec;
                let invalid_delta = prev.is_some_and(|last| {
                    let dt_us = (timestamp - last) * 1_000_000.0;
                    timestamp < last || !dt_us.is_finite() || dt_us.round() > f64::from(u32::MAX)
                });
                if invalid_delta {
                    return InkFfiStatus::InvalidArgument;
                }
                prev = Some(timestamp);
            }

            let fallback_w = effective_stroke_width(&active_brush);
            for sample in batch {
                if transient(sample) {
                    continue;
                }
                let dt_us = engine.last_sample_timestamp.map_or(0.0, |last| {
                    ((sample.timestamp_sec - last) * 1_000_000.0).max(0.0)
                });
                let dt_micros = dt_us.round() as u32;
                engine.last_sample_timestamp = Some(sample.timestamp_sec);
                engine.pending.push(*sample);

                let _ = engine.pipeline.push_sample(*sample);
                engine.drain_rdp_window();

                if engine.live_raw_points.len() < engine.live_raw_points.capacity() {
                    let width = engine.pipeline.width_stage().stroke_points().last().map_or(
                        fallback_w,
                        |pt| {
                            if pt.width.is_finite() && pt.width > 0.0 {
                                pt.width
                            } else {
                                fallback_w
                            }
                        },
                    );
                    engine.live_raw_points.push(StrokePoint {
                        x: sample.x,
                        y: sample.y,
                        width,
                        force: sample.force.clamp(0.0, 1.0),
                        tilt_packed: pack_tilt(sample.altitude, sample.azimuth, sample.roll_angle),
                        dt_micros,
                    });
                }
            }
            InkFfiStatus::Ok
        };
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe { with_engine_status(eng, op) }
}

/// Reconciles a delayed Apple Pencil `estimationUpdateIndex` force/tilt update into the live
/// `ink-math` stroke pipeline without heap allocation.
///
/// # Safety
/// `eng` must be a valid exclusively-owned pointer from [`ink_engine_create`].
#[no_mangle]
pub unsafe extern "C" fn ink_update_force(
    eng: *mut InkEngine,
    estimation_update_index: u64,
    real_force: f32,
    real_altitude: f32,
    real_azimuth: f32,
) -> InkFfiStatus {
    let op = |engine: &mut InkEngine| {
        if !real_force.is_finite() || !real_altitude.is_finite() || !real_azimuth.is_finite() {
            return InkFfiStatus::InvalidArgument;
        }
        if engine.active_stroke.is_none() {
            return InkFfiStatus::StrokeNotActive;
        }
        let update = ForceUpdate {
            estimation_update_index,
            real_force,
            real_altitude,
            real_azimuth,
            update_flags: force_update_flags::FORCE_FINAL
                | force_update_flags::ALTITUDE_FINAL
                | force_update_flags::AZIMUTH_FINAL,
        };
        match engine.pipeline.apply_force_update(update) {
            Ok(updated) => {
                if updated {
                    // Keep a held freehand stroke's replay in sync with late Pencil estimates.
                    if let Some(raw) = engine
                        .pending
                        .iter_mut()
                        .rev()
                        .find(|raw| raw.estimation_update_index == estimation_update_index)
                    {
                        raw.force = real_force;
                        raw.altitude = real_altitude;
                        raw.azimuth = real_azimuth;
                        raw.flags &=
                            !(touch_flags::ESTIMATED_FORCE | touch_flags::ESTIMATED_ALTITUDE);
                    }
                }
                engine.drain_rdp_window();
                InkFfiStatus::Ok
            }
            Err(InkError::StrokeNotActive) => InkFfiStatus::StrokeNotActive,
            Err(_) => InkFfiStatus::InvalidArgument,
        }
    };
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe { with_engine_status(eng, op) }
}

/// Replaces the transient `predictedTouches` continuation buffer for the active stroke.
///
/// Predicted samples are stored exclusively in pre-allocated transient scratch storage and are
/// NEVER merged into the committed `ink-math` pipeline, exported points, or page spatial index.
///
/// # Safety
/// `eng` must be a valid live pointer; when `count > 0`, `predicted` must be non-null, aligned
/// for [`RawTouchSample`], non-overlapping with engine buffers, and valid for reads of `count`
/// items (`count * size_of::<RawTouchSample>() <= isize::MAX`).
#[no_mangle]
pub unsafe extern "C" fn ink_set_predicted_samples(
    eng: *mut InkEngine,
    predicted: *const RawTouchSample,
    count: usize,
) -> InkFfiStatus {
    let op = |engine: &mut InkEngine| {
        if let Err(status) = validate_slice_input(predicted, count) {
            return status;
        }
        let Some(active_brush) = engine.active_stroke.as_ref().map(|a| a.brush) else {
            return InkFfiStatus::StrokeNotActive;
        };
        if count > engine.predicted_samples.capacity() {
            return InkFfiStatus::BufferTooSmall;
        }
        if count == 0 {
            engine.predicted_samples.clear();
            engine.predicted_points.clear();
            return InkFfiStatus::Ok;
        }

        // SAFETY: `predicted` is non-null, aligned, within `isize::MAX` bytes, and valid for reads.
        let batch = unsafe { slice::from_raw_parts(predicted, count) };
        for sample in batch {
            if !is_valid_touch_sample(sample) {
                return InkFfiStatus::InvalidArgument;
            }
        }

        engine.predicted_samples.clear();
        engine.predicted_samples.extend_from_slice(batch);
        engine.predicted_points.clear();

        let width = engine.pipeline.width_stage().stroke_points().last().map_or(
            effective_stroke_width(&active_brush),
            |pt| {
                if pt.width.is_finite() && pt.width > 0.0 {
                    pt.width
                } else {
                    effective_stroke_width(&active_brush)
                }
            },
        );
        let mut prev_ts = engine.last_sample_timestamp;
        for sample in batch {
            let dt_us = prev_ts.map_or(0.0, |last| {
                ((sample.timestamp_sec - last) * 1_000_000.0).max(0.0)
            });
            prev_ts = Some(sample.timestamp_sec);
            engine.predicted_points.push(StrokePoint {
                x: sample.x,
                y: sample.y,
                width,
                force: sample.force.clamp(0.0, 1.0),
                tilt_packed: pack_tilt(sample.altitude, sample.azimuth, sample.roll_angle),
                dt_micros: dt_us.round() as u32,
            });
        }
        InkFfiStatus::Ok
    };
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe { with_engine_status(eng, op) }
}

/// Clears transient predicted samples cleanly without affecting the committed active stroke.
///
/// # Safety
/// `eng` must be a valid exclusively-owned pointer from [`ink_engine_create`].
#[no_mangle]
pub unsafe extern "C" fn ink_clear_predicted(eng: *mut InkEngine) -> InkFfiStatus {
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe {
        with_engine_status(eng, |engine| {
            engine.predicted_samples.clear();
            engine.predicted_points.clear();
            InkFfiStatus::Ok
        })
    }
}

/// Turns scribble-to-erase on (`1`, the default) or off (`0`) from the next stroke end on.
///
/// # Safety
/// `eng` must be a valid non-null pointer from [`ink_engine_create`].
#[no_mangle]
pub unsafe extern "C" fn ink_engine_set_scribble_to_erase(
    eng: *mut InkEngine,
    enabled: u8,
) -> InkFfiStatus {
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe {
        with_engine_status(eng, |engine| {
            if enabled > 1 {
                return InkFfiStatus::InvalidArgument;
            }
            engine.scribble_to_erase = enabled == 1;
            InkFfiStatus::Ok
        })
    }
}

/// Cancels any active stroke, clearing pending, predicted, and live hot-path buffers and timestamp
/// state while preserving the previously committed stroke in [`ink_stroke_export_points`].
///
/// # Safety
/// `eng` must be a valid non-null pointer from [`ink_engine_create`].
#[no_mangle]
pub unsafe extern "C" fn ink_stroke_cancel(eng: *mut InkEngine) -> InkFfiStatus {
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe {
        with_engine_status(eng, |engine| {
            engine.clear_active_stroke_state();
            InkFfiStatus::Ok
        })
    }
}

/// Writes the same mesh as [`ink_tessellate_ribbon_into`] as full 56-byte [`InkVertex`] geometry
/// directly into a `Swift` `.storageModeShared`
/// `MTLBuffer`. Returns bit-packed `(first_offset << 32) | written_count`, or `u64::MAX` on error.
///
/// Requires an active stroke started with [`ink_stroke_begin`]; otherwise records
/// [`InkFfiStatus::StrokeNotActive`] and returns `u64::MAX`. On [`InkFfiStatus::BufferTooSmall`],
/// active stroke state is preserved so the caller can grow the output buffer and retry cleanly.
///
/// # Safety
/// `eng` must be a valid live handle; `out_verts` must be non-null, aligned for [`InkVertex`],
/// non-overlapping with engine buffers, and valid for `out_cap` element writes
/// (`out_cap * size_of::<InkVertex>() <= isize::MAX`); `out_patch` may be null or aligned/writable.
#[no_mangle]
pub unsafe extern "C" fn ink_tessellate_into(
    eng: *mut InkEngine,
    out_verts: *mut InkVertex,
    out_cap: usize,
    out_patch: *mut StrokePatchHeader,
) -> u64 {
    let op = |engine: &mut InkEngine| {
        validate_slice_output(out_verts, out_cap)?;
        validate_optional_output_ptr(out_patch)?;
        // SAFETY: Pointers validated above; caller guarantees buffer lifetimes & non-aliasing.
        unsafe { engine.tessellate_active_full(out_verts, out_cap, out_patch) }
    };
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe { with_engine_packed(eng, op) }
}

/// Writes lightweight 24-byte [`InkRibbonVertex`] triangle geometry directly into a shared
/// `MTLBuffer`. Returns bit-packed `(first_offset << 32) | written_count`, or `u64::MAX` on error.
///
/// [`InkFfiStatus::OutOfMemory`] means the stroke is too large for the engine; a larger buffer
/// does not help.
///
/// Stamp brushes have no triangles: the call succeeds with zero vertices. Draw them with
/// [`ink_tessellate_stamps_into`].
///
/// # Safety
/// `eng` must be a valid live handle; `out_verts` must be non-null, aligned for
/// [`InkRibbonVertex`], non-overlapping with engine buffers, and valid for `out_cap` element
/// writes (`out_cap * size_of::<InkRibbonVertex>() <= isize::MAX`); `out_patch` may be null or
/// aligned/writable.
#[no_mangle]
pub unsafe extern "C" fn ink_tessellate_ribbon_into(
    eng: *mut InkEngine,
    out_verts: *mut InkRibbonVertex,
    out_cap: usize,
    out_patch: *mut StrokePatchHeader,
) -> u64 {
    let op = |engine: &mut InkEngine| {
        validate_slice_output(out_verts, out_cap)?;
        validate_optional_output_ptr(out_patch)?;
        // SAFETY: Pointers validated above; caller guarantees buffer lifetimes & non-aliasing.
        unsafe { engine.tessellate_active_ribbon(out_verts, out_cap, out_patch) }
    };
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe { with_engine_packed(eng, op) }
}

/// Writes hardware-instanced 32-byte [`StampInstance`] descriptors for stamp-family brushes
/// (`GraphitePencil`, `Watercolor`, `SoftBrush`) directly into a shared `MTLBuffer`.
/// Returns bit-packed `(first_offset << 32) | written_count`, or `u64::MAX` on error.
///
/// # Safety
/// `eng` must be a valid live handle; `out_stamps` must be non-null, aligned for
/// [`StampInstance`], non-overlapping with engine buffers, and valid for `out_cap` element
/// writes (`out_cap * size_of::<StampInstance>() <= isize::MAX`); `out_patch` may be null or
/// aligned/writable.
#[no_mangle]
pub unsafe extern "C" fn ink_tessellate_stamps_into(
    eng: *mut InkEngine,
    out_stamps: *mut StampInstance,
    out_cap: usize,
    out_patch: *mut StrokePatchHeader,
) -> u64 {
    let op = |engine: &mut InkEngine| {
        validate_slice_output(out_stamps, out_cap)?;
        validate_optional_output_ptr(out_patch)?;
        // SAFETY: Pointers validated above; caller guarantees buffer lifetimes & non-aliasing.
        unsafe { engine.tessellate_active_stamps(out_stamps, out_cap, out_patch) }
    };
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe { with_engine_packed(eng, op) }
}

/// Finalizes the active stroke, runs 3D RDP simplification + 0-ms geometric
/// `ScribbleToErase`/`DrawnShape` detection, writes final `InkVertex` geometry, upserts normal or
/// snapped strokes into the page R*-Tree, and commits export points for [`ink_stroke_export_points`].
///
/// `out_gesture_kind`: `0 = NormalStroke`, `1 = AutoShapeSnapped`, `2 = ScribbleErased`.
///
/// The geometry is exactly what `BrushEngine::render_persisted_stroke` draws from the exported
/// points. Stamp brushes get zero vertices; draw them as stamps from the exported points inside
/// the patch's dirty rectangle.
///
/// [`InkFfiStatus::OutOfMemory`] means the picture does not fit the engine's fixed buffers. The
/// stroke is finished nevertheless: it is on the page, its points can be exported, `out_patch`
/// and `out_gesture_kind` are written, and calling again returns `StrokeNotActive`.
///
/// On [`InkFfiStatus::BufferTooSmall`], the active stroke and prepared finalization state are
/// preserved untouched so the caller can grow `out_verts` and retry cleanly.
///
/// # Safety
/// `eng` must be a valid live handle; `out_verts` must be non-null, aligned for [`InkVertex`],
/// non-overlapping with engine buffers, and valid for `out_cap` element writes
/// (`out_cap * size_of::<InkVertex>() <= isize::MAX`); `out_patch` and `out_gesture_kind` may be
/// null or aligned/writable.
#[no_mangle]
pub unsafe extern "C" fn ink_stroke_end(
    eng: *mut InkEngine,
    out_verts: *mut InkVertex,
    out_cap: usize,
    out_patch: *mut StrokePatchHeader,
    out_gesture_kind: *mut u8,
) -> InkFfiStatus {
    let op = |engine: &mut InkEngine| {
        if let Err(status) = validate_slice_output(out_verts, out_cap) {
            return status;
        }
        if let Err(status) = validate_optional_output_ptr(out_patch) {
            return status;
        }
        if let Err(status) = validate_optional_output_ptr(out_gesture_kind) {
            return status;
        }
        let Some(active) = engine.active_stroke.clone() else {
            return InkFfiStatus::StrokeNotActive;
        };

        if let Err(status) = engine.prepare_stroke_end(&active) {
            return status;
        }

        let Some(mut prepared) = engine.pending_end.take() else {
            return InkFfiStatus::InternalPanic;
        };
        let mut drawn = ([0.0; 2], [0.0; 2], InkFfiStatus::Ok);
        if prepared.vertex_count <= out_cap {
            drawn = engine.draw_finished_stroke(&active, &prepared.final_points);
            prepared.vertex_count = engine.scratch_out_ribbon.len();
        }
        if prepared.vertex_count > out_cap {
            engine.pending_end = Some(prepared);
            return InkFfiStatus::BufferTooSmall;
        }
        let (dirty_min, dirty_max, status) = drawn;
        let Ok(written_u32) = u32::try_from(prepared.vertex_count) else {
            return InkFfiStatus::InvalidArgument;
        };

        let mesh = FullMesh {
            vertices: &mut engine.scratch_out_ribbon,
            frames: &mut engine.scratch_out_frames,
        };
        // SAFETY: Output pointers validated above and `out_cap >= vertex_count`.
        unsafe {
            mesh.write_to(out_verts);
            write_optional_uninit(
                out_patch,
                StrokePatchHeader {
                    stroke_id_lo: active.id_lo,
                    stroke_id_hi: active.id_hi,
                    first_vertex_offset: 0,
                    vertex_count: written_u32,
                    frozen_vertex_count: written_u32,
                    stamp_count: 0,
                    dirty_min,
                    dirty_max,
                },
            );
        }

        if prepared.gesture_kind == GESTURE_SCRIBBLE_ERASED {
            for target_internal_id in prepared.scribble_targets {
                if let Some(removed) = engine.remove_page_stroke_by_internal_id(target_internal_id)
                {
                    engine.pending_eraser_splits.push(EraserSplitDescriptorC {
                        removed_id_lo: removed.id_lo,
                        removed_id_hi: removed.id_hi,
                        replacement_id_lo: 0,
                        replacement_id_hi: 0,
                        first_point_offset: 0,
                        point_count: 0,
                        flags: ERASER_FLAG_WHOLE_REMOVED,
                        reserved: 0,
                    });
                }
            }
            engine.last_finished_points.clear();
        } else {
            engine.last_finished_points.clear();
            engine
                .last_finished_points
                .extend_from_slice(&prepared.final_points);
            if active.desc.is_persistent() && !prepared.final_points.is_empty() {
                let _ = engine.upsert_page_stroke_internal(
                    active.id_lo,
                    active.id_hi,
                    active.layer_id,
                    active.brush,
                    &prepared.final_points,
                );
            }
        }

        engine.clear_active_stroke_state();
        // SAFETY: Caller guarantees `out_gesture_kind` is null or aligned and writable.
        unsafe {
            write_optional_uninit(out_gesture_kind, prepared.gesture_kind);
        }
        status
    };
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe { with_engine_status(eng, op) }
}

/// Runs R*-Tree accelerated vector erasing (`WholeStroke`, `PrecisionVectorSlice`, or
/// `HighlighterOnly`) at `(x, y)` with `radius`, updates the page spatial index and stored strokes,
/// queues split/removal descriptors for [`ink_eraser_drain_splits`], and writes affected 128-bit
/// stroke IDs via `MaybeUninit`.
///
/// `mode`: `0 = WholeStroke`, `1 = PrecisionVectorSlice`, `2 = HighlighterOnly`.
///
/// # Safety
/// `eng` must be a valid live handle; `out_written`, `out_affected_ids_lo`, and
/// `out_affected_ids_hi` must be non-null, aligned, non-overlapping, and valid for `out_cap`
/// writes (`out_cap * size_of::<u64>() <= isize::MAX`).
#[no_mangle]
pub unsafe extern "C" fn ink_eraser_move_slice(
    eng: *mut InkEngine,
    x: f32,
    y: f32,
    radius: f32,
    mode: u8,
    out_affected_ids_lo: *mut u64,
    out_affected_ids_hi: *mut u64,
    out_cap: usize,
    out_written: *mut usize,
) -> InkFfiStatus {
    let op = |engine: &mut InkEngine| {
        if !x.is_finite() || !y.is_finite() || !radius.is_finite() || radius <= 0.0 || mode > 2 {
            return InkFfiStatus::InvalidArgument;
        }
        if let Err(status) = validate_output_ptr(out_written) {
            return status;
        }
        if let Err(status) = validate_slice_output(out_affected_ids_lo, out_cap) {
            return status;
        }
        if let Err(status) = validate_slice_output(out_affected_ids_hi, out_cap) {
            return status;
        }
        engine.execute_eraser_move_slice(
            [x, y],
            radius,
            mode,
            EraserOutputBuffers {
                ids_lo: out_affected_ids_lo,
                ids_hi: out_affected_ids_hi,
                cap: out_cap,
                written: out_written,
            },
        )
    };
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe { with_engine_status(eng, op) }
}

/// Cuts a closed, implicitly joined lasso on lift. Like precision erase, this stages all
/// replacements before making any change, so a short output buffer can be retried.
///
/// # Safety
/// The engine must be exclusively held. All buffers must be aligned and disjoint.
/// Provide two readable floats per point, two writable ID arrays of length
/// `out_cap` and a writable `out_written` count.
#[no_mangle]
pub unsafe extern "C" fn ink_eraser_lasso_slice(
    eng: *mut InkEngine,
    points_xy: *const f32,
    point_count: usize,
    highlighter_only: u8,
    out_affected_ids_lo: *mut u64,
    out_affected_ids_hi: *mut u64,
    out_cap: usize,
    out_written: *mut usize,
) -> InkFfiStatus {
    let op = |engine: &mut InkEngine| {
        if !(3..=4096).contains(&point_count)
            || highlighter_only > 1
            || engine.active_stroke.is_some()
        {
            return InkFfiStatus::InvalidArgument;
        }
        if let Err(status) = validate_slice_input(points_xy, point_count * 2)
            .and_then(|()| validate_output_ptr(out_written))
            .and_then(|()| validate_slice_output(out_affected_ids_lo, out_cap))
            .and_then(|()| validate_slice_output(out_affected_ids_hi, out_cap))
        {
            return status;
        }
        // SAFETY: The count is bounded, and pairs have the same alignment as f32.
        let path = unsafe { slice::from_raw_parts(points_xy.cast::<[f32; 2]>(), point_count) };
        let mut min = [f32::INFINITY; 2];
        let mut max = [f32::NEG_INFINITY; 2];
        for &[x, y] in path {
            if !x.is_finite() || !y.is_finite() {
                return InkFfiStatus::InvalidArgument;
            }
            min = [min[0].min(x), min[1].min(y)];
            max = [max[0].max(x), max[1].max(y)];
        }
        let Some(lasso) = LassoIndex::new(path, min, max) else {
            // SAFETY: `out_written` validated non-null, aligned, and writable.
            unsafe {
                write_scalar_uninit(out_written, 0);
            }
            return InkFfiStatus::Ok;
        };
        let filter = EraserContentFilter {
            erase_highlighter_only: highlighter_only != 0,
            erase_masking_tapes: false,
        };
        let mut ids: Vec<_> = engine
            .spatial_index
            .query_aabb(min, max)
            .into_iter()
            .filter(|entity| filter.allows(entity.kind))
            .map(|entity| entity.id)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        let mut scratch = LassoScratch::new(lasso.edges.len());
        let splits = ids
            .into_iter()
            .filter_map(|id| {
                let stroke = engine.stored_strokes.get(&id)?;
                lasso_split(&lasso, &mut scratch, id, stroke)
            })
            .collect();
        engine.apply_splits(
            splits,
            EraserOutputBuffers {
                ids_lo: out_affected_ids_lo,
                ids_hi: out_affected_ids_hi,
                cap: out_cap,
                written: out_written,
            },
        )
    };
    // SAFETY: Caller owns the handle for this call.
    unsafe { with_engine_status(eng, op) }
}

const LASSO_Y_BINS: usize = 128;
const LASSO_CUT_EPS: f64 = 1e-9;

#[derive(Copy, Clone)]
struct LassoEdge {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
}

struct LassoIndex {
    edges: Vec<LassoEdge>,
    bins: Vec<Vec<u16>>,
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
    inv_bin_h: f64,
}

struct LassoScratch {
    cuts: Vec<f64>,
    visited: Vec<u32>,
    stamp: u32,
}

impl LassoScratch {
    fn new(edge_count: usize) -> Self {
        Self {
            cuts: Vec::with_capacity(16),
            visited: vec![0; edge_count],
            stamp: 0,
        }
    }

    fn next_stamp(&mut self) -> u32 {
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 {
            self.visited.fill(0);
            self.stamp = 1;
        }
        self.stamp
    }
}

fn lasso_is_collinear(path: &[[f32; 2]]) -> bool {
    let Some(&[x0, y0]) = path.first() else {
        return true;
    };
    let (ax, ay) = (f64::from(x0), f64::from(y0));
    let (mut ux, mut uy, mut best_len_sq) = (0.0_f64, 0.0_f64, 0.0_f64);
    for &[x, y] in path {
        let (dx, dy) = (f64::from(x) - ax, f64::from(y) - ay);
        let len_sq = dx * dx + dy * dy;
        if len_sq > best_len_sq {
            best_len_sq = len_sq;
            ux = dx;
            uy = dy;
        }
    }
    if best_len_sq == 0.0 {
        return true;
    }
    let tol = 1e-12 * best_len_sq;
    path.iter().all(|&[x, y]| {
        let cross = ux * (f64::from(y) - ay) - uy * (f64::from(x) - ax);
        cross.abs() <= tol
    })
}

impl LassoIndex {
    fn new(path: &[[f32; 2]], min: [f32; 2], max: [f32; 2]) -> Option<Self> {
        if lasso_is_collinear(path) {
            return None;
        }
        let (min_x, max_x) = (f64::from(min[0]), f64::from(max[0]));
        let (min_y, max_y) = (f64::from(min[1]), f64::from(max[1]));
        let height = max_y - min_y;
        if height <= 0.0 || max_x <= min_x {
            return None;
        }
        let mut index = Self {
            edges: Vec::with_capacity(path.len()),
            bins: vec![Vec::new(); LASSO_Y_BINS],
            min_x,
            max_x,
            min_y,
            max_y,
            inv_bin_h: (LASSO_Y_BINS as f64) / height,
        };
        let mut prev = *path.last()?;
        for &next in path {
            let (x0, y0) = (f64::from(prev[0]), f64::from(prev[1]));
            let (x1, y1) = (f64::from(next[0]), f64::from(next[1]));
            prev = next;
            if (x1 - x0) == 0.0 && (y1 - y0) == 0.0 {
                continue;
            }
            let Ok(edge_idx) = u16::try_from(index.edges.len()) else {
                break;
            };
            let edge = LassoEdge {
                x0,
                y0,
                x1,
                y1,
                min_x: x0.min(x1),
                max_x: x0.max(x1),
                min_y: y0.min(y1),
                max_y: y0.max(y1),
            };
            index.edges.push(edge);
            let b0 = index.bin_of(edge.min_y);
            let b1 = index.bin_of(edge.max_y);
            for b in b0..=b1 {
                if let Some(bin) = index.bins.get_mut(b) {
                    bin.push(edge_idx);
                }
            }
        }
        (!index.edges.is_empty()).then_some(index)
    }

    #[inline]
    fn bin_of(&self, y: f64) -> usize {
        let raw = ((y - self.min_y) * self.inv_bin_h).floor();
        if raw <= 0.0 {
            0
        } else {
            (raw as usize).min(LASSO_Y_BINS - 1)
        }
    }

    #[inline]
    fn overlaps_aabb(&self, smin_x: f64, smax_x: f64, smin_y: f64, smax_y: f64) -> bool {
        !(smax_x < self.min_x || smin_x > self.max_x || smax_y < self.min_y || smin_y > self.max_y)
    }

    fn winding_at(&self, px: f64, py: f64) -> i32 {
        if !self.overlaps_aabb(px, px, py, py) {
            return 0;
        }
        let Some(bin) = self.bins.get(self.bin_of(py)) else {
            return 0;
        };
        let mut winding = 0i32;
        for &idx in bin {
            let Some(e) = self.edges.get(usize::from(idx)) else {
                continue;
            };
            if e.max_x <= px {
                continue;
            }
            if e.y0 <= py {
                if e.y1 > py && (e.x1 - e.x0) * (py - e.y0) - (e.y1 - e.y0) * (px - e.x0) > 0.0 {
                    winding += 1;
                }
            } else if e.y1 <= py && (e.x1 - e.x0) * (py - e.y0) - (e.y1 - e.y0) * (px - e.x0) < 0.0
            {
                winding -= 1;
            }
        }
        winding
    }

    fn collect_cuts(&self, ax: f64, ay: f64, bx: f64, by: f64, scratch: &mut LassoScratch) {
        scratch.cuts.clear();
        scratch.cuts.push(0.0);
        scratch.cuts.push(1.0);
        let (smin_x, smax_x) = (ax.min(bx), ax.max(bx));
        let (smin_y, smax_y) = (ay.min(by), ay.max(by));
        let b0 = self.bin_of(smin_y.max(self.min_y));
        let b1 = self.bin_of(smax_y.min(self.max_y));
        let stamp = if b0 == b1 { 0 } else { scratch.next_stamp() };
        let (dx, dy) = (bx - ax, by - ay);
        let d_len_sq = dx * dx + dy * dy;
        let col_tol = LASSO_CUT_EPS * d_len_sq.sqrt();
        for b in b0..=b1 {
            let Some(bin) = self.bins.get(b) else {
                continue;
            };
            for &edge_idx in bin {
                let ei = usize::from(edge_idx);
                if b0 != b1 {
                    let Some(slot) = scratch.visited.get_mut(ei) else {
                        continue;
                    };
                    if *slot == stamp {
                        continue;
                    }
                    *slot = stamp;
                }
                let Some(e) = self.edges.get(ei) else {
                    continue;
                };
                if e.max_x < smin_x || e.min_x > smax_x || e.max_y < smin_y || e.min_y > smax_y {
                    continue;
                }
                let (ex, ey) = (e.x1 - e.x0, e.y1 - e.y0);
                let (rx, ry) = (e.x0 - ax, e.y0 - ay);
                let denom = dx * ey - dy * ex;
                if denom != 0.0 {
                    let t = (rx * ey - ry * ex) / denom;
                    let u = (rx * dy - ry * dx) / denom;
                    if (-LASSO_CUT_EPS..=1.0 + LASSO_CUT_EPS).contains(&t)
                        && (-LASSO_CUT_EPS..=1.0 + LASSO_CUT_EPS).contains(&u)
                    {
                        scratch.cuts.push(t.clamp(0.0, 1.0));
                    }
                } else if d_len_sq > 0.0 && (rx * dy - ry * dx).abs() <= col_tol {
                    let t0 = (rx * dx + ry * dy) / d_len_sq;
                    let t1 = ((e.x1 - ax) * dx + (e.y1 - ay) * dy) / d_len_sq;
                    if t0.max(t1) >= 0.0 && t0.min(t1) <= 1.0 {
                        scratch.cuts.push(t0.clamp(0.0, 1.0));
                        scratch.cuts.push(t1.clamp(0.0, 1.0));
                    }
                }
            }
        }
        scratch.cuts.sort_unstable_by(f64::total_cmp);
    }
}

fn push_outside_segment(
    current: &mut Vec<StrokePoint>,
    a: StrokePoint,
    b: StrokePoint,
    start: f64,
    end: f64,
    dot: bool,
) {
    if current.is_empty() {
        current.push(lasso_point(a, b, start, 0.));
    }
    if !dot {
        current.push(lasso_point(a, b, end, start));
    }
}

fn join_closed_seam(pieces: &mut Vec<Vec<StrokePoint>>) {
    if pieces.len() < 2 {
        return;
    }
    if let Some(mut tail) = pieces.pop() {
        if let Some(head) = pieces.first_mut() {
            if let Some(rest) = head.get(1..) {
                tail.extend_from_slice(rest);
            }
            *head = tail;
        }
    }
}

// Split stroke segments at lasso edge crossings and test each sub-interval midpoint with
// nonzero winding so grazing vertices, retraced loops, and both lobes of a bowtie behave cleanly.
fn lasso_split(
    lasso: &LassoIndex,
    scratch: &mut LassoScratch,
    id: u64,
    stroke: &StoredPageStroke,
) -> Option<SplitStrokeResult> {
    let first_pt = *stroke.points.first()?;
    let last_pt = *stroke.points.last()?;
    let is_closed = stroke.points.len() >= 3
        && (first_pt.x - last_pt.x) == 0.0
        && (first_pt.y - last_pt.y) == 0.0;
    let seg_count = stroke.points.len().saturating_sub(1).max(1);
    let mut pieces = Vec::new();
    let mut current = Vec::new();
    let (mut hit, mut kept_start, mut kept_end) = (false, false, false);
    let mut a = first_pt;
    for (seg_idx, &b) in stroke
        .points
        .iter()
        .skip(usize::from(stroke.points.len() > 1))
        .enumerate()
    {
        let (ax, ay) = (f64::from(a.x), f64::from(a.y));
        let (bx, by) = (f64::from(b.x), f64::from(b.y));
        let dot = (bx - ax) == 0.0 && (by - ay) == 0.0;
        let is_first = seg_idx == 0;
        let is_last = seg_idx + 1 == seg_count;
        if !lasso.overlaps_aabb(ax.min(bx), ax.max(bx), ay.min(by), ay.max(by)) {
            kept_start |= is_first;
            kept_end |= is_last;
            push_outside_segment(&mut current, a, b, 0.0, 1.0, dot);
            a = b;
            continue;
        }
        if dot {
            if lasso.winding_at(ax, ay) == 0 {
                kept_start |= is_first;
                kept_end |= is_last;
                push_outside_segment(&mut current, a, b, 0.0, 1.0, true);
            } else {
                hit = true;
                if !current.is_empty() {
                    pieces.push(std::mem::take(&mut current));
                }
            }
            a = b;
            continue;
        }
        lasso.collect_cuts(ax, ay, bx, by, scratch);
        let mut start = 0.0_f64;
        for &raw_end in &scratch.cuts {
            if raw_end - start <= LASSO_CUT_EPS {
                continue;
            }
            let mid = f64::midpoint(start, raw_end);
            let (mx, my) = (ax + (bx - ax) * mid, ay + (by - ay) * mid);
            if lasso.winding_at(mx, my) == 0 {
                kept_start |= is_first && start <= LASSO_CUT_EPS;
                kept_end |= is_last && raw_end >= 1.0 - LASSO_CUT_EPS;
                push_outside_segment(&mut current, a, b, start, raw_end, false);
            } else {
                hit = true;
                if !current.is_empty() {
                    pieces.push(std::mem::take(&mut current));
                }
            }
            start = raw_end;
        }
        a = b;
    }
    if !hit {
        return None;
    }
    if !current.is_empty() {
        pieces.push(current);
    }
    if is_closed && kept_start && kept_end {
        join_closed_seam(&mut pieces);
    }
    Some(SplitStrokeResult {
        removed_stroke_id: id,
        layer_id: stroke.layer_id,
        whole_removed: pieces.is_empty(),
        remaining_polygons: Vec::new(),
        replacement_strokes: pieces
            .into_iter()
            .map(|points| SplitStrokePiece {
                stroke_id: 0,
                points,
                polygon: None,
            })
            .collect(),
    })
}

fn lasso_point(a: StrokePoint, b: StrokePoint, t: f64, start: f64) -> StrokePoint {
    let mix = |x: f32, y: f32| (f64::from(x) * (1. - t) + f64::from(y) * t) as f32;
    StrokePoint {
        x: mix(a.x, b.x),
        y: mix(a.y, b.y),
        width: mix(a.width, b.width),
        force: mix(a.force, b.force),
        tilt_packed: if t < 0.5 {
            a.tilt_packed
        } else {
            b.tilt_packed
        },
        dt_micros: (f64::from(b.dt_micros) * (t - start)).round() as u32,
    }
}

/// Queries the page R*-Tree spatial index for all strokes whose bounding box intersects the
/// rectangle `[min_x, min_y]..[max_x, max_y]`.
///
/// When both `out_ids_lo` and `out_ids_hi` are null with `out_cap == 0`, writes the required hit
/// count into `*out_written` and returns [`InkFfiStatus::Ok`].
///
/// # Safety
/// `eng` must be a valid serialized handle; `out_written` must be non-null and aligned; when
/// non-null, `out_ids_lo` and `out_ids_hi` must be aligned, non-overlapping, and valid for writes
/// of `out_cap` `u64` elements (`out_cap * size_of::<u64>() <= isize::MAX`).
#[no_mangle]
pub unsafe extern "C" fn ink_hit_test_rect(
    eng: *const InkEngine,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    out_ids_lo: *mut u64,
    out_ids_hi: *mut u64,
    out_cap: usize,
    out_written: *mut usize,
) -> InkFfiStatus {
    let op = |engine: &InkEngine| {
        if !min_x.is_finite() || !min_y.is_finite() || !max_x.is_finite() || !max_y.is_finite() {
            return InkFfiStatus::InvalidArgument;
        }
        if let Err(status) = validate_output_ptr(out_written) {
            return status;
        }

        let query_mode = out_ids_lo.is_null() && out_ids_hi.is_null() && out_cap == 0;
        if !query_mode {
            if let Err(status) = validate_slice_output(out_ids_lo, out_cap) {
                return status;
            }
            if let Err(status) = validate_slice_output(out_ids_hi, out_cap) {
                return status;
            }
        }

        let hits = engine
            .spatial_index
            .query_aabb([min_x, min_y], [max_x, max_y]);
        let mut pairs: Vec<(u64, u64)> = Vec::new();
        for entity in hits {
            if let Some(stroke) = engine.stored_strokes.get(&entity.id) {
                pairs.push((stroke.id_lo, stroke.id_hi));
            }
        }
        pairs.sort_unstable_by_key(|&(lo, hi)| (hi, lo));
        pairs.dedup();

        if query_mode {
            // SAFETY: `out_written` validated non-null, aligned, and writable.
            unsafe {
                write_scalar_uninit(out_written, pairs.len());
            }
            return InkFfiStatus::Ok;
        }

        if pairs.len() > out_cap {
            // SAFETY: `out_written` validated non-null, aligned, and writable.
            unsafe {
                write_scalar_uninit(out_written, pairs.len());
            }
            return InkFfiStatus::BufferTooSmall;
        }

        let mut lo_out = Vec::with_capacity(pairs.len());
        let mut hi_out = Vec::with_capacity(pairs.len());
        for (lo, hi) in pairs {
            lo_out.push(lo);
            hi_out.push(hi);
        }

        // SAFETY: Output slices validated non-null, aligned, non-overlapping, and cover `lo_out.len()`.
        unsafe {
            let written = write_slice_uninit(out_ids_lo, &lo_out);
            let _ = write_slice_uninit(out_ids_hi, &hi_out);
            write_scalar_uninit(out_written, written);
        }
        InkFfiStatus::Ok
    };
    // SAFETY: Caller guarantees `eng` is valid and serialized for this call.
    unsafe { with_engine_const_status(eng, op) }
}

/// Copies the latest finalized post-3D-RDP [`StrokePoint`] array into a caller-owned buffer
/// for `.lnote` persistence (`T-025`) and CRDT `StrokeOpKind::Add`.
///
/// When `out_points` is null, writes the required element count into `*out_written` and returns
/// [`InkFfiStatus::Ok`] without copying. Output buffers may be uninitialized writable memory;
/// only `0..written` elements are written.
///
/// # Safety
/// `eng` must be a valid serialized handle; `out_written` must be non-null and aligned for
/// `usize`; if `out_points` is non-null it must be aligned for [`StrokePoint`], non-overlapping
/// with engine buffers, and valid for writes of `out_cap` elements
/// (`out_cap * size_of::<StrokePoint>() <= isize::MAX`).
#[no_mangle]
pub unsafe extern "C" fn ink_stroke_export_points(
    eng: *const InkEngine,
    out_points: *mut StrokePoint,
    out_cap: usize,
    out_written: *mut usize,
) -> InkFfiStatus {
    let op = |engine: &InkEngine| {
        if let Err(status) = validate_output_ptr(out_written) {
            return status;
        }
        let required = engine.last_finished_points.len();
        if out_points.is_null() {
            // SAFETY: `out_written` is non-null, aligned, and writable per caller contract.
            unsafe {
                write_scalar_uninit(out_written, required);
            }
            return InkFfiStatus::Ok;
        }
        if (out_points as usize) == usize::MAX
            || !out_points.is_aligned()
            || !valid_buffer_len::<StrokePoint>(out_cap)
        {
            return InkFfiStatus::InvalidArgument;
        }
        if out_cap < required {
            // SAFETY: `out_written` is non-null, aligned, and writable per caller contract.
            unsafe {
                write_scalar_uninit(out_written, required);
            }
            return InkFfiStatus::BufferTooSmall;
        }
        // SAFETY: `out_points` is non-null, aligned, non-overlapping, and valid for `out_cap >= required`.
        let written = unsafe { write_slice_uninit(out_points, &engine.last_finished_points) };
        // SAFETY: `out_written` is non-null, aligned, and writable per caller contract.
        unsafe {
            write_scalar_uninit(out_written, written);
        }
        InkFfiStatus::Ok
    };
    // SAFETY: Caller guarantees `eng` is valid and serialized for this call.
    unsafe { with_engine_const_status(eng, op) }
}

/// Clears all active page strokes, R*-Tree spatial index entries, active stroke state, and queued
/// eraser splits.
///
/// # Safety
/// `eng` must be a valid non-null pointer from [`ink_engine_create`].
#[no_mangle]
pub unsafe extern "C" fn ink_page_clear(eng: *mut InkEngine) -> InkFfiStatus {
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe {
        with_engine_status(eng, |engine| {
            engine.clear_active_stroke_state();
            engine.brush_engine.reset();
            engine.last_finished_points.clear();
            engine.pending_eraser_splits.clear();
            engine.pending_eraser_points.clear();
            engine.spatial_index.clear();
            engine.stored_strokes.clear();
            engine.id_to_internal.clear();
            InkFfiStatus::Ok
        })
    }
}

/// Hydrates or updates a persisted stroke in the engine's active page R*-Tree spatial index
/// (used on page open, Undo/Redo, and CRDT `Add`/`Transform` application).
///
/// # Safety
/// `eng` and `brush` must be valid aligned non-null pointers; when `point_count > 0`, `points`
/// must be non-null, aligned for [`StrokePoint`], and valid for reads of `point_count` items
/// (`point_count * size_of::<StrokePoint>() <= isize::MAX`).
#[no_mangle]
pub unsafe extern "C" fn ink_page_upsert_stroke(
    eng: *mut InkEngine,
    stroke_id_lo: u64,
    stroke_id_hi: u64,
    layer_id: u32,
    brush: *const BrushConfigC,
    points: *const StrokePoint,
    point_count: usize,
) -> InkFfiStatus {
    let op = |engine: &mut InkEngine| {
        if let Err(status) = validate_input_ptr(brush) {
            return status;
        }
        if let Err(status) = validate_slice_input(points, point_count) {
            return status;
        }
        // SAFETY: `brush` is non-null, aligned, and valid for reads per caller contract.
        let brush_cfg = unsafe { *brush };
        if !is_valid_brush_config(&brush_cfg) {
            return InkFfiStatus::InvalidArgument;
        }
        let pts = if point_count > 0 {
            // SAFETY: `points` is non-null, aligned, within `isize::MAX` bytes, and valid for reads.
            let slice = unsafe { slice::from_raw_parts(points, point_count) };
            for point in slice {
                if !is_valid_stroke_point(point) {
                    return InkFfiStatus::InvalidArgument;
                }
            }
            slice
        } else {
            &[]
        };

        engine.upsert_page_stroke_internal(stroke_id_lo, stroke_id_hi, layer_id, brush_cfg, pts)
    };
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe { with_engine_status(eng, op) }
}

/// Draws the stored ribbon as a triangle list. Returns a packed count or
/// `u64::MAX` on failure. Only `BufferTooSmall` permits retry with a larger output.
///
/// # Safety
/// The caller must serialize access to a live engine. The non-null output must hold
/// `out_cap` aligned, writable vertices. A non-null patch must be aligned and writable.
/// Both outputs must be disjoint from each other and the engine.
#[no_mangle]
pub unsafe extern "C" fn ink_page_render_ribbon_into(
    eng: *mut InkEngine,
    stroke_id_lo: u64,
    stroke_id_hi: u64,
    out_verts: *mut InkRibbonVertex,
    out_cap: usize,
    out_patch: *mut StrokePatchHeader,
) -> u64 {
    let op = |engine: &mut InkEngine| {
        validate_slice_output(out_verts, out_cap)?;
        validate_optional_output_ptr(out_patch)?;
        let (state, points) = stored_render_inputs(
            &engine.id_to_internal,
            &engine.stored_strokes,
            (stroke_id_lo, stroke_id_hi),
        )?;
        if is_stamp_brush(state.desc.kind) {
            return Err(InkFfiStatus::InvalidArgument);
        }
        let verts = &mut engine.scratch_out_ribbon;
        verts.clear();
        append_baked_stroke(&mut engine.brush_engine, &state, points, verts)?;
        // SAFETY: Output pointers validated above. The caller guarantees lifetime and exclusivity.
        unsafe { write_mesh(&state, verts, verts.len(), out_verts, out_cap, out_patch) }
    };
    // SAFETY: The caller serializes access to the live handle.
    unsafe { with_engine_packed(eng, op) }
}

/// Draws stored stamps using the original stroke seed. Returns a packed count or
/// `u64::MAX` on failure. Only `BufferTooSmall` permits retry with a larger output.
///
/// # Safety
/// The caller must serialize access to a live engine. The non-null output must hold
/// `out_cap` aligned, writable instances. A non-null patch must be aligned and writable.
/// Both outputs must be disjoint from each other and the engine.
#[no_mangle]
pub unsafe extern "C" fn ink_page_render_stamps_into(
    eng: *mut InkEngine,
    stroke_id_lo: u64,
    stroke_id_hi: u64,
    out_stamps: *mut StampInstance,
    out_cap: usize,
    out_patch: *mut StrokePatchHeader,
) -> u64 {
    let op = |engine: &mut InkEngine| {
        validate_slice_output(out_stamps, out_cap)?;
        validate_optional_output_ptr(out_patch)?;
        let (state, points) = stored_render_inputs(
            &engine.id_to_internal,
            &engine.stored_strokes,
            (stroke_id_lo, stroke_id_hi),
        )?;
        if !is_stamp_brush(state.desc.kind) {
            return Err(InkFfiStatus::InvalidArgument);
        }
        let BrushRenderOutput::Stamps { instances, .. } = engine
            .brush_engine
            .render_persisted_stroke(&state.desc, points, state.stroke_seed)
            .map_err(status_from_render_error)?
        else {
            return Err(InkFfiStatus::InvalidArgument);
        };
        // SAFETY: Output pointers validated above. The caller guarantees lifetime and exclusivity.
        unsafe { write_stamps(&state, instances, out_stamps, out_cap, out_patch) }
    };
    // SAFETY: The caller serializes access to the live handle.
    unsafe { with_engine_packed(eng, op) }
}

/// Removes a stroke from the active page R*-Tree spatial index (Undo/Redo and CRDT `Tombstone`).
///
/// # Safety
/// `eng` must be a valid non-null pointer from [`ink_engine_create`].
#[no_mangle]
pub unsafe extern "C" fn ink_page_remove_stroke(
    eng: *mut InkEngine,
    stroke_id_lo: u64,
    stroke_id_hi: u64,
) -> InkFfiStatus {
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe {
        with_engine_status(eng, |engine| {
            let key = (stroke_id_lo, stroke_id_hi);
            if let Some(internal_id) = engine.id_to_internal.remove(&key) {
                let _ = engine.spatial_index.remove_by_id(internal_id);
                let _ = engine.stored_strokes.remove(&internal_id);
            }
            InkFfiStatus::Ok
        })
    }
}

/// Drains queued precision-eraser sub-stroke split descriptors and flat [`StrokePoint`] arrays
/// for CRDT `StrokeOpKind::SplitByEraser` and `UndoCommand::SplitStrokeByEraser`.
///
/// When `out_splits` or `out_points` is null, writes the required element counts into
/// `*out_splits_written` and `*out_points_written` and returns [`InkFfiStatus::Ok`] without
/// draining. On [`InkFfiStatus::BufferTooSmall`], required counts are written and queued splits
/// remain intact for grow-and-retry. Output buffers may be uninitialized writable memory; only
/// `0..written` elements are written.
///
/// # Safety
/// `eng` must be a valid live handle; `out_splits_written` and `out_points_written` must be
/// non-null and aligned for `usize`; output buffers must be aligned, non-overlapping with engine
/// buffers, and valid for writes of `out_split_cap` / `out_point_cap` elements (with byte sizes
/// `<= isize::MAX`) when non-null.
#[no_mangle]
pub unsafe extern "C" fn ink_eraser_drain_splits(
    eng: *mut InkEngine,
    out_splits: *mut EraserSplitDescriptorC,
    out_split_cap: usize,
    out_splits_written: *mut usize,
    out_points: *mut StrokePoint,
    out_point_cap: usize,
    out_points_written: *mut usize,
) -> InkFfiStatus {
    let op = |engine: &mut InkEngine| {
        if let Err(status) = validate_output_ptr(out_splits_written) {
            return status;
        }
        if let Err(status) = validate_output_ptr(out_points_written) {
            return status;
        }

        let req_splits = engine.pending_eraser_splits.len();
        let req_points = engine.pending_eraser_points.len();

        if out_splits.is_null() || out_points.is_null() {
            // SAFETY: Output count pointers are non-null, aligned, and writable.
            unsafe {
                write_scalar_uninit(out_splits_written, req_splits);
                write_scalar_uninit(out_points_written, req_points);
            }
            return InkFfiStatus::Ok;
        }

        if (out_splits as usize) == usize::MAX
            || !out_splits.is_aligned()
            || !valid_buffer_len::<EraserSplitDescriptorC>(out_split_cap)
            || (out_points as usize) == usize::MAX
            || !out_points.is_aligned()
            || !valid_buffer_len::<StrokePoint>(out_point_cap)
        {
            return InkFfiStatus::InvalidArgument;
        }

        if out_split_cap < req_splits || out_point_cap < req_points {
            // SAFETY: Output count pointers are non-null, aligned, and writable.
            unsafe {
                write_scalar_uninit(out_splits_written, req_splits);
                write_scalar_uninit(out_points_written, req_points);
            }
            return InkFfiStatus::BufferTooSmall;
        }

        // SAFETY: Non-null, aligned, non-overlapping buffers cover `req_splits` and `req_points`.
        let splits_written =
            unsafe { write_slice_uninit(out_splits, &engine.pending_eraser_splits) };
        let points_written =
            unsafe { write_slice_uninit(out_points, &engine.pending_eraser_points) };

        engine.pending_eraser_splits.clear();
        engine.pending_eraser_points.clear();

        // SAFETY: Output count pointers are non-null, aligned, and writable.
        unsafe {
            write_scalar_uninit(out_splits_written, splits_written);
            write_scalar_uninit(out_points_written, points_written);
        }
        InkFfiStatus::Ok
    };
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe { with_engine_status(eng, op) }
}

#[cfg(test)]
mod tests {
    use core::mem::MaybeUninit;
    use core::ptr;

    use ink_brushes::{BrushDescriptor, BrushKind};
    use ink_contracts::{
        pack_premul_rgba8, ERASER_FLAG_SPLIT_REPLACEMENT, ERASER_FLAG_WHOLE_REMOVED,
    };

    use super::*;
    use crate::hot_path::packing::{unpack_delta, PACKED_ERROR_SENTINEL};

    fn sample(x: f32, y: f32, timestamp_sec: f64) -> RawTouchSample {
        RawTouchSample {
            x,
            y,
            force: 0.5,
            altitude: 1.2,
            azimuth: 0.3,
            roll_angle: 0.0,
            timestamp_sec,
            estimation_update_index: 0,
            phase: TouchPhase::Moved as u8,
            input_kind: 0,
            flags: 0,
            zoom_scale: 1.0,
        }
    }

    fn fountain_brush() -> BrushConfigC {
        BrushDescriptor::preset(BrushKind::Fountain).to_brush_config_c()
    }

    fn pencil_brush() -> BrushConfigC {
        BrushDescriptor::preset(BrushKind::GraphitePencil).to_brush_config_c()
    }

    fn highlighter_brush() -> BrushConfigC {
        BrushDescriptor::preset(BrushKind::Highlighter).to_brush_config_c()
    }

    #[test]
    fn abi_roundtrip_writes_real_ribbon_vertices_without_copy() {
        assert_eq!(ink_core_abi_version(), ABI_VERSION);
        let engine = ink_engine_create(4096, 1024);
        assert!(!engine.is_null());

        let brush = fountain_brush();
        let samples = [sample(12.5, 34.5, 0.004), sample(32.5, 34.5, 0.008)];
        let mut verts = vec![InkVertex::default(); 512];
        let mut patch = StrokePatchHeader::default();

        // SAFETY: Valid engine pointer and heap buffers.
        unsafe {
            assert_eq!(
                ink_stroke_begin(engine, 10, 20, 0, &raw const brush),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_push_samples(engine, samples.as_ptr(), samples.len()),
                InkFfiStatus::Ok
            );

            let packed =
                ink_tessellate_into(engine, verts.as_mut_ptr(), verts.len(), &raw mut patch);
            let (offset, count) = unpack_delta(packed).expect("valid packed delta");
            assert_eq!(offset, 0);
            assert!(count >= 3 && count % 3 == 0);
            assert_eq!(patch.stroke_id_lo, 10);
            assert_eq!(patch.stroke_id_hi, 20);
            assert_eq!(patch.vertex_count, count);
            assert!(patch.dirty_min[0] <= 12.5 && patch.dirty_max[0] >= 32.5);

            ink_engine_destroy(engine);
        }
    }

    #[test]
    fn push_samples_rejects_overflow_without_realloc() {
        let engine = ink_engine_create(128, 64);
        assert!(!engine.is_null());
        let brush = BrushConfigC::default();

        // SAFETY: Engine is valid for inspection in this unit test.
        let initial_cap = unsafe { (*engine).pending.capacity() };
        assert_eq!(initial_cap, MIN_PENDING_CAPACITY);

        // SAFETY: Valid engine and brush pointer.
        unsafe {
            assert_eq!(
                ink_stroke_begin(engine, 1, 2, 0, &raw const brush),
                InkFfiStatus::Ok
            );

            let oversized = vec![sample(1.0, 1.0, 0.004); initial_cap + 1];
            let status = ink_push_samples(engine, oversized.as_ptr(), oversized.len());
            assert_eq!(status, InkFfiStatus::BufferTooSmall);

            let after_cap = (*engine).pending.capacity();
            assert_eq!(after_cap, initial_cap);
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::BufferTooSmall);

            ink_engine_destroy(engine);
        }
    }

    #[test]
    fn buffer_too_small_recovers_on_larger_retry() {
        let engine = ink_engine_create(512, 128);
        let brush = fountain_brush();
        let samples = [
            sample(1.0, 2.0, 0.004),
            sample(13.0, 14.0, 0.008),
            sample(25.0, 26.0, 0.012),
        ];

        // SAFETY: Valid pointers.
        unsafe {
            assert_eq!(
                ink_stroke_begin(engine, 7, 8, 0, &raw const brush),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_push_samples(engine, samples.as_ptr(), samples.len()),
                InkFfiStatus::Ok
            );

            let mut tiny = [InkVertex::default(); 2];
            let first = ink_tessellate_into(engine, tiny.as_mut_ptr(), 2, ptr::null_mut());
            assert_eq!(first, PACKED_ERROR_SENTINEL);
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::BufferTooSmall);

            let mut roomy = vec![InkVertex::default(); 512];
            let retry =
                ink_tessellate_into(engine, roomy.as_mut_ptr(), roomy.len(), ptr::null_mut());
            let (offset, count) = unpack_delta(retry).expect("retry should succeed");
            assert_eq!(offset, 0);
            assert!(count >= 3 && count % 3 == 0);
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::Ok);

            ink_engine_destroy(engine);
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn force_update_and_transient_predicted_samples_never_persist() {
        let engine = ink_engine_create(512, 128);
        let brush = fountain_brush();
        let samples = [
            RawTouchSample {
                estimation_update_index: 42,
                flags: touch_flags::ESTIMATED_FORCE,
                force: 0.2,
                ..sample(10.0, 20.0, 0.004)
            },
            sample(30.0, 28.0, 0.008),
            sample(55.0, 18.0, 0.012),
        ];
        let predicted = [
            RawTouchSample {
                phase: TouchPhase::Predicted as u8,
                ..sample(75.0, 22.0, 0.016)
            },
            RawTouchSample {
                phase: TouchPhase::Predicted as u8,
                ..sample(95.0, 26.0, 0.020)
            },
        ];
        let mut verts = vec![InkVertex::default(); 1024];
        let mut ribbon = vec![InkRibbonVertex::default(); 1024];
        let mut patch = StrokePatchHeader::default();
        let mut gesture = 99u8;

        // SAFETY: Valid handles and buffers.
        unsafe {
            assert_eq!(
                ink_update_force(engine, 42, 0.85, 1.1, 0.4),
                InkFfiStatus::StrokeNotActive
            );
            assert_eq!(
                ink_set_predicted_samples(engine, predicted.as_ptr(), predicted.len()),
                InkFfiStatus::StrokeNotActive
            );

            assert_eq!(
                ink_stroke_begin(engine, 100, 200, 0, &raw const brush),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_push_samples(engine, samples.as_ptr(), samples.len()),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_update_force(engine, 42, f32::NAN, 1.1, 0.4),
                InkFfiStatus::InvalidArgument
            );
            assert_eq!(
                ink_update_force(engine, 42, 0.85, 1.1, 0.4),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_set_predicted_samples(engine, predicted.as_ptr(), predicted.len()),
                InkFfiStatus::Ok
            );

            let full_packed =
                ink_tessellate_into(engine, verts.as_mut_ptr(), verts.len(), &raw mut patch);
            let (_, full_count) = unpack_delta(full_packed).expect("full with predicted");
            assert!(full_count as usize > patch.frozen_vertex_count as usize);
            assert!(
                verts[patch.frozen_vertex_count as usize..full_count as usize]
                    .iter()
                    .all(|v| (v.brush_flags & VERTEX_FLAG_PREDICTED) != 0)
            );

            let ribbon_packed = ink_tessellate_ribbon_into(
                engine,
                ribbon.as_mut_ptr(),
                ribbon.len(),
                &raw mut patch,
            );
            let (_, ribbon_count) = unpack_delta(ribbon_packed).expect("ribbon with predicted");
            assert!(ribbon_count as usize > patch.frozen_vertex_count as usize);

            assert_eq!(ink_clear_predicted(engine), InkFfiStatus::Ok);
            let after_clear =
                ink_tessellate_into(engine, verts.as_mut_ptr(), verts.len(), &raw mut patch);
            let (_, clear_count) = unpack_delta(after_clear).expect("after clear predicted");
            assert_eq!(clear_count, patch.frozen_vertex_count);

            assert_eq!(
                ink_stroke_end(
                    engine,
                    verts.as_mut_ptr(),
                    verts.len(),
                    &raw mut patch,
                    &raw mut gesture
                ),
                InkFfiStatus::Ok
            );

            let mut exported = [StrokePoint::default(); 32];
            let mut written = 0usize;
            assert_eq!(
                ink_stroke_export_points(
                    engine,
                    exported.as_mut_ptr(),
                    exported.len(),
                    &raw mut written
                ),
                InkFfiStatus::Ok
            );
            assert!(written >= 2);
            // Predicted samples at x=75..95 must NEVER appear in committed export.
            assert!(exported[..written].iter().all(|p| p.x < 65.0));

            ink_engine_destroy(engine);
        }
    }

    #[test]
    fn stamp_tessellation_emits_real_pencil_stamps() {
        let engine = ink_engine_create(512, 1024);
        let brush = pencil_brush();
        let samples = [
            sample(0.0, 0.0, 0.004),
            sample(25.0, 5.0, 0.008),
            sample(50.0, 10.0, 0.012),
        ];
        let mut stamps = vec![StampInstance::default(); 512];
        let mut patch = StrokePatchHeader::default();

        // SAFETY: Valid engine and buffers.
        unsafe {
            assert_eq!(
                ink_tessellate_stamps_into(
                    engine,
                    stamps.as_mut_ptr(),
                    stamps.len(),
                    &raw mut patch
                ),
                PACKED_ERROR_SENTINEL
            );
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::StrokeNotActive);

            assert_eq!(
                ink_stroke_begin(engine, 55, 66, 0, &raw const brush),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_push_samples(engine, samples.as_ptr(), samples.len()),
                InkFfiStatus::Ok
            );

            // BufferTooSmall check on stamps.
            let mut tiny = [StampInstance::default(); 1];
            assert_eq!(
                ink_tessellate_stamps_into(engine, tiny.as_mut_ptr(), tiny.len(), &raw mut patch),
                PACKED_ERROR_SENTINEL
            );
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::BufferTooSmall);

            let packed = ink_tessellate_stamps_into(
                engine,
                stamps.as_mut_ptr(),
                stamps.len(),
                &raw mut patch,
            );
            let (offset, count) = unpack_delta(packed).expect("valid stamp delta");
            assert_eq!(offset, 0);
            assert!(count > 10);
            assert_eq!(patch.stamp_count, count);
            assert_eq!(patch.stroke_id_lo, 55);
            assert_eq!(patch.stroke_id_hi, 66);

            ink_engine_destroy(engine);
        }
    }

    fn stroke_pt(x: f32, y: f32, width: f32, dt_micros: u32) -> StrokePoint {
        StrokePoint {
            x,
            y,
            width,
            force: 0.5,
            tilt_packed: 0,
            dt_micros,
        }
    }

    const BOX: [f32; 8] = [25., 0., 75., 0., 75., 100., 25., 100.];

    #[test]
    fn lasso_interpolates_surviving_width_and_force() {
        let engine = ink_engine_create(1024, 256);
        let mut pts = [stroke_pt(0., 50., 2., 0), stroke_pt(100., 50., 6., 4000)];
        pts[0].force = 0.;
        pts[1].force = 1.;
        let (mut lo, mut hi, mut written) = (0, 0, 0);
        // SAFETY: Live engine and disjoint buffers of the indicated sizes.
        unsafe {
            assert_eq!(
                ink_page_upsert_stroke(engine, 11, 22, 0, &fountain_brush(), pts.as_ptr(), 2),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_eraser_lasso_slice(
                    engine,
                    BOX.as_ptr(),
                    4,
                    0,
                    &raw mut lo,
                    &raw mut hi,
                    1,
                    &raw mut written
                ),
                InkFfiStatus::Ok
            );
            assert_eq!((lo, hi, written), (11, 22, 1));
            assert_eq!((*engine).pending_eraser_splits.len(), 2);
            let points = &(*engine).pending_eraser_points;
            assert_eq!(points.len(), 4);
            assert_eq!(
                (points[1].x, points[1].width, points[1].force),
                (25., 3., 0.25)
            );
            assert_eq!(
                (points[2].x, points[2].width, points[2].force),
                (75., 5., 0.75)
            );
            assert_eq!((points[0].x, points[3].x), (0., 100.));
            ink_engine_destroy(engine);
        }
    }

    #[test]
    fn lasso_both_loops_filter_and_atomic_retry() {
        let engine = ink_engine_create(1024, 256);
        let bow = [0., 0., 100., 100., 0., 100., 100., 0.];
        let (mut lo, mut hi, mut written) = ([0; 128], [0; 128], 0);
        let pen = fountain_brush();
        let marker = highlighter_brush();
        // SAFETY: Live engine and disjoint buffers of the indicated sizes.
        unsafe {
            for id in 1..=128 {
                let pt = stroke_pt(50., if id % 2 == 0 { 20. } else { 80. }, 3., 0);
                let brush = if id == 1 { &marker } else { &pen };
                assert_eq!(
                    ink_page_upsert_stroke(engine, id, 1, 0, brush, &raw const pt, 1),
                    InkFfiStatus::Ok
                );
            }
            let mut cut = |filter, cap, w: &mut usize| {
                ink_eraser_lasso_slice(
                    engine,
                    bow.as_ptr(),
                    4,
                    filter,
                    lo.as_mut_ptr(),
                    hi.as_mut_ptr(),
                    cap,
                    w,
                )
            };
            assert_eq!(cut(1, 1, &mut written), InkFfiStatus::Ok);
            assert_eq!(written, 1);
            assert_eq!(cut(0, 64, &mut written), InkFfiStatus::BufferTooSmall);
            assert_eq!(written, 127);
            assert_eq!((*engine).stored_strokes.len(), 127);
            assert_eq!((*engine).pending_eraser_splits.len(), 1);
            assert_eq!(
                (*engine)
                    .pending_eraser_splits
                    .first()
                    .unwrap()
                    .removed_id_lo,
                1
            );
            assert_eq!(cut(0, 127, &mut written), InkFfiStatus::Ok);
            assert_eq!(written, 127);
            assert!((*engine).stored_strokes.is_empty());
            assert_eq!((*engine).pending_eraser_splits.len(), 128);
            ink_engine_destroy(engine);
        }
    }

    #[test]
    fn lasso_rejects_invalid_input_and_ignores_zero_area() {
        let engine = ink_engine_create(1024, 256);
        let (mut lo, mut hi, mut written) = (0, 0, 99);
        let pen = fountain_brush();
        let pt = stroke_pt(50., 50., 3., 0);
        // SAFETY: Invalid counts are checked before dereferencing; all other buffers are valid.
        unsafe {
            assert_eq!(
                ink_page_upsert_stroke(engine, 1, 2, 0, &raw const pen, &raw const pt, 1),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_eraser_lasso_slice(
                    engine,
                    core::ptr::null(),
                    3,
                    0,
                    &raw mut lo,
                    &raw mut hi,
                    1,
                    &raw mut written
                ),
                InkFfiStatus::NullPointer
            );
            let mut cut = |xy: &[f32], count, filter, w: &mut usize| {
                ink_eraser_lasso_slice(
                    engine,
                    xy.as_ptr(),
                    count,
                    filter,
                    &raw mut lo,
                    &raw mut hi,
                    1,
                    w,
                )
            };
            for (xy, count, filter) in [
                (&BOX, 2, 0),
                (&BOX, 4097, 0),
                (&BOX, 4, 2),
                (&[f32::NAN; 8], 4, 0),
            ] {
                assert_eq!(
                    cut(xy, count, filter, &mut written),
                    InkFfiStatus::InvalidArgument
                );
            }
            assert_eq!(
                cut(&[0., 0., 50., 50., 100., 100.], 3, 0, &mut written),
                InkFfiStatus::Ok
            );
            assert_eq!(written, 0);
            assert_eq!(
                ink_stroke_begin(engine, 4, 5, 1, &raw const pen),
                InkFfiStatus::Ok
            );
            assert_eq!(cut(&BOX, 4, 0, &mut written), InkFfiStatus::InvalidArgument);
            assert_eq!((*engine).stored_strokes.len(), 1);
            assert_eq!((*engine).pending_eraser_splits.len(), 0);
            ink_engine_destroy(engine);
        }
    }

    #[test]
    fn lasso_ignores_tape_collinear_and_grazed_vertex() {
        let engine = ink_engine_create(1024, 256);
        let (mut lo, mut hi, mut written) = ([0; 4], [0; 4], 99);
        let pen = fountain_brush();
        let mut tape = fountain_brush();
        tape.brush_kind = 9;
        let crossed = [stroke_pt(0.3, 0.7, 3., 0), stroke_pt(10.3, 0.1, 3., 4000)];
        let grazed = [stroke_pt(-50., 50., 3., 0), stroke_pt(50., -50., 3., 4000)];
        let tape_pts = [stroke_pt(40., 40., 18., 0), stroke_pt(60., 60., 18., 4000)];
        let collinear = [0.0f32, 0.0, 3.0, 1.0, 9.0, 3.0];
        let retraced = [0.0f32, 0.0, 10.0, 0.0, 10.0, 10.0, 10.0, 0.0];
        let square = [0.0f32, 0.0, 100.0, 0.0, 100.0, 100.0, 0.0, 100.0];
        // SAFETY: Valid engine and stack buffers.
        unsafe {
            assert_eq!(
                ink_page_upsert_stroke(engine, 1, 1, 0, &raw const pen, crossed.as_ptr(), 2),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_page_upsert_stroke(engine, 2, 1, 0, &raw const pen, grazed.as_ptr(), 2),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_page_upsert_stroke(engine, 3, 1, 0, &raw const tape, tape_pts.as_ptr(), 2),
                InkFfiStatus::Ok
            );
            for (poly, count) in [(&collinear[..], 3), (&retraced[..], 4)] {
                assert_eq!(
                    ink_eraser_lasso_slice(
                        engine,
                        poly.as_ptr(),
                        count,
                        0,
                        lo.as_mut_ptr(),
                        hi.as_mut_ptr(),
                        4,
                        &raw mut written
                    ),
                    InkFfiStatus::Ok
                );
                assert_eq!(written, 0);
            }
            assert_eq!(
                ink_eraser_lasso_slice(
                    engine,
                    square.as_ptr(),
                    4,
                    0,
                    lo.as_mut_ptr(),
                    hi.as_mut_ptr(),
                    4,
                    &raw mut written
                ),
                InkFfiStatus::Ok
            );
            // Stroke 1 lies wholly inside `square` and is removed; grazed stroke 2 and tape 3 stay.
            assert_eq!(written, 1);
            assert_eq!(lo[0], 1);
            assert_eq!((*engine).stored_strokes.len(), 2);
            assert!((*engine).id_to_internal.contains_key(&(2, 1)));
            assert!((*engine).id_to_internal.contains_key(&(3, 1)));
            ink_engine_destroy(engine);
        }
    }

    #[test]
    fn lasso_joins_closed_stroke_seam() {
        let engine = ink_engine_create(1024, 256);
        let pen = fountain_brush();
        let closed = [
            stroke_pt(0., 50., 3., 0),
            stroke_pt(50., 100., 3., 1000),
            stroke_pt(100., 50., 3., 1000),
            stroke_pt(50., 0., 3., 1000),
            stroke_pt(0., 50., 3., 1000),
        ];
        let right_box = [75.0f32, 0.0, 125.0, 0.0, 125.0, 100.0, 75.0, 100.0];
        let (mut lo, mut hi, mut written) = (0, 0, 0);
        let (mut splits, mut pts) = (
            [EraserSplitDescriptorC::default(); 4],
            [StrokePoint::default(); 16],
        );
        let (mut sc, mut pc) = (0, 0);
        // SAFETY: Valid engine and stack buffers.
        unsafe {
            assert_eq!(
                ink_page_upsert_stroke(engine, 7, 1, 0, &raw const pen, closed.as_ptr(), 5),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_eraser_lasso_slice(
                    engine,
                    right_box.as_ptr(),
                    4,
                    0,
                    &raw mut lo,
                    &raw mut hi,
                    1,
                    &raw mut written
                ),
                InkFfiStatus::Ok
            );
            assert_eq!(written, 1);
            assert_eq!(
                ink_eraser_drain_splits(
                    engine,
                    splits.as_mut_ptr(),
                    4,
                    &raw mut sc,
                    pts.as_mut_ptr(),
                    16,
                    &raw mut pc
                ),
                InkFfiStatus::Ok
            );
            assert_eq!(sc, 1, "closed loop cut away from seam must stay one arc");
            assert_eq!(pc, 5);
            assert_eq!((pts[0].x, pts[0].y), (75., 25.));
            assert_eq!((pts[2].x, pts[2].y), (0., 50.));
            assert_eq!((pts[4].x, pts[4].y), (75., 75.));
            ink_engine_destroy(engine);
        }
    }

    #[test]
    fn apply_splits_oom_leaves_page_untouched() {
        let engine = ink_engine_create(1024, 256);
        let pen = fountain_brush();
        let line_a = [stroke_pt(0., 20., 3., 0), stroke_pt(100., 20., 3., 4000)];
        let line_b = [stroke_pt(0., 80., 3., 0), stroke_pt(100., 80., 3., 4000)];
        let (mut lo, mut hi, mut written) = ([0; 4], [0; 4], 99);
        // SAFETY: Valid engine and stack buffers.
        unsafe {
            assert_eq!(
                ink_page_upsert_stroke(engine, 1, 1, 0, &raw const pen, line_a.as_ptr(), 2),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_page_upsert_stroke(engine, 2, 1, 0, &raw const pen, line_b.as_ptr(), 2),
                InkFfiStatus::Ok
            );
            // Only 2 replacement UUIDs remain, while slicing both strokes needs 4.
            (*engine).next_replacement_lo = u64::MAX - 2;
            assert_eq!(
                ink_eraser_lasso_slice(
                    engine,
                    BOX.as_ptr(),
                    4,
                    0,
                    lo.as_mut_ptr(),
                    hi.as_mut_ptr(),
                    4,
                    &raw mut written
                ),
                InkFfiStatus::OutOfMemory
            );
            assert_eq!((*engine).stored_strokes.len(), 2);
            assert_eq!((*engine).spatial_index.len(), 2);
            assert_eq!((*engine).pending_eraser_splits.len(), 0);
            assert_eq!((*engine).pending_eraser_points.len(), 0);
            ink_engine_destroy(engine);
        }
    }

    #[test]
    #[ignore = "timing probe, run in release"]
    fn lasso_2000_strokes_4096_points_speed() {
        let engine = ink_engine_create(1024, 256);
        let pen = fountain_brush();
        let mut pts = Vec::with_capacity(100);
        // SAFETY: Valid engine and owned buffers.
        unsafe {
            for s in 0..2_000u64 {
                pts.clear();
                let y = (s as f32) * 0.5;
                for i in 0..100u32 {
                    pts.push(stroke_pt(
                        (i as f32) * 10.0,
                        y + ((i % 5) as f32) * 0.4,
                        2.5,
                        4000,
                    ));
                }
                assert_eq!(
                    ink_page_upsert_stroke(engine, s + 1, 1, 0, &raw const pen, pts.as_ptr(), 100),
                    InkFfiStatus::Ok
                );
            }
            let mut lasso = Vec::with_capacity(4096 * 2);
            for i in 0..4096u32 {
                let angle = core::f32::consts::TAU * (i as f32) / 4096.0;
                lasso.push(500.0 + 350.0 * angle.cos());
                lasso.push(500.0 + 350.0 * angle.sin());
            }
            let (mut lo, mut hi, mut written) = (vec![0u64; 2000], vec![0u64; 2000], 0usize);
            let start = std::time::Instant::now();
            assert_eq!(
                ink_eraser_lasso_slice(
                    engine,
                    lasso.as_ptr(),
                    4096,
                    0,
                    lo.as_mut_ptr(),
                    hi.as_mut_ptr(),
                    2000,
                    &raw mut written
                ),
                InkFfiStatus::Ok
            );
            let elapsed = start.elapsed();
            eprintln!(
                "lasso 2000x100x4096: {} strokes affected in {:.2} ms",
                written,
                elapsed.as_secs_f64() * 1000.0
            );
            assert!(written > 1000);
            assert!(elapsed < std::time::Duration::from_millis(150));
            ink_engine_destroy(engine);
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn eraser_modes_hit_test_and_drain_splits_work_end_to_end() {
        let engine = ink_engine_create(1024, 256);
        let pen = fountain_brush();
        let hl = highlighter_brush();
        let pen_pts = [
            stroke_pt(0.0, 50.0, 6.0, 0),
            stroke_pt(100.0, 50.0, 6.0, 4000),
        ];
        let hl_pts = [
            stroke_pt(0.0, 50.0, 14.0, 0),
            stroke_pt(100.0, 50.0, 14.0, 4000),
        ];
        let (mut hit_lo, mut hit_hi, mut written) = ([0u64; 8], [0u64; 8], 0usize);

        // SAFETY: Valid engine and stack buffers.
        unsafe {
            assert_eq!(
                ink_page_upsert_stroke(engine, 11, 22, 0, &raw const pen, pen_pts.as_ptr(), 2),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_page_upsert_stroke(engine, 33, 44, 0, &raw const hl, hl_pts.as_ptr(), 2),
                InkFfiStatus::Ok
            );

            assert_eq!(
                ink_hit_test_rect(
                    engine,
                    40.0,
                    40.0,
                    60.0,
                    60.0,
                    hit_lo.as_mut_ptr(),
                    hit_hi.as_mut_ptr(),
                    8,
                    &raw mut written
                ),
                InkFfiStatus::Ok
            );
            assert_eq!(written, 2);

            assert_eq!(
                ink_eraser_move_slice(
                    engine,
                    50.0,
                    50.0,
                    10.0,
                    ERASER_MODE_HIGHLIGHTER_ONLY,
                    hit_lo.as_mut_ptr(),
                    hit_hi.as_mut_ptr(),
                    8,
                    &raw mut written
                ),
                InkFfiStatus::Ok
            );
            assert_eq!((written, hit_lo[0], hit_hi[0]), (1, 33, 44));

            assert_eq!(
                ink_eraser_move_slice(
                    engine,
                    50.0,
                    50.0,
                    10.0,
                    ERASER_MODE_PRECISION_VECTOR_SLICE,
                    hit_lo.as_mut_ptr(),
                    hit_hi.as_mut_ptr(),
                    8,
                    &raw mut written
                ),
                InkFfiStatus::Ok
            );
            assert_eq!((written, hit_lo[0], hit_hi[0]), (1, 11, 22));

            let (mut splits, mut pts) = (
                [EraserSplitDescriptorC::default(); 8],
                [StrokePoint::default(); 64],
            );
            let (mut splits_written, mut points_written) = (0usize, 0usize);
            assert_eq!(
                ink_eraser_drain_splits(
                    engine,
                    splits.as_mut_ptr(),
                    splits.len(),
                    &raw mut splits_written,
                    pts.as_mut_ptr(),
                    pts.len(),
                    &raw mut points_written
                ),
                InkFfiStatus::Ok
            );
            assert_eq!(splits_written, 3);
            assert_eq!(splits[0].flags, ERASER_FLAG_WHOLE_REMOVED);
            assert_eq!(splits[1].flags, ERASER_FLAG_SPLIT_REPLACEMENT);
            assert_eq!(splits[2].flags, ERASER_FLAG_SPLIT_REPLACEMENT);
            assert!(points_written >= 4);

            assert_eq!(
                ink_hit_test_rect(
                    engine,
                    48.0,
                    48.0,
                    52.0,
                    52.0,
                    hit_lo.as_mut_ptr(),
                    hit_hi.as_mut_ptr(),
                    8,
                    &raw mut written
                ),
                InkFfiStatus::Ok
            );
            assert_eq!(written, 0);
            assert_eq!(
                ink_hit_test_rect(
                    engine,
                    5.0,
                    45.0,
                    15.0,
                    55.0,
                    hit_lo.as_mut_ptr(),
                    hit_hi.as_mut_ptr(),
                    8,
                    &raw mut written
                ),
                InkFfiStatus::Ok
            );
            assert_eq!(written, 1);

            ink_engine_destroy(engine);
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn stroke_end_detects_auto_shape_and_scribble_to_erase() {
        let engine = ink_engine_create(16_384, 128);
        let brush = BrushConfigC {
            rgba_packed: pack_premul_rgba8(0, 0, 0, 255),
            ..fountain_brush()
        };
        let mut verts = vec![InkVertex::default(); 16_384];
        let mut patch = StrokePatchHeader::default();
        let mut gesture = 99u8;

        // 1. Clean circle -> AutoShapeSnapped (1) and upserted into spatial index.
        let mut circle = Vec::new();
        for i in 0..=40 {
            let theta = core::f64::consts::TAU * (f64::from(i) / 40.0);
            let x = 100.0 + 40.0 * theta.cos();
            let y = 100.0 + 40.0 * theta.sin();
            circle.push(sample(x as f32, y as f32, f64::from(i) * 0.004));
        }

        let mut lift = *circle.last().unwrap();
        lift.phase = TouchPhase::Ended as u8;
        lift.timestamp_sec += 0.5;
        circle.push(lift);

        // SAFETY: Valid engine and buffers.
        unsafe {
            assert_eq!(
                ink_stroke_begin(engine, 1000, 1, 0, &raw const brush),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_push_samples(engine, circle.as_ptr(), circle.len()),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_stroke_end(
                    engine,
                    verts.as_mut_ptr(),
                    verts.len(),
                    &raw mut patch,
                    &raw mut gesture
                ),
                InkFfiStatus::Ok
            );
            assert_eq!(gesture, GESTURE_AUTO_SHAPE_SNAPPED);

            // 2. Dense horizontal scribble across the circle -> ScribbleErased (2).
            let mut scribble = Vec::new();
            let mut t = 0.0_f64;
            for pass in 0..8 {
                let x_start = if pass % 2 == 0 { 50.0_f32 } else { 150.0_f32 };
                let x_end = if pass % 2 == 0 { 150.0_f32 } else { 50.0_f32 };
                let y_base = 85.0_f32 + (pass as f32) * 4.0;
                for step in 0..8 {
                    let frac = (step as f32) / 7.0;
                    let x = x_start + (x_end - x_start) * frac;
                    scribble.push(sample(x, y_base, t));
                    t += 0.006;
                }
            }

            assert_eq!(
                ink_engine_set_scribble_to_erase(engine, 2),
                InkFfiStatus::InvalidArgument
            );
            for (id, enabled, expected) in [
                (1999, 0, GESTURE_NORMAL_STROKE),
                (2000, 1, GESTURE_SCRIBBLE_ERASED),
            ] {
                assert_eq!(
                    ink_engine_set_scribble_to_erase(engine, enabled),
                    InkFfiStatus::Ok
                );
                assert_eq!(
                    ink_stroke_begin(engine, id, 2, 0, &raw const brush),
                    InkFfiStatus::Ok
                );
                assert_eq!(
                    ink_push_samples(engine, scribble.as_ptr(), scribble.len()),
                    InkFfiStatus::Ok
                );
                assert_eq!(
                    ink_stroke_end(
                        engine,
                        verts.as_mut_ptr(),
                        verts.len(),
                        &raw mut patch,
                        &raw mut gesture
                    ),
                    InkFfiStatus::Ok
                );
                assert_eq!(gesture, expected);
            }

            // Original circle stroke was erased from the spatial index.
            let mut lo = [0u64; 4];
            let mut hi = [0u64; 4];
            let mut count = 0usize;
            assert_eq!(
                ink_hit_test_rect(
                    engine,
                    50.0,
                    50.0,
                    150.0,
                    150.0,
                    lo.as_mut_ptr(),
                    hi.as_mut_ptr(),
                    4,
                    &raw mut count
                ),
                InkFfiStatus::Ok
            );
            assert_eq!(count, 0);

            ink_engine_destroy(engine);
        }
    }

    #[test]
    fn multi_frame_accumulation_commit_retry_and_monotonic_timestamps() {
        let engine = ink_engine_create(256, 8);
        assert!(!engine.is_null());
        let brush = fountain_brush();
        let mut verts = vec![InkVertex::default(); 512];
        let mut patch = StrokePatchHeader {
            stamp_count: 77,
            ..StrokePatchHeader::default()
        };
        let mut gesture_kind = 99u8;
        // Short curved 4-point stroke (< 16 pt so NormalStroke).
        let samples = [
            sample(1.0, 2.0, 0.004),
            sample(3.0, 5.0, 0.008),
            sample(5.0, 4.0, 0.012),
            sample(7.0, 8.0, 0.016),
        ];
        let backwards = [sample(99.0, 0.0, 0.001)];
        let mut exported = [StrokePoint::default(); 8];
        let mut count = 0usize;

        // SAFETY: Live engine, bounded disjoint arrays, and valid stack objects.
        unsafe {
            assert_eq!(
                ink_stroke_begin(engine, 1, 2, 0, &raw const brush),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_stroke_begin(engine, 9, 9, 0, &raw const brush),
                InkFfiStatus::InvalidArgument
            );

            assert_eq!(
                ink_push_samples(engine, samples.as_ptr(), 2),
                InkFfiStatus::Ok
            );
            let packed =
                ink_tessellate_into(engine, verts.as_mut_ptr(), verts.len(), &raw mut patch);
            assert!(unpack_delta(packed).is_some());
            assert_eq!(
                (patch.stamp_count, patch.stroke_id_lo, patch.stroke_id_hi),
                (0, 1, 2)
            );

            assert_eq!(
                ink_push_samples(engine, backwards.as_ptr(), backwards.len()),
                InkFfiStatus::InvalidArgument
            );

            assert_eq!(
                ink_push_samples(engine, samples.as_ptr().add(2), 2),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_stroke_end(
                    engine,
                    verts.as_mut_ptr(),
                    1,
                    &raw mut patch,
                    &raw mut gesture_kind
                ),
                InkFfiStatus::BufferTooSmall
            );
            assert_eq!(gesture_kind, 99);

            assert_eq!(
                ink_stroke_end(
                    engine,
                    verts.as_mut_ptr(),
                    verts.len(),
                    &raw mut patch,
                    &raw mut gesture_kind
                ),
                InkFfiStatus::Ok
            );
            assert_eq!(gesture_kind, GESTURE_NORMAL_STROKE);
            assert!(patch.vertex_count >= 3);

            // Starting and cancelling a subsequent stroke preserves previously committed export.
            assert_eq!(
                ink_stroke_begin(engine, 3, 4, 0, &raw const brush),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_push_samples(engine, samples.as_ptr(), 2),
                InkFfiStatus::Ok
            );
            assert_eq!(ink_stroke_cancel(engine), InkFfiStatus::Ok);

            assert_eq!(
                ink_stroke_export_points(engine, exported.as_mut_ptr(), 8, &raw mut count),
                InkFfiStatus::Ok
            );
            assert!(count >= 2);
            let total_dt: u64 = exported[..count]
                .iter()
                .map(|pt| u64::from(pt.dt_micros))
                .sum();
            assert_eq!(total_dt, 12_000);

            ink_engine_destroy(engine);
        }
        assert!(ink_engine_create(usize::MAX, 1).is_null());
    }

    #[test]
    fn inactive_stroke_and_atomic_invalid_batches_and_uninit_buffers() {
        let engine = ink_engine_create(256, 16);
        assert!(!engine.is_null());
        let brush = fountain_brush();
        let one = [sample(42.0, 24.0, 0.010)];
        let mut uninit_verts: [MaybeUninit<InkVertex>; 256] = [MaybeUninit::uninit(); 256];
        let mut uninit_ribbon: [MaybeUninit<InkRibbonVertex>; 256] = [MaybeUninit::uninit(); 256];
        let mut uninit_patch: MaybeUninit<StrokePatchHeader> = MaybeUninit::uninit();
        let mut uninit_gesture: MaybeUninit<u8> = MaybeUninit::uninit();
        let mut uninit_points: [MaybeUninit<StrokePoint>; 8] = [MaybeUninit::uninit(); 8];
        let mut uninit_written: MaybeUninit<usize> = MaybeUninit::uninit();

        // SAFETY: Valid engine and uninitialized output buffers.
        unsafe {
            assert_eq!(
                ink_push_samples(engine, one.as_ptr(), one.len()),
                InkFfiStatus::StrokeNotActive
            );
            assert_eq!(
                ink_tessellate_into(
                    engine,
                    uninit_verts.as_mut_ptr().cast::<InkVertex>(),
                    uninit_verts.len(),
                    uninit_patch.as_mut_ptr(),
                ),
                PACKED_ERROR_SENTINEL
            );
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::StrokeNotActive);

            assert_eq!(
                ink_stroke_begin(engine, 100, 200, 0, &raw const brush),
                InkFfiStatus::Ok
            );
            let bad_batch = [
                sample(1.0, 2.0, 0.004),
                RawTouchSample {
                    zoom_scale: 0.0,
                    ..sample(3.0, 4.0, 0.008)
                },
            ];
            assert_eq!(
                ink_push_samples(engine, bad_batch.as_ptr(), bad_batch.len()),
                InkFfiStatus::InvalidArgument
            );
            assert_eq!((*engine).pending.len(), 0);

            assert_eq!(
                ink_push_samples(engine, one.as_ptr(), one.len()),
                InkFfiStatus::Ok
            );
            let packed = ink_tessellate_into(
                engine,
                uninit_verts.as_mut_ptr().cast::<InkVertex>(),
                uninit_verts.len(),
                uninit_patch.as_mut_ptr(),
            );
            let (_, vcount) = unpack_delta(packed).expect("uninit full");
            assert!(vcount >= 3);
            let patch = uninit_patch.assume_init();
            assert_eq!(patch.vertex_count, vcount);

            let ribbon_packed = ink_tessellate_ribbon_into(
                engine,
                uninit_ribbon.as_mut_ptr().cast::<InkRibbonVertex>(),
                uninit_ribbon.len(),
                uninit_patch.as_mut_ptr(),
            );
            assert!(unpack_delta(ribbon_packed).is_some());

            assert_eq!(
                ink_stroke_end(
                    engine,
                    uninit_verts.as_mut_ptr().cast::<InkVertex>(),
                    uninit_verts.len(),
                    uninit_patch.as_mut_ptr(),
                    uninit_gesture.as_mut_ptr(),
                ),
                InkFfiStatus::Ok
            );
            assert_eq!(uninit_gesture.assume_init(), GESTURE_NORMAL_STROKE);

            assert_eq!(
                ink_stroke_export_points(
                    engine,
                    uninit_points.as_mut_ptr().cast::<StrokePoint>(),
                    uninit_points.len(),
                    uninit_written.as_mut_ptr(),
                ),
                InkFfiStatus::Ok
            );
            assert_eq!(uninit_written.assume_init(), 1);
            assert!((uninit_points[0].assume_init().x - 42.0).abs() < 1e-4);

            ink_engine_destroy(engine);
        }
    }

    #[test]
    fn ffi_panic_barriers_catch_panic_and_latch_internal_panic() {
        let engine = ink_engine_create(256, 8);
        assert!(!engine.is_null());

        // SAFETY: Valid engine handle; exercises `guard.rs` catch_unwind barriers.
        unsafe {
            let status = with_engine_status(engine, |_| -> InkFfiStatus {
                panic!("synthetic panic inside status barrier");
            });
            assert_eq!(status, InkFfiStatus::InternalPanic);
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::InternalPanic);

            assert_eq!(ink_stroke_cancel(engine), InkFfiStatus::Ok);
            let packed = with_engine_packed(engine, |_| -> Result<u64, InkFfiStatus> {
                panic!("synthetic panic inside packed u64 barrier");
            });
            assert_eq!(packed, PACKED_ERROR_SENTINEL);
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::InternalPanic);

            assert_eq!(ink_stroke_cancel(engine), InkFfiStatus::Ok);
            let const_status = with_engine_const_status(engine, |_| -> InkFfiStatus {
                panic!("synthetic panic inside const barrier");
            });
            assert_eq!(const_status, InkFfiStatus::InternalPanic);
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::InternalPanic);

            let sentinel = usize::MAX as *mut InkEngine;
            assert_eq!(ink_get_last_error(ptr::null()), InkFfiStatus::NullPointer);
            assert_eq!(ink_get_last_error(sentinel), InkFfiStatus::InvalidHandle);
            ink_engine_destroy(ptr::null_mut());
            ink_engine_destroy(sentinel);

            ink_engine_destroy(engine);
        }
    }

    #[test]
    fn engine_create_rejects_capacities_exceeding_abi_limits() {
        assert!(ink_engine_create(MAX_ABI_VERTEX_CAPACITY.saturating_add(1), 1).is_null());
        assert!(ink_engine_create(256, MAX_ABI_STAMP_CAPACITY.saturating_add(1)).is_null());
    }
}
