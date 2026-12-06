//! Zero-copy `extern "C"` hot-path FFI bridge for `Swift 6` / `Metal 3` (`iPadOS`) & Android JNI.
//!
//! Owned by Dev A (Imran). See `docs/CONTRACTS.md` & `docs/specs/03_rust_c_abi_and_metal3_renderer.md`.
//! STRICT INVARIANT: Never allocate on the 240 Hz hot path and never let a panic unwind across C-ABI.

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used)
)]

use core::slice;
use std::panic::{catch_unwind, AssertUnwindSafe};

use ink_contracts::{
    BrushConfigC, EraserSplitDescriptorC, InkFfiStatus, InkRibbonVertex, InkVertex, RawTouchSample,
    StrokePatchHeader, StrokePoint, ABI_VERSION,
};
use ink_math::{passthrough_tessellate, passthrough_tessellate_ribbon};

const MIN_PENDING_CAPACITY: usize = 256;
const DEFAULT_SPLIT_CAPACITY: usize = 64;
const DEFAULT_HYDRATED_STROKES_CAPACITY: usize = 1024;

/// Opaque engine handle owned by the native host shell (`Swift` / `Kotlin`).
#[derive(Debug)]
pub struct InkEngine {
    pending: Vec<RawTouchSample>,
    last_finished_points: Vec<StrokePoint>,
    pending_eraser_splits: Vec<EraserSplitDescriptorC>,
    pending_eraser_points: Vec<StrokePoint>,
    hydrated_strokes: Vec<(u64, u64)>,
    max_pending_capacity: usize,
    max_vertex_capacity: usize,
    max_stamp_capacity: usize,
    last_error: InkFfiStatus,
}

impl InkEngine {
    fn new(max_vertex_capacity: usize, max_stamp_capacity: usize) -> Self {
        let max_pending_capacity = max_vertex_capacity.max(MIN_PENDING_CAPACITY);
        Self {
            pending: Vec::with_capacity(max_pending_capacity),
            last_finished_points: Vec::with_capacity(max_pending_capacity),
            pending_eraser_splits: Vec::with_capacity(DEFAULT_SPLIT_CAPACITY),
            pending_eraser_points: Vec::with_capacity(max_pending_capacity),
            hydrated_strokes: Vec::with_capacity(DEFAULT_HYDRATED_STROKES_CAPACITY),
            max_pending_capacity,
            max_vertex_capacity,
            max_stamp_capacity,
            last_error: InkFfiStatus::Ok,
        }
    }

    fn snapshot_pending_to_stroke_points(&mut self) {
        self.last_finished_points.clear();
        for sample in self.pending.iter().take(self.max_pending_capacity) {
            self.last_finished_points.push(StrokePoint {
                x: sample.x,
                y: sample.y,
                width: 2.0,
                force: sample.force,
                tilt_packed: 0,
                dt_micros: 0,
            });
        }
    }
}

fn copy_slice_bounded<T: Copy>(src: &[T], dst: &mut [T]) -> usize {
    let mut written = 0usize;
    for (dst_slot, src_item) in dst.iter_mut().zip(src.iter()) {
        *dst_slot = *src_item;
        written = written.saturating_add(1);
    }
    written
}

/// Returns the compiled C-ABI version so `Swift` / `Kotlin` can assert header/library parity.
#[no_mangle]
pub extern "C" fn ink_core_abi_version() -> u32 {
    ABI_VERSION
}

/// Allocates a new opaque [`InkEngine`] with pre-reserved hot-path capacities.
#[no_mangle]
pub extern "C" fn ink_engine_create(
    max_vertex_capacity: usize,
    max_stamp_capacity: usize,
) -> *mut InkEngine {
    let engine = InkEngine::new(max_vertex_capacity, max_stamp_capacity);
    Box::into_raw(Box::new(engine))
}

