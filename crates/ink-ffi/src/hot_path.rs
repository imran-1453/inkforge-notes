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

use ink_brushes::{
    recognize_shape, BrushDescriptor, BrushEngine, BrushKind, BrushRenderError, BrushRenderOutput,
    InkHitQuery, PredictedStrokeContinuation, ScribbleDetector, ShapeRecognizerOptions,
};
use ink_contracts::{
    unpack_premul_rgba8, BrushConfigC, EraserSplitDescriptorC, InkFfiStatus, InkRibbonVertex,
    InkVertex, RawTouchSample, StampInstance, StrokePatchHeader, StrokePoint, ABI_VERSION,
    ERASER_FLAG_SPLIT_REPLACEMENT, ERASER_FLAG_WHOLE_REMOVED,
};
use ink_eraser::{
    build_eraser_capsule, index_stroke_chunks, slice_stroke_points_by_capsule,
    slice_stroke_polygon, stroke_points_to_ribbon_polygon, EntityKind, EraserConfig,
    EraserContentFilter, EraserEngine, EraserMode, PageSpatialIndex, SplitStrokeResult,
};
use ink_math::width::pack_tilt;
use ink_math::{
    force_update_flags, touch_flags, ForceUpdate, InkError, InkPipelineOptions, LiveStrokePipeline,
    TouchPhase,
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
const MIN_TESS_VERTEX_CAPACITY: usize = 4096;
const MAX_TESS_VERTEX_CAPACITY: usize = 32_768;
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
struct ActiveStrokeState {
    id_lo: u64,
    id_hi: u64,
    layer_id: u32,
    brush: BrushConfigC,
    desc: BrushDescriptor,
    stroke_seed: u64,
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
    dirty_min: [f32; 2],
    dirty_max: [f32; 2],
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

/// Opaque engine handle owned by the native host shell (`Swift` / `Kotlin`).
#[derive(Debug)]
pub struct InkEngine {
    pipeline: Box<LiveStrokePipeline>,
    brush_engine: Box<BrushEngine>,
    active_stroke: Option<ActiveStrokeState>,
    pending: Vec<RawTouchSample>,
    predicted_samples: Vec<RawTouchSample>,
    predicted_points: Vec<StrokePoint>,
    committed_rdp_points: Vec<StrokePoint>,
    live_raw_points: Vec<StrokePoint>,
    scratch_live_points: Vec<StrokePoint>,
    scratch_pred_chain: Vec<StrokePoint>,
    last_sample_timestamp: Option<f64>,
    last_finished_points: Vec<StrokePoint>,
    tess_full_verts: Vec<InkVertex>,
    tess_ribbon_verts: Vec<InkRibbonVertex>,
    tess_indices: Vec<u32>,
    scratch_out_full: Vec<InkVertex>,
    scratch_out_ribbon: Vec<InkRibbonVertex>,
    scratch_out_stamps: Vec<StampInstance>,
    pending_end: Option<PendingStrokeEnd>,
    pending_end_verts: Vec<InkVertex>,
    pending_eraser_splits: Vec<EraserSplitDescriptorC>,
    pending_eraser_points: Vec<StrokePoint>,
    spatial_index: PageSpatialIndex,
    stored_strokes: HashMap<u64, StoredPageStroke>,
    id_to_internal: HashMap<(u64, u64), u64>,
    next_internal_id: u64,
    next_replacement_lo: u64,
    max_pending_capacity: usize,
    max_vertex_capacity: usize,
    max_stamp_capacity: usize,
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

#[inline]
const fn brush_uses_pattern_or_laser_path(kind: BrushKind) -> bool {
    matches!(
        kind,
        BrushKind::TechnicalUnderline
            | BrushKind::DashedPen
            | BrushKind::DottedPen
            | BrushKind::LaserPointer
    )
}

#[inline]
fn widen_ribbon_to_full(vertex: InkRibbonVertex, width_pt: f32, extra_flags: u32) -> InkVertex {
    let [r, g, b, a] = unpack_premul_rgba8(vertex.rgba_packed);
    let safe_width = if width_pt.is_finite() && width_pt > 0.0 {
        width_pt
    } else {
        DEFAULT_BASE_WIDTH_PT
    };
    let normal_y = if vertex.edge_dist < 0.0 { -1.0 } else { 1.0 };
    InkVertex {
        pos: vertex.pos,
        normal: [0.0, normal_y],
        uv: [vertex.arc_length / safe_width, vertex.edge_dist],
        color: [
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
            f32::from(a) / 255.0,
        ],
        width: safe_width,
        arc_length: vertex.arc_length,
        edge_aa: vertex.edge_dist,
        brush_flags: vertex.flags | extra_flags,
    }
}

fn compute_aabb_full(verts: &[InkVertex]) -> ([f32; 2], [f32; 2]) {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut any = false;
    for v in verts {
        let [x, y] = v.pos;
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

fn compute_aabb_ribbon(verts: &[InkRibbonVertex]) -> ([f32; 2], [f32; 2]) {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut any = false;
    for v in verts {
        let [x, y] = v.pos;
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

fn expand_indexed_full(
    verts: &[InkVertex],
    indices: &[u32],
    extra_flags: u32,
    dst: &mut Vec<InkVertex>,
) -> Result<(), InkFfiStatus> {
    let Some(new_len) = dst.len().checked_add(indices.len()) else {
        return Err(InkFfiStatus::BufferTooSmall);
    };
    if new_len > dst.capacity() {
        return Err(InkFfiStatus::BufferTooSmall);
    }
    for &idx in indices {
        let Some(&v) = verts.get(idx as usize) else {
            return Err(InkFfiStatus::InvalidArgument);
        };
        let mut out_v = v;
        out_v.brush_flags |= extra_flags;
        dst.push(out_v);
    }
    Ok(())
}

fn expand_indexed_ribbon_as_full(
    verts: &[InkRibbonVertex],
    indices: &[u32],
    width_pt: f32,
    extra_flags: u32,
    dst: &mut Vec<InkVertex>,
) -> Result<(), InkFfiStatus> {
    let Some(new_len) = dst.len().checked_add(indices.len()) else {
        return Err(InkFfiStatus::BufferTooSmall);
    };
    if new_len > dst.capacity() {
        return Err(InkFfiStatus::BufferTooSmall);
    }
    for &idx in indices {
        let Some(&v) = verts.get(idx as usize) else {
            return Err(InkFfiStatus::InvalidArgument);
        };
        dst.push(widen_ribbon_to_full(v, width_pt, extra_flags));
    }
    Ok(())
}

fn expand_indexed_ribbon(
    verts: &[InkRibbonVertex],
    indices: &[u32],
    extra_flags: u32,
    dst: &mut Vec<InkRibbonVertex>,
) -> Result<(), InkFfiStatus> {
    let Some(new_len) = dst.len().checked_add(indices.len()) else {
        return Err(InkFfiStatus::BufferTooSmall);
    };
    if new_len > dst.capacity() {
        return Err(InkFfiStatus::BufferTooSmall);
    }
    for &idx in indices {
        let Some(&v) = verts.get(idx as usize) else {
            return Err(InkFfiStatus::InvalidArgument);
        };
        let mut out_v = v;
        out_v.flags |= extra_flags;
        dst.push(out_v);
    }
    Ok(())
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
        let tess_vert_cap =
            max_vertex_capacity.clamp(MIN_TESS_VERTEX_CAPACITY, MAX_TESS_VERTEX_CAPACITY);
        let tess_index_cap = tess_vert_cap
            .saturating_mul(3)
            .min(MAX_TESS_VERTEX_CAPACITY * 3);
        let stamp_cap =
            max_stamp_capacity.clamp(MIN_STAMP_SCRATCH_CAPACITY, MAX_STAMP_SCRATCH_CAPACITY);

        let pending = preallocate(max_pending_capacity)?;
        let predicted_samples = preallocate(DEFAULT_PREDICTED_CAPACITY)?;
        let predicted_points = preallocate(DEFAULT_PREDICTED_CAPACITY)?;
        let committed_rdp_points = preallocate(max_pending_capacity)?;
        let live_raw_points = preallocate(max_pending_capacity)?;
        let scratch_live_points = preallocate(max_pending_capacity)?;
        let scratch_pred_chain = preallocate(DEFAULT_PREDICTED_CAPACITY.saturating_add(1))?;
        let last_finished_points = preallocate(max_pending_capacity)?;
        let tess_full_verts = preallocate(tess_vert_cap)?;
        let tess_ribbon_verts = preallocate(tess_vert_cap)?;
        let tess_indices = preallocate(tess_index_cap)?;
        let scratch_out_full = preallocate(tess_index_cap)?;
        let scratch_out_ribbon = preallocate(tess_index_cap)?;
        let scratch_out_stamps = preallocate(stamp_cap)?;
        let pending_end_verts = preallocate(tess_index_cap)?;
        let pending_eraser_splits = preallocate(DEFAULT_SPLIT_CAPACITY)?;
        let pending_eraser_points = preallocate(max_pending_capacity)?;

        let pipeline = Box::new(LiveStrokePipeline::new(InkPipelineOptions::default()).ok()?);
        let brush_points_cap = max_pending_capacity.clamp(512, 4096);
        let brush_engine = Box::new(BrushEngine::with_capacities(
            brush_points_cap,
            tess_vert_cap,
            tess_index_cap,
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
            scratch_pred_chain,
            last_sample_timestamp: None,
            last_finished_points,
            tess_full_verts,
            tess_ribbon_verts,
            tess_indices,
            scratch_out_full,
            scratch_out_ribbon,
            scratch_out_stamps,
            pending_end: None,
            pending_end_verts,
            pending_eraser_splits,
            pending_eraser_points,
            spatial_index: PageSpatialIndex::new(),
            stored_strokes: HashMap::new(),
            id_to_internal: HashMap::new(),
            next_internal_id: 1,
            next_replacement_lo: 1,
            max_pending_capacity,
            max_vertex_capacity,
            max_stamp_capacity,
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
        self.scratch_pred_chain.clear();
        self.last_sample_timestamp = None;
        self.pending_end = None;
        self.pending_end_verts.clear();
    }

    /// Tessellates `points` into `dst` (`Vec<InkVertex>`) with zero heap allocation using either
    /// `BrushEngine` (for pattern/laser brushes) or `LiveStrokePipeline::tessellate_full_into`.
    fn tessellate_points_to_full_scratch(
        pipeline: &mut LiveStrokePipeline,
        brush_engine: &mut BrushEngine,
        active: &ActiveStrokeState,
        points: &[StrokePoint],
        extra_flags: u32,
        scratch: (&mut Vec<InkVertex>, &mut Vec<u32>, &mut Vec<InkVertex>),
    ) -> Result<(), InkFfiStatus> {
        let (tess_full_verts, tess_indices, dst) = scratch;
        if points.is_empty() {
            return Ok(());
        }
        let width_pt = effective_stroke_width(&active.brush);
        if brush_uses_pattern_or_laser_path(active.desc.kind) {
            let output = brush_engine
                .render_stroke(&active.desc, points, active.stroke_seed)
                .map_err(|err| match err {
                    BrushRenderError::BufferTooSmall => InkFfiStatus::BufferTooSmall,
                    BrushRenderError::NonPersistentBrush => InkFfiStatus::InvalidArgument,
                })?;
            match output {
                BrushRenderOutput::Ribbon {
                    vertices, indices, ..
                } => {
                    expand_indexed_ribbon_as_full(vertices, indices, width_pt, extra_flags, dst)?;
                }
                BrushRenderOutput::EphemeralLaser {
                    trail_vertices,
                    trail_indices,
                    ..
                } => {
                    expand_indexed_ribbon_as_full(
                        trail_vertices,
                        trail_indices,
                        width_pt,
                        extra_flags,
                        dst,
                    )?;
                }
                BrushRenderOutput::Stamps { .. } => {}
            }
            return Ok(());
        }

        let v_cap = tess_full_verts.capacity();
        let i_cap = tess_indices.capacity();
        tess_full_verts.resize(v_cap, InkVertex::default());
        tess_indices.resize(i_cap, 0);

        let counts = pipeline
            .tessellate_full_into(points, tess_full_verts, tess_indices)
            .map_err(|err| match err {
                InkError::BufferTooSmall | InkError::CapacityExceeded => {
                    InkFfiStatus::BufferTooSmall
                }
                InkError::StrokeNotActive => InkFfiStatus::StrokeNotActive,
                InkError::InvalidInput | InkError::StrokeAlreadyActive => {
                    InkFfiStatus::InvalidArgument
                }
            })?;

        let used_verts = tess_full_verts.get(..counts.vertex_count).unwrap_or(&[]);
        let used_indices = tess_indices.get(..counts.index_count).unwrap_or(&[]);
        expand_indexed_full(used_verts, used_indices, extra_flags, dst)
    }

    /// Tessellates the active stroke (+ optional transient predicted continuation) into `out_verts`.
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
        self.scratch_out_full.clear();

        Self::tessellate_points_to_full_scratch(
            &mut self.pipeline,
            &mut self.brush_engine,
            &active,
            &self.scratch_live_points,
            0,
            (
                &mut self.tess_full_verts,
                &mut self.tess_indices,
                &mut self.scratch_out_full,
            ),
        )?;
        let committed_vert_count = self.scratch_out_full.len();

        if !self.predicted_points.is_empty() && active.desc.accepts_predicted_samples() {
            self.scratch_pred_chain.clear();
            let pred_cap = self.scratch_pred_chain.capacity();
            if let Some(&anchor) = self.scratch_live_points.last() {
                if self.scratch_pred_chain.len() < pred_cap {
                    self.scratch_pred_chain.push(anchor);
                }
            }
            for &pt in &self.predicted_points {
                if self.scratch_pred_chain.len() >= pred_cap {
                    break;
                }
                self.scratch_pred_chain.push(pt);
            }
            Self::tessellate_points_to_full_scratch(
                &mut self.pipeline,
                &mut self.brush_engine,
                &active,
                &self.scratch_pred_chain,
                VERTEX_FLAG_PREDICTED,
                (
                    &mut self.tess_full_verts,
                    &mut self.tess_indices,
                    &mut self.scratch_out_full,
                ),
            )?;
        }

        let required = self.scratch_out_full.len();
        if required > out_cap {
            return Err(InkFfiStatus::BufferTooSmall);
        }
        let packed = pack_delta_checked(0, required).ok_or(InkFfiStatus::InvalidArgument)?;
        let written_u32 = u32::try_from(required).map_err(|_| InkFfiStatus::InvalidArgument)?;
        let frozen_u32 =
            u32::try_from(committed_vert_count).map_err(|_| InkFfiStatus::InvalidArgument)?;

        // SAFETY: Caller verified `out_verts` is non-null, aligned, non-overlapping, and valid
        // for `out_cap >= required` writes.
        let _ = unsafe { write_slice_uninit(out_verts, &self.scratch_out_full) };
        let (dirty_min, dirty_max) = compute_aabb_full(&self.scratch_out_full);
        // SAFETY: Caller verified `out_patch` is null or aligned and writable.
        unsafe {
            write_optional_uninit(
                out_patch,
                StrokePatchHeader {
                    stroke_id_lo: active.id_lo,
                    stroke_id_hi: active.id_hi,
                    first_vertex_offset: 0,
                    vertex_count: written_u32,
                    frozen_vertex_count: frozen_u32,
                    stamp_count: 0,
                    dirty_min,
                    dirty_max,
                },
            );
        }
        Ok(packed)
    }

    fn render_committed_ribbon_to_scratch(
        &mut self,
        active: &ActiveStrokeState,
    ) -> Result<(), InkFfiStatus> {
        if self.scratch_live_points.is_empty() {
            return Ok(());
        }
        let output = self
            .brush_engine
            .render_stroke(&active.desc, &self.scratch_live_points, active.stroke_seed)
            .map_err(|err| match err {
                BrushRenderError::BufferTooSmall => InkFfiStatus::BufferTooSmall,
                BrushRenderError::NonPersistentBrush => InkFfiStatus::InvalidArgument,
            })?;

        match output {
            BrushRenderOutput::Ribbon {
                vertices, indices, ..
            } => expand_indexed_ribbon(vertices, indices, 0, &mut self.scratch_out_ribbon),
            BrushRenderOutput::EphemeralLaser {
                trail_vertices,
                trail_indices,
                ..
            } => expand_indexed_ribbon(
                trail_vertices,
                trail_indices,
                0,
                &mut self.scratch_out_ribbon,
            ),
            BrushRenderOutput::Stamps { .. } => {
                let v_cap = self.tess_ribbon_verts.capacity();
                let i_cap = self.tess_indices.capacity();
                self.tess_ribbon_verts
                    .resize(v_cap, InkRibbonVertex::default());
                self.tess_indices.resize(i_cap, 0);
                let counts = self
                    .pipeline
                    .tessellate_ribbon_into(
                        &self.scratch_live_points,
                        &mut self.tess_ribbon_verts,
                        &mut self.tess_indices,
                    )
                    .map_err(|_| InkFfiStatus::BufferTooSmall)?;
                let used_v = self
                    .tess_ribbon_verts
                    .get(..counts.vertex_count)
                    .unwrap_or(&[]);
                let used_i = self.tess_indices.get(..counts.index_count).unwrap_or(&[]);
                expand_indexed_ribbon(used_v, used_i, 0, &mut self.scratch_out_ribbon)
            }
        }
    }

    /// Tessellates the active stroke (+ optional transient predicted continuation) into lightweight
    /// 24-byte `InkRibbonVertex` output via `ink-brushes::BrushEngine`.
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
        self.render_committed_ribbon_to_scratch(&active)?;
        let committed_vert_count = self.scratch_out_ribbon.len();

        if !self.predicted_points.is_empty() && active.desc.accepts_predicted_samples() {
            let continuation = PredictedStrokeContinuation {
                anchor_point: self.scratch_live_points.last().copied(),
                prior_arc_length_pt: compute_polyline_arc_length(&self.scratch_live_points),
                prior_width_pt: self
                    .scratch_live_points
                    .last()
                    .map_or(effective_stroke_width(&active.brush), |p| p.width),
            };
            if let Ok(Some(BrushRenderOutput::Ribbon {
                vertices, indices, ..
            })) = self.brush_engine.render_predicted_stroke(
                &active.desc,
                &self.predicted_points,
                continuation,
                active.stroke_seed,
            ) {
                expand_indexed_ribbon(
                    vertices,
                    indices,
                    VERTEX_FLAG_PREDICTED,
                    &mut self.scratch_out_ribbon,
                )?;
            }
        }

        let required = self.scratch_out_ribbon.len();
        if required > out_cap {
            return Err(InkFfiStatus::BufferTooSmall);
        }
        let packed = pack_delta_checked(0, required).ok_or(InkFfiStatus::InvalidArgument)?;
        let written_u32 = u32::try_from(required).map_err(|_| InkFfiStatus::InvalidArgument)?;
        let frozen_u32 =
            u32::try_from(committed_vert_count).map_err(|_| InkFfiStatus::InvalidArgument)?;

        // SAFETY: Caller verified `out_verts` is non-null, aligned, non-overlapping, and valid
        // for `out_cap >= required` writes.
        let _ = unsafe { write_slice_uninit(out_verts, &self.scratch_out_ribbon) };
        let (dirty_min, dirty_max) = compute_aabb_ribbon(&self.scratch_out_ribbon);
        // SAFETY: Caller verified `out_patch` is null or aligned and writable.
        unsafe {
            write_optional_uninit(
                out_patch,
                StrokePatchHeader {
                    stroke_id_lo: active.id_lo,
                    stroke_id_hi: active.id_hi,
                    first_vertex_offset: 0,
                    vertex_count: written_u32,
                    frozen_vertex_count: frozen_u32,
                    stamp_count: 0,
                    dirty_min,
                    dirty_max,
                },
            );
        }
        Ok(packed)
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

        if !self.scratch_live_points.is_empty() {
            let output = self
                .brush_engine
                .render_stroke(&active.desc, &self.scratch_live_points, active.stroke_seed)
                .map_err(|err| match err {
                    BrushRenderError::BufferTooSmall => InkFfiStatus::BufferTooSmall,
                    BrushRenderError::NonPersistentBrush => InkFfiStatus::InvalidArgument,
                })?;

            if let BrushRenderOutput::Stamps { instances, .. } = output {
                if instances.len() > self.scratch_out_stamps.capacity() {
                    return Err(InkFfiStatus::BufferTooSmall);
                }
                self.scratch_out_stamps.extend_from_slice(instances);
            }
        }

        if !self.predicted_points.is_empty()
            && active.desc.accepts_predicted_samples()
            && matches!(
                active.desc.kind,
                BrushKind::GraphitePencil | BrushKind::Watercolor | BrushKind::SoftBrush
            )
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
                    return Err(InkFfiStatus::BufferTooSmall);
                }
                self.scratch_out_stamps.extend_from_slice(instances);
            }
        }

        let required = self.scratch_out_stamps.len();
        if required > out_cap {
            return Err(InkFfiStatus::BufferTooSmall);
        }
        let packed = pack_delta_checked(0, required).ok_or(InkFfiStatus::InvalidArgument)?;
        let written_u32 = u32::try_from(required).map_err(|_| InkFfiStatus::InvalidArgument)?;

        // SAFETY: Caller verified `out_stamps` is non-null, aligned, non-overlapping, and valid
        // for `out_cap >= required` writes.
        let _ = unsafe { write_slice_uninit(out_stamps, &self.scratch_out_stamps) };
        let (dirty_min, dirty_max) = compute_aabb_stamps(&self.scratch_out_stamps);
        // SAFETY: Caller verified `out_patch` is null or aligned and writable.
        unsafe {
            write_optional_uninit(
                out_patch,
                StrokePatchHeader {
                    stroke_id_lo: active.id_lo,
                    stroke_id_hi: active.id_hi,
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

    fn prepare_stroke_end(&mut self, active: &ActiveStrokeState) -> Result<(), InkFfiStatus> {
        if self.pending_end.is_some() {
            return Ok(());
        }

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

        let (gesture_kind, final_points, scribble_targets) =
            if scribble.is_scribble && !scribble.target_stroke_ids.is_empty() {
                (
                    GESTURE_SCRIBBLE_ERASED,
                    Vec::new(),
                    scribble.target_stroke_ids,
                )
            } else {
                // 2. 0-ms pure geometric DrawnShape check on dense pre-RDP stroke geometry.
                let recognized =
                    if active.desc.is_persistent() && active.desc.kind != BrushKind::MaskingTape {
                        recognize_shape(&self.live_raw_points, ShapeRecognizerOptions::default())
                    } else {
                        None
                    };

                if let Some(mut shape) = recognized {
                    distribute_duration_across_snapped(&mut shape.snapped_points, total_dt_us);
                    (GESTURE_AUTO_SHAPE_SNAPPED, shape.snapped_points, Vec::new())
                } else {
                    let pts = if self.committed_rdp_points.is_empty() {
                        self.live_raw_points.clone()
                    } else {
                        self.committed_rdp_points.clone()
                    };
                    (GESTURE_NORMAL_STROKE, pts, Vec::new())
                }
            };

        self.pending_end_verts.clear();
        if gesture_kind != GESTURE_SCRIBBLE_ERASED && !final_points.is_empty() {
            Self::tessellate_points_to_full_scratch(
                &mut self.pipeline,
                &mut self.brush_engine,
                active,
                &final_points,
                0,
                (
                    &mut self.tess_full_verts,
                    &mut self.tess_indices,
                    &mut self.pending_end_verts,
                ),
            )?;
        }
        let (dirty_min, dirty_max) = compute_aabb_full(&self.pending_end_verts);
        self.pending_end = Some(PendingStrokeEnd {
            gesture_kind,
            final_points,
            scribble_targets,
            dirty_min,
            dirty_max,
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
        let affected_count = splits
            .iter()
            .filter(|s| self.stored_strokes.contains_key(&s.removed_stroke_id))
            .count();

        if affected_count > out.cap {
            // SAFETY: Caller verified `out.written` is non-null, aligned, and writable.
            unsafe {
                write_scalar_uninit(out.written, affected_count);
            }
            return InkFfiStatus::BufferTooSmall;
        }

        let mut lo_out = Vec::with_capacity(affected_count);
        let mut hi_out = Vec::with_capacity(affected_count);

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
        let _ = (engine.max_vertex_capacity, engine.max_stamp_capacity);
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

        let desc = BrushDescriptor::from_brush_config_c(&brush_cfg);
        engine.pending.clear();
        engine.predicted_samples.clear();
        engine.predicted_points.clear();
        engine.committed_rdp_points.clear();
        engine.live_raw_points.clear();
        engine.scratch_live_points.clear();
        engine.last_sample_timestamp = None;
        engine.pending_end = None;
        engine.pending_end_verts.clear();
        engine.active_stroke = Some(ActiveStrokeState {
            id_lo: stroke_id_lo,
            id_hi: stroke_id_hi,
            layer_id,
            brush: brush_cfg,
            desc,
            stroke_seed: stroke_id_lo ^ stroke_id_hi.rotate_left(17),
        });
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
                let dt_us = engine.last_sample_timestamp.map_or(0.0, |last| {
                    ((sample.timestamp_sec - last) * 1_000_000.0).max(0.0)
                });
                let dt_micros = dt_us.round() as u32;
                engine.last_sample_timestamp = Some(sample.timestamp_sec);
                engine.pending.push(*sample);

                let _ = engine.pipeline.push_sample(*sample);
                engine.drain_rdp_window();

                let is_transient = sample.phase == TouchPhase::Predicted as u8
                    || (sample.flags & touch_flags::HOVER) != 0;
                if !is_transient && engine.live_raw_points.len() < engine.live_raw_points.capacity()
                {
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
            Ok(_) => {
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

/// Writes full 56-byte [`InkVertex`] triangle geometry directly into a `Swift` `.storageModeShared`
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

        let required = engine.pending_end_verts.len();
        if required > out_cap {
            return InkFfiStatus::BufferTooSmall;
        }
        let Ok(written_u32) = u32::try_from(required) else {
            return InkFfiStatus::InvalidArgument;
        };

        let Some(prepared) = engine.pending_end.take() else {
            return InkFfiStatus::InternalPanic;
        };

        // SAFETY: Output pointers validated above and `out_cap >= required`.
        unsafe {
            let _ = write_slice_uninit(out_verts, &engine.pending_end_verts);
            write_optional_uninit(
                out_patch,
                StrokePatchHeader {
                    stroke_id_lo: active.id_lo,
                    stroke_id_hi: active.id_hi,
                    first_vertex_offset: 0,
                    vertex_count: written_u32,
                    frozen_vertex_count: written_u32,
                    stamp_count: 0,
                    dirty_min: prepared.dirty_min,
                    dirty_max: prepared.dirty_max,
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
        InkFfiStatus::Ok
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
    fn stroke_end_detects_auto_shape_and_scribble_to_erase() {
        let engine = ink_engine_create(1024, 128);
        let brush = BrushConfigC {
            rgba_packed: pack_premul_rgba8(0, 0, 0, 255),
            ..fountain_brush()
        };
        let mut verts = vec![InkVertex::default(); 4096];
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
                ink_stroke_begin(engine, 2000, 2, 0, &raw const brush),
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
            assert_eq!(gesture, GESTURE_SCRIBBLE_ERASED);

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