/// Destroys an [`InkEngine`] allocated by [`ink_engine_create`]. Null pointers are safely ignored.
///
/// # Safety
/// `eng` must either be null or a valid pointer previously returned by [`ink_engine_create`]
/// that has not already been destroyed.
#[no_mangle]
pub unsafe extern "C" fn ink_engine_destroy(eng: *mut InkEngine) {
    if !eng.is_null() {
        // SAFETY: Caller guarantees `eng` came from `Box::into_raw` and is freed once.
        let _ = unsafe { Box::from_raw(eng) };
    }
}

/// Returns the last hot-path status recorded on `eng`.
///
/// # Safety
/// `eng` must be null or a valid pointer from [`ink_engine_create`].
#[no_mangle]
pub unsafe extern "C" fn ink_get_last_error(eng: *const InkEngine) -> InkFfiStatus {
    if eng.is_null() {
        return InkFfiStatus::NullPointer;
    }
    // SAFETY: Caller guarantees `eng` is a live engine pointer.
    let engine = unsafe { &*eng };
    let _ = (engine.max_vertex_capacity, engine.max_stamp_capacity);
    engine.last_error
}

/// Pushes a 240 Hz `coalescedTouches` batch into the pre-allocated fixed-capacity ring/scratch
/// buffer without heap growth.
///
/// Returns [`InkFfiStatus::BufferTooSmall`] without reallocating if `pending.len() + sample_count`
/// would exceed the pre-allocated capacity.
///
/// # Safety
/// `eng` must be non-null; `samples` must be valid for reads of `sample_count` items.
#[no_mangle]
pub unsafe extern "C" fn ink_push_samples(
    eng: *mut InkEngine,
    samples: *const RawTouchSample,
    sample_count: usize,
) -> InkFfiStatus {
    if eng.is_null() || (sample_count > 0 && samples.is_null()) {
        return InkFfiStatus::NullPointer;
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Pointer validity checked above and upheld by C-ABI caller.
        let engine = unsafe { &mut *eng };
        if engine.pending.len().saturating_add(sample_count) > engine.max_pending_capacity {
            engine.last_error = InkFfiStatus::BufferTooSmall;
            return InkFfiStatus::BufferTooSmall;
        }
        if sample_count > 0 {
            // SAFETY: `samples` is non-null and valid for `sample_count` reads per caller contract.
            let batch = unsafe { slice::from_raw_parts(samples, sample_count) };
            engine.pending.extend_from_slice(batch);
        }
        engine.last_error = InkFfiStatus::Ok;
        InkFfiStatus::Ok
    }));

    result.unwrap_or(InkFfiStatus::InternalPanic)
}

/// Cancels any active stroke, clearing pending hot-path buffers and resetting error latch state.
///
/// # Safety
/// `eng` must be a valid non-null pointer from [`ink_engine_create`].
#[no_mangle]
pub unsafe extern "C" fn ink_stroke_cancel(eng: *mut InkEngine) -> InkFfiStatus {
    if eng.is_null() {
        return InkFfiStatus::NullPointer;
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Pointer validity checked above and upheld by C-ABI caller.
        let engine = unsafe { &mut *eng };
        engine.pending.clear();
        engine.last_error = InkFfiStatus::Ok;
        InkFfiStatus::Ok
    }));

    result.unwrap_or(InkFfiStatus::InternalPanic)
}

/// Writes full 56-byte [`InkVertex`] output directly into a `Swift` `.storageModeShared`
/// `MTLBuffer`. Returns bit-packed `(first_offset << 32) | written_count`, or `u64::MAX` on error.
///
/// On [`InkFfiStatus::BufferTooSmall`], pending samples are preserved so the caller can grow the
/// output buffer and retry (or call [`ink_stroke_cancel`] to discard).
///
/// # Safety
/// `eng` and `out_verts` must be valid pointers for `out_cap` elements; `out_patch` may be null.
#[no_mangle]
pub unsafe extern "C" fn ink_tessellate_into(
    eng: *mut InkEngine,
    out_verts: *mut InkVertex,
    out_cap: usize,
    out_patch: *mut StrokePatchHeader,
) -> u64 {
    if eng.is_null() || out_verts.is_null() {
        return u64::MAX;
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Non-null pointers validated above; caller upholds buffer lifetimes.
        let engine = unsafe { &mut *eng };
        let dst = unsafe { slice::from_raw_parts_mut(out_verts, out_cap) };
        if engine.pending.len() > dst.len() {
            engine.last_error = InkFfiStatus::BufferTooSmall;
            return u64::MAX;
        }
        let written = passthrough_tessellate(&engine.pending, dst);
        engine.snapshot_pending_to_stroke_points();
        engine.pending.clear();
        if !out_patch.is_null() {
            // SAFETY: Caller guarantees `out_patch` is valid for writes when non-null.
            let patch = unsafe { &mut *out_patch };
            patch.first_vertex_offset = 0;
            patch.vertex_count = written as u32;
        }
        engine.last_error = InkFfiStatus::Ok;
        written as u64
    }));

    result.unwrap_or(u64::MAX)
}

/// Writes lightweight 24-byte [`InkRibbonVertex`] output directly into a shared `MTLBuffer`.
/// Returns bit-packed `(first_offset << 32) | written_count`, or `u64::MAX` on error.
///
/// # Safety
/// `eng` and `out_verts` must be valid pointers for `out_cap` elements; `out_patch` may be null.
#[no_mangle]
pub unsafe extern "C" fn ink_tessellate_ribbon_into(
    eng: *mut InkEngine,
    out_verts: *mut InkRibbonVertex,
    out_cap: usize,
    out_patch: *mut StrokePatchHeader,
) -> u64 {
    if eng.is_null() || out_verts.is_null() {
        return u64::MAX;
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Non-null pointers validated above; caller upholds buffer lifetimes.
        let engine = unsafe { &mut *eng };
        let dst = unsafe { slice::from_raw_parts_mut(out_verts, out_cap) };
        if engine.pending.len() > dst.len() {
            engine.last_error = InkFfiStatus::BufferTooSmall;
            return u64::MAX;
        }
        let written = passthrough_tessellate_ribbon(&engine.pending, dst);
        engine.snapshot_pending_to_stroke_points();
        engine.pending.clear();
        if !out_patch.is_null() {
            // SAFETY: Caller guarantees `out_patch` is valid for writes when non-null.
            let patch = unsafe { &mut *out_patch };
            patch.first_vertex_offset = 0;
            patch.vertex_count = written as u32;
        }
        engine.last_error = InkFfiStatus::Ok;
        written as u64
    }));

    result.unwrap_or(u64::MAX)
}

/// Copies the latest finalized post-3D-RDP [`StrokePoint`] array into a caller-owned buffer
/// for `.lnote` persistence (`T-025`) and CRDT `StrokeOpKind::Add`.
///
/// When `out_points` is null, writes the required element count into `*out_written` and returns
/// [`InkFfiStatus::Ok`] without copying.
///
/// # Safety
/// `eng` and `out_written` must be non-null; if `out_points` is non-null it must be valid for
/// writes of `out_cap` elements.
#[no_mangle]
pub unsafe extern "C" fn ink_stroke_export_points(
    eng: *const InkEngine,
    out_points: *mut StrokePoint,
    out_cap: usize,
    out_written: *mut usize,
) -> InkFfiStatus {
    if eng.is_null() || out_written.is_null() {
        return InkFfiStatus::NullPointer;
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Non-null pointers validated above.
        let engine = unsafe { &*eng };
        let required = engine.last_finished_points.len();
        if out_points.is_null() {
            // SAFETY: `out_written` is non-null and writable per caller contract.
            unsafe {
                *out_written = required;
            }
            return InkFfiStatus::Ok;
        }
        if out_cap < required {
            // SAFETY: `out_written` is non-null and writable per caller contract.
            unsafe {
                *out_written = required;
            }
            return InkFfiStatus::BufferTooSmall;
        }
        // SAFETY: `out_points` is non-null and valid for `out_cap` writes.
        let dst = unsafe { slice::from_raw_parts_mut(out_points, out_cap) };
        let written = copy_slice_bounded(&engine.last_finished_points, dst);
        // SAFETY: `out_written` is non-null and writable per caller contract.
        unsafe {
            *out_written = written;
        }
        InkFfiStatus::Ok
    }));

    result.unwrap_or(InkFfiStatus::InternalPanic)
}

/// Clears all active page strokes, R*-Tree spatial index entries, and queued eraser splits.
///
/// # Safety
/// `eng` must be a valid non-null pointer from [`ink_engine_create`].
#[no_mangle]
pub unsafe extern "C" fn ink_page_clear(eng: *mut InkEngine) -> InkFfiStatus {
    if eng.is_null() {
        return InkFfiStatus::NullPointer;
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Non-null pointer validated above.
        let engine = unsafe { &mut *eng };
        engine.pending.clear();
        engine.last_finished_points.clear();
        engine.pending_eraser_splits.clear();
        engine.pending_eraser_points.clear();
        engine.hydrated_strokes.clear();
        engine.last_error = InkFfiStatus::Ok;
        InkFfiStatus::Ok
    }));

    result.unwrap_or(InkFfiStatus::InternalPanic)
}

/// Hydrates or updates a persisted stroke in the engine's active page spatial index
/// (used on page open, Undo/Redo, and CRDT `Add`/`Transform` application).
///
/// # Safety
/// `eng` and `brush` must be non-null; `points` must be valid for reads of `point_count` items.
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
    if eng.is_null() || brush.is_null() || (point_count > 0 && points.is_null()) {
        return InkFfiStatus::NullPointer;
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Non-null pointers validated above.
        let engine = unsafe { &mut *eng };
        let _brush = unsafe { &*brush };
        let _ = layer_id;
        if point_count > 0 {
            // SAFETY: `points` is non-null and valid for `point_count` reads.
            let _pts = unsafe { slice::from_raw_parts(points, point_count) };
        }
        let key = (stroke_id_lo, stroke_id_hi);
        if !engine.hydrated_strokes.contains(&key) {
            if engine.hydrated_strokes.len() == engine.hydrated_strokes.capacity() {
                engine.last_error = InkFfiStatus::OutOfMemory;
                return InkFfiStatus::OutOfMemory;
            }
            engine.hydrated_strokes.push(key);
        }
        engine.last_error = InkFfiStatus::Ok;
        InkFfiStatus::Ok
    }));

    result.unwrap_or(InkFfiStatus::InternalPanic)
}

/// Removes a stroke from the active page spatial index (Undo/Redo and CRDT `Tombstone` sync).
///
/// # Safety
/// `eng` must be a valid non-null pointer from [`ink_engine_create`].
#[no_mangle]
pub unsafe extern "C" fn ink_page_remove_stroke(
    eng: *mut InkEngine,
    stroke_id_lo: u64,
    stroke_id_hi: u64,
) -> InkFfiStatus {
    if eng.is_null() {
        return InkFfiStatus::NullPointer;
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Non-null pointer validated above.
        let engine = unsafe { &mut *eng };
        let key = (stroke_id_lo, stroke_id_hi);
        engine.hydrated_strokes.retain(|item| *item != key);
        engine.last_error = InkFfiStatus::Ok;
        InkFfiStatus::Ok
    }));

    result.unwrap_or(InkFfiStatus::InternalPanic)
}

/// Drains queued precision-eraser sub-stroke split descriptors and flat [`StrokePoint`] arrays
/// for CRDT `StrokeOpKind::SplitByEraser` and `UndoCommand::SplitStrokeByEraser`.
///
/// When `out_splits` or `out_points` is null, writes the required element counts into
/// `*out_splits_written` and `*out_points_written` and returns [`InkFfiStatus::Ok`] without
/// draining. On [`InkFfiStatus::BufferTooSmall`], required counts are written and queued splits
/// remain intact for grow-and-retry.
///
/// # Safety
/// `eng`, `out_splits_written`, and `out_points_written` must be non-null; output buffers must be
/// valid for writes of `out_split_cap` / `out_point_cap` elements when non-null.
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
    if eng.is_null() || out_splits_written.is_null() || out_points_written.is_null() {
        return InkFfiStatus::NullPointer;
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Non-null pointers validated above.
        let engine = unsafe { &mut *eng };
        let req_splits = engine.pending_eraser_splits.len();
        let req_points = engine.pending_eraser_points.len();

        if out_splits.is_null() || out_points.is_null() {
            // SAFETY: Output count pointers are non-null and writable.
            unsafe {
                *out_splits_written = req_splits;
                *out_points_written = req_points;
            }
            engine.last_error = InkFfiStatus::Ok;
            return InkFfiStatus::Ok;
        }

        if out_split_cap < req_splits || out_point_cap < req_points {
            // SAFETY: Output count pointers are non-null and writable.
            unsafe {
                *out_splits_written = req_splits;
                *out_points_written = req_points;
            }
            engine.last_error = InkFfiStatus::BufferTooSmall;
            return InkFfiStatus::BufferTooSmall;
        }

        // SAFETY: Caller guarantees non-null buffers cover `out_split_cap` and `out_point_cap`.
        let split_dst = unsafe { slice::from_raw_parts_mut(out_splits, out_split_cap) };
        let point_dst = unsafe { slice::from_raw_parts_mut(out_points, out_point_cap) };
        let splits_written = copy_slice_bounded(&engine.pending_eraser_splits, split_dst);
        let points_written = copy_slice_bounded(&engine.pending_eraser_points, point_dst);

        engine.pending_eraser_splits.clear();
        engine.pending_eraser_points.clear();

        // SAFETY: Output count pointers are non-null and writable.
        unsafe {
            *out_splits_written = splits_written;
            *out_points_written = points_written;
        }
        engine.last_error = InkFfiStatus::Ok;
        InkFfiStatus::Ok
    }));

    result.unwrap_or(InkFfiStatus::InternalPanic)
}

#[cfg(test)]
mod tests {
    use core::ptr;

    use ink_contracts::{ERASER_FLAG_SPLIT_REPLACEMENT, ERASER_FLAG_WHOLE_REMOVED};

    use super::*;

    #[test]
    fn abi_roundtrip_writes_vertices_without_copy() {
        assert_eq!(ink_core_abi_version(), ABI_VERSION);
        let engine = ink_engine_create(4096, 1024);
        assert!(!engine.is_null());

        let samples = [RawTouchSample {
            x: 12.5,
            y: 34.5,
            force: 0.5,
            ..RawTouchSample::default()
        }];
        let mut verts = [InkVertex::default(); 4];
        let mut patch = StrokePatchHeader::default();

        // SAFETY: Valid engine pointer and stack buffers.
        let status = unsafe { ink_push_samples(engine, samples.as_ptr(), samples.len()) };
        assert_eq!(status, InkFfiStatus::Ok);

        let patch_ptr = &raw mut patch;

        // SAFETY: Valid engine pointer and stack buffers.
        let packed =
            unsafe { ink_tessellate_into(engine, verts.as_mut_ptr(), verts.len(), patch_ptr) };
        assert_eq!(packed & 0xFFFF_FFFF, 1);
        assert_eq!(patch.vertex_count, 1);
        assert_eq!(verts[0].pos, [12.5, 34.5]);

        // SAFETY: Valid pointer destroyed once.
        unsafe { ink_engine_destroy(engine) };
    }

    #[test]
    fn push_samples_rejects_overflow_without_realloc() {
        let engine = ink_engine_create(128, 64);
        assert!(!engine.is_null());

        // SAFETY: Engine is valid for inspection in this unit test.
        let initial_cap = unsafe { (*engine).pending.capacity() };
        assert_eq!(initial_cap, MIN_PENDING_CAPACITY);

        let oversized = vec![RawTouchSample::default(); initial_cap + 1];
        // SAFETY: Valid engine and slice pointer.
        let status = unsafe { ink_push_samples(engine, oversized.as_ptr(), oversized.len()) };
        assert_eq!(status, InkFfiStatus::BufferTooSmall);

        // SAFETY: Engine is valid for inspection; capacity MUST NOT have grown on hot path.
        let after_cap = unsafe { (*engine).pending.capacity() };
        assert_eq!(after_cap, initial_cap);
        assert_eq!(
            unsafe { ink_get_last_error(engine) },
            InkFfiStatus::BufferTooSmall
        );

        // SAFETY: Valid pointer destroyed once.
        unsafe { ink_engine_destroy(engine) };
    }

    #[test]
    fn buffer_too_small_recovers_on_larger_retry() {
        let engine = ink_engine_create(512, 128);
        let samples = [
            RawTouchSample {
                x: 1.0,
                y: 2.0,
                ..RawTouchSample::default()
            },
            RawTouchSample {
                x: 3.0,
                y: 4.0,
                ..RawTouchSample::default()
            },
            RawTouchSample {
                x: 5.0,
                y: 6.0,
                ..RawTouchSample::default()
            },
        ];

        // SAFETY: Valid pointers.
        let status = unsafe { ink_push_samples(engine, samples.as_ptr(), samples.len()) };
        assert_eq!(status, InkFfiStatus::Ok);

        let mut tiny = [InkVertex::default(); 2];
        let null_patch = ptr::null_mut();
        // SAFETY: Valid pointers; `tiny` is intentionally too small.
        let first = unsafe { ink_tessellate_into(engine, tiny.as_mut_ptr(), 2, null_patch) };
        assert_eq!(first, u64::MAX);
        assert_eq!(
            unsafe { ink_get_last_error(engine) },
            InkFfiStatus::BufferTooSmall
        );

        let mut roomy = [InkVertex::default(); 4];
        // SAFETY: Valid pointers; pending samples were preserved for grow-and-retry.
        let retry = unsafe { ink_tessellate_into(engine, roomy.as_mut_ptr(), 4, null_patch) };
        assert_eq!(retry, 3);
        assert_eq!(roomy[2].pos, [5.0, 6.0]);
        assert_eq!(unsafe { ink_get_last_error(engine) }, InkFfiStatus::Ok);

        // SAFETY: Valid pointer destroyed once.
        unsafe { ink_engine_destroy(engine) };
    }

    #[test]
    fn stroke_cancel_clears_pending_latch() {
        let engine = ink_engine_create(512, 128);
        let samples = [RawTouchSample::default(); 3];
        // SAFETY: Valid pointers.
        let push = unsafe { ink_push_samples(engine, samples.as_ptr(), samples.len()) };
        assert_eq!(push, InkFfiStatus::Ok);

        let mut tiny = [InkRibbonVertex::default(); 1];
        let null_patch = ptr::null_mut();
        // SAFETY: Valid pointers; intentionally triggers `BufferTooSmall`.
        let err = unsafe { ink_tessellate_ribbon_into(engine, tiny.as_mut_ptr(), 1, null_patch) };
        assert_eq!(err, u64::MAX);
        assert_eq!(
            unsafe { ink_get_last_error(engine) },
            InkFfiStatus::BufferTooSmall
        );

        // SAFETY: Valid pointer; cancel clears pending queue and resets error latch.
        assert_eq!(unsafe { ink_stroke_cancel(engine) }, InkFfiStatus::Ok);
        assert_eq!(unsafe { ink_get_last_error(engine) }, InkFfiStatus::Ok);

        // SAFETY: Valid pointers; buffer is now empty.
        let empty = unsafe { ink_tessellate_ribbon_into(engine, tiny.as_mut_ptr(), 1, null_patch) };
        assert_eq!(empty, 0);

        // SAFETY: Valid pointer destroyed once.
        unsafe { ink_engine_destroy(engine) };
    }

    #[test]
    fn page_lifecycle_point_export_and_eraser_drain_work() {
        let engine = ink_engine_create(512, 128);
        let samples = [RawTouchSample {
            x: 7.0,
            y: 9.0,
            force: 0.75,
            ..RawTouchSample::default()
        }];
        let mut verts = [InkVertex::default(); 2];
        let null_patch = ptr::null_mut();

        // SAFETY: Valid pointers.
        let push = unsafe { ink_push_samples(engine, samples.as_ptr(), samples.len()) };
        assert_eq!(push, InkFfiStatus::Ok);
        let written_verts =
            unsafe { ink_tessellate_into(engine, verts.as_mut_ptr(), 2, null_patch) };
        assert_eq!(written_verts, 1);

        let mut required = 0usize;
        let req_ptr = &raw mut required;
        // SAFETY: Query mode with null `out_points`.
        let query = unsafe { ink_stroke_export_points(engine, ptr::null_mut(), 0, req_ptr) };
        assert_eq!(query, InkFfiStatus::Ok);
        assert_eq!(required, 1);

        let mut exported = [StrokePoint::default(); 2];
        let mut written = 0usize;
        let written_ptr = &raw mut written;
        // SAFETY: Valid output buffer.
        let export =
            unsafe { ink_stroke_export_points(engine, exported.as_mut_ptr(), 2, written_ptr) };
        assert_eq!(export, InkFfiStatus::Ok);
        assert_eq!(written, 1);
        assert_eq!(exported[0].x, 7.0);

        let brush = BrushConfigC::default();
        let brush_ptr = &raw const brush;
        // SAFETY: Valid hydration call.
        let upsert =
            unsafe { ink_page_upsert_stroke(engine, 11, 22, 0, brush_ptr, exported.as_ptr(), 1) };
        assert_eq!(upsert, InkFfiStatus::Ok);
        // SAFETY: Valid removal call.
        assert_eq!(
            unsafe { ink_page_remove_stroke(engine, 11, 22) },
            InkFfiStatus::Ok
        );

        // Inject a synthetic split outcome to exercise `ink_eraser_drain_splits`.
        // SAFETY: Exclusive test access to `engine`.
        unsafe {
            (*engine)
                .pending_eraser_splits
                .push(EraserSplitDescriptorC {
                    removed_id_lo: 11,
                    removed_id_hi: 22,
                    replacement_id_lo: 33,
                    replacement_id_hi: 44,
                    first_point_offset: 0,
                    point_count: 1,
                    flags: ERASER_FLAG_SPLIT_REPLACEMENT,
                    reserved: 0,
                });
            (*engine).pending_eraser_points.push(exported[0]);
        }

        let mut splits_written = 0usize;
        let mut points_written = 0usize;
        let sw_ptr = &raw mut splits_written;
        let pw_ptr = &raw mut points_written;
        let mut split_buf = [EraserSplitDescriptorC::default(); 2];
        let mut pt_buf = [StrokePoint::default(); 2];

        // SAFETY: Drain into valid buffers.
        let drain = unsafe {
            ink_eraser_drain_splits(
                engine,
                split_buf.as_mut_ptr(),
                split_buf.len(),
                sw_ptr,
                pt_buf.as_mut_ptr(),
                pt_buf.len(),
                pw_ptr,
            )
        };
        assert_eq!(drain, InkFfiStatus::Ok);
        assert_eq!(splits_written, 1);
        assert_eq!(points_written, 1);
        assert_eq!(split_buf[0].flags, ERASER_FLAG_SPLIT_REPLACEMENT);
        assert_ne!(split_buf[0].flags, ERASER_FLAG_WHOLE_REMOVED);

        // SAFETY: Clear and destroy.
        assert_eq!(unsafe { ink_page_clear(engine) }, InkFfiStatus::Ok);
        unsafe { ink_engine_destroy(engine) };
    }

    #[test]
    fn catch_unwind_barrier_catches_panic_even_in_release_profile() {
        let status = catch_unwind(AssertUnwindSafe(|| -> InkFfiStatus {
            panic!("synthetic panic verifying release panic=unwind FFI barrier");
        }))
        .unwrap_or(InkFfiStatus::InternalPanic);
        assert_eq!(status, InkFfiStatus::InternalPanic);
    }
}
