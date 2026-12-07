//! Zero-copy `extern "C"` hot-path FFI bridge for `Swift 6` / `Metal 3` (`iPadOS`) & Android JNI.
//!
//! Owned by Dev A (Imran). See `docs/CONTRACTS.md` & `docs/specs/03_rust_c_abi_and_metal3_renderer.md`.
//! STRICT INVARIANT: Never allocate on the 240 Hz hot path and never let a panic unwind across C-ABI.

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used)
)]

use core::cell::Cell;
use core::mem::{size_of, MaybeUninit};
use core::slice;
use std::alloc::{alloc, dealloc, Layout};
use std::panic::{catch_unwind, AssertUnwindSafe};

use ink_contracts::{
    BrushConfigC, EraserSplitDescriptorC, InkFfiStatus, InkRibbonVertex, InkVertex, RawTouchSample,
    StampInstance, StrokePatchHeader, StrokePoint, ABI_VERSION,
};
use ink_math::{passthrough_tessellate, passthrough_tessellate_ribbon};

const MIN_PENDING_CAPACITY: usize = 256;
const DEFAULT_SPLIT_CAPACITY: usize = 64;
const DEFAULT_HYDRATED_STROKES_CAPACITY: usize = 1024;
const TESSELLATE_CHUNK_LEN: usize = 32;
const RIBBON_CHUNK_LEN: usize = 64;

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

/// Opaque engine handle owned by the native host shell (`Swift` / `Kotlin`).
#[derive(Debug)]
pub struct InkEngine {
    pending: Vec<RawTouchSample>,
    active_stroke: Option<(u64, u64)>,
    live_points: Vec<StrokePoint>,
    last_sample_timestamp: Option<f64>,
    last_finished_points: Vec<StrokePoint>,
    pending_eraser_splits: Vec<EraserSplitDescriptorC>,
    pending_eraser_points: Vec<StrokePoint>,
    hydrated_strokes: Vec<(u64, u64)>,
    max_pending_capacity: usize,
    max_vertex_capacity: usize,
    max_stamp_capacity: usize,
    last_error: Cell<InkFfiStatus>,
}

const _: () = assert!(size_of::<InkEngine>() > 0);

#[inline]
fn validate_handle_ptr(ptr: *const InkEngine) -> Result<(), InkFfiStatus> {
    if ptr.is_null() {
        return Err(InkFfiStatus::NullPointer);
    }
    if (ptr as usize) == usize::MAX || !ptr.is_aligned() {
        return Err(InkFfiStatus::InvalidHandle);
    }
    Ok(())
}

#[inline]
fn valid_buffer_len<T>(cap: usize) -> bool {
    cap.checked_mul(size_of::<T>())
        .is_some_and(|bytes| isize::try_from(bytes).is_ok())
}

#[inline]
fn is_valid_touch_sample(sample: &RawTouchSample) -> bool {
    sample.x.is_finite()
        && sample.y.is_finite()
        && sample.force.is_finite()
        && sample.altitude.is_finite()
        && sample.azimuth.is_finite()
        && sample.roll_angle.is_finite()
        && sample.timestamp_sec.is_finite()
        && sample.zoom_scale.is_finite()
        && sample.zoom_scale > 0.0
}

#[inline]
fn is_valid_stroke_point(point: &StrokePoint) -> bool {
    point.x.is_finite() && point.y.is_finite() && point.width.is_finite() && point.force.is_finite()
}

/// Writes `src` into potentially uninitialized destination buffer `dst` without creating `&mut [T]`.
///
/// # Safety
/// When `!src.is_empty()`, `dst` must be non-null, aligned for `T`, non-overlapping with `src`,
/// and valid for writes of at least `src.len()` elements with byte length `<= isize::MAX`.
unsafe fn write_slice_uninit<T: Copy>(dst: *mut T, src: &[T]) -> usize {
    if src.is_empty() {
        return 0;
    }
    // SAFETY: Caller verified `dst` is non-null, aligned for `T`, non-overlapping with `src`,
    // and valid for writes of `src.len()` elements (`src.len() * size_of::<T>() <= isize::MAX`).
    let dst_uninit = unsafe { slice::from_raw_parts_mut(dst.cast::<MaybeUninit<T>>(), src.len()) };
    let mut written = 0usize;
    for (dst_slot, src_item) in dst_uninit.iter_mut().zip(src.iter()) {
        dst_slot.write(*src_item);
        written = written.saturating_add(1);
    }
    written
}

/// Executes a fallible FFI closure on a live mutable engine handle, consistently latching
/// `engine.last_error` on every outcome (including caught panics -> `InternalPanic`).
unsafe fn with_engine_status<F>(eng: *mut InkEngine, f: F) -> InkFfiStatus
where
    F: FnOnce(&mut InkEngine) -> InkFfiStatus,
{
    if let Err(status) = validate_handle_ptr(eng) {
        return status;
    }

    if let Ok(status) = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `eng` is non-null, aligned, and exclusively borrowed per C-ABI contract.
        let engine = unsafe { &mut *eng };
        let status = f(engine);
        engine.set_last_error(status);
        status
    })) {
        status
    } else {
        // SAFETY: `eng` was validated non-null and aligned before entering `catch_unwind`.
        unsafe {
            (*eng).set_last_error(InkFfiStatus::InternalPanic);
        }
        InkFfiStatus::InternalPanic
    }
}

/// Executes a fallible FFI closure on a live shared engine handle (`*const InkEngine`),
/// consistently latching `engine.last_error` via `Cell` on every outcome (including panics).
unsafe fn with_engine_const_status<F>(eng: *const InkEngine, f: F) -> InkFfiStatus
where
    F: FnOnce(&InkEngine) -> InkFfiStatus,
{
    if let Err(status) = validate_handle_ptr(eng) {
        return status;
    }

    if let Ok(status) = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `eng` is non-null, aligned, and serialized per handle by C-ABI contract.
        let engine = unsafe { &*eng };
        let status = f(engine);
        engine.set_last_error(status);
        status
    })) {
        status
    } else {
        // SAFETY: `eng` was validated non-null and aligned before entering `catch_unwind`.
        unsafe {
            (*eng).set_last_error(InkFfiStatus::InternalPanic);
        }
        InkFfiStatus::InternalPanic
    }
}

/// Executes a bit-packed `u64` FFI closure on a live mutable engine handle, returning `u64::MAX`
/// on any `Err(status)` or caught panic and consistently latching `engine.last_error`.
unsafe fn with_engine_packed<F>(eng: *mut InkEngine, f: F) -> u64
where
    F: FnOnce(&mut InkEngine) -> Result<u64, InkFfiStatus>,
{
    if validate_handle_ptr(eng).is_err() {
        return u64::MAX;
    }

    if let Ok(packed) = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `eng` is non-null, aligned, and exclusively borrowed per C-ABI contract.
        let engine = unsafe { &mut *eng };
        match f(engine) {
            Ok(packed) => {
                engine.set_last_error(InkFfiStatus::Ok);
                packed
            }
            Err(status) => {
                engine.set_last_error(status);
                u64::MAX
            }
        }
    })) {
        packed
    } else {
        // SAFETY: `eng` was validated non-null and aligned before entering `catch_unwind`.
        unsafe {
            (*eng).set_last_error(InkFfiStatus::InternalPanic);
        }
        u64::MAX
    }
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
        Some(Self {
            pending: preallocate(max_pending_capacity)?,
            active_stroke: None,
            live_points: preallocate(max_pending_capacity)?,
            last_sample_timestamp: None,
            last_finished_points: preallocate(max_pending_capacity)?,
            pending_eraser_splits: preallocate(DEFAULT_SPLIT_CAPACITY)?,
            pending_eraser_points: preallocate(max_pending_capacity)?,
            hydrated_strokes: preallocate(DEFAULT_HYDRATED_STROKES_CAPACITY)?,
            max_pending_capacity,
            max_vertex_capacity,
            max_stamp_capacity,
            last_error: Cell::new(InkFfiStatus::Ok),
        })
    }

    #[inline]
    fn set_last_error(&self, status: InkFfiStatus) {
        self.last_error.set(status);
    }

    fn snapshot_pending_to_live_points(&mut self) {
        let remaining = self
            .max_pending_capacity
            .saturating_sub(self.live_points.len());
        for sample in self.pending.iter().take(remaining) {
            let dt_us = self.last_sample_timestamp.map_or(0.0, |prev| {
                ((sample.timestamp_sec - prev) * 1_000_000.0).max(0.0)
            });
            self.last_sample_timestamp = Some(sample.timestamp_sec);
            self.live_points.push(StrokePoint {
                x: sample.x,
                y: sample.y,
                width: 2.0,
                force: sample.force,
                tilt_packed: 0,
                dt_micros: dt_us.round() as u32,
            });
        }
    }

    /// Writes pending vertices into potentially uninitialized `out_verts` via `MaybeUninit`,
    /// validating stroke state, buffer capacity, and `u32` ABI bounds BEFORE writing any output.
    ///
    /// # Safety
    /// `out_verts` must be non-null, aligned for `InkVertex`, non-overlapping with engine buffers,
    /// and valid for writes of `out_cap` elements (`out_cap * size_of::<InkVertex>() <= isize::MAX`).
    /// When non-null, `out_patch` must be aligned and valid for a `StrokePatchHeader` write.
    unsafe fn flush_pending_vertices(
        &mut self,
        out_verts: *mut InkVertex,
        out_cap: usize,
        out_patch: *mut StrokePatchHeader,
    ) -> Result<u32, InkFfiStatus> {
        let Some((stroke_id_lo, stroke_id_hi)) = self.active_stroke else {
            return Err(InkFfiStatus::StrokeNotActive);
        };
        let required = self.pending.len();
        if required > out_cap {
            return Err(InkFfiStatus::BufferTooSmall);
        }
        let _expected_u32 = u32::try_from(required).map_err(|_| InkFfiStatus::InvalidArgument)?;

        let mut written = 0usize;
        if required > 0 {
            // SAFETY: Caller verified `out_verts` is non-null, aligned, non-overlapping, and
            // valid for `out_cap >= required` writes within `isize::MAX` bytes.
            // `MaybeUninit<InkVertex>` allows writing into uninitialized caller-owned buffers.
            let dst_uninit = unsafe {
                slice::from_raw_parts_mut(out_verts.cast::<MaybeUninit<InkVertex>>(), required)
            };
            let mut staging = [InkVertex::default(); TESSELLATE_CHUNK_LEN];
            let mut dst_iter = dst_uninit.iter_mut();
            for sample_chunk in self.pending.chunks(staging.len()) {
                let chunk_written = passthrough_tessellate(sample_chunk, &mut staging);
                for (dst_slot, vertex) in dst_iter.by_ref().zip(staging.iter().take(chunk_written))
                {
                    dst_slot.write(*vertex);
                    written = written.saturating_add(1);
                }
            }
        }

        let written_u32 = u32::try_from(written).map_err(|_| InkFfiStatus::InvalidArgument)?;
        self.snapshot_pending_to_live_points();
        self.pending.clear();
        if !out_patch.is_null() {
            // SAFETY: Caller verified `out_patch` is aligned and writable; `ptr::write` does not
            // read prior uninitialized contents.
            unsafe {
                out_patch.write(StrokePatchHeader {
                    stroke_id_lo,
                    stroke_id_hi,
                    first_vertex_offset: 0,
                    vertex_count: written_u32,
                    ..StrokePatchHeader::default()
                });
            }
        }
        Ok(written_u32)
    }

    /// Writes pending lightweight ribbon vertices into potentially uninitialized `out_verts` via
    /// `MaybeUninit`, validating stroke state, buffer capacity, and `u32` ABI bounds BEFORE writing.
    ///
    /// # Safety
    /// `out_verts` must be non-null, aligned for `InkRibbonVertex`, non-overlapping with engine
    /// buffers, and valid for writes of `out_cap` elements
    /// (`out_cap * size_of::<InkRibbonVertex>() <= isize::MAX`).
    /// When non-null, `out_patch` must be aligned and valid for a `StrokePatchHeader` write.
    unsafe fn flush_pending_ribbon_vertices(
        &mut self,
        out_verts: *mut InkRibbonVertex,
        out_cap: usize,
        out_patch: *mut StrokePatchHeader,
    ) -> Result<u32, InkFfiStatus> {
        let Some((stroke_id_lo, stroke_id_hi)) = self.active_stroke else {
            return Err(InkFfiStatus::StrokeNotActive);
        };
        let required = self.pending.len();
        if required > out_cap {
            return Err(InkFfiStatus::BufferTooSmall);
        }
        let _expected_u32 = u32::try_from(required).map_err(|_| InkFfiStatus::InvalidArgument)?;

        let mut written = 0usize;
        if required > 0 {
            // SAFETY: Caller verified `out_verts` is non-null, aligned, non-overlapping, and
            // valid for `out_cap >= required` writes within `isize::MAX` bytes.
            // `MaybeUninit<InkRibbonVertex>` allows writing into uninitialized caller-owned buffers.
            let dst_uninit = unsafe {
                slice::from_raw_parts_mut(
                    out_verts.cast::<MaybeUninit<InkRibbonVertex>>(),
                    required,
                )
            };
            let mut staging = [InkRibbonVertex::default(); RIBBON_CHUNK_LEN];
            let mut dst_iter = dst_uninit.iter_mut();
            for sample_chunk in self.pending.chunks(staging.len()) {
                let chunk_written = passthrough_tessellate_ribbon(sample_chunk, &mut staging);
                for (dst_slot, vertex) in dst_iter.by_ref().zip(staging.iter().take(chunk_written))
                {
                    dst_slot.write(*vertex);
                    written = written.saturating_add(1);
                }
            }
        }

        let written_u32 = u32::try_from(written).map_err(|_| InkFfiStatus::InvalidArgument)?;
        self.snapshot_pending_to_live_points();
        self.pending.clear();
        if !out_patch.is_null() {
            // SAFETY: Caller verified `out_patch` is aligned and writable; `ptr::write` does not
            // read prior uninitialized contents.
            unsafe {
                out_patch.write(StrokePatchHeader {
                    stroke_id_lo,
                    stroke_id_hi,
                    first_vertex_offset: 0,
                    vertex_count: written_u32,
                    ..StrokePatchHeader::default()
                });
            }
        }
        Ok(written_u32)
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
/// Returns [`InkFfiStatus::InvalidArgument`] if a stroke is already active.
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
        if brush.is_null() {
            return InkFfiStatus::NullPointer;
        }
        if !brush.is_aligned() {
            return InkFfiStatus::InvalidArgument;
        }
        // SAFETY: `brush` is non-null, aligned, and valid for reads per caller contract.
        let _brush = unsafe { &*brush };
        let _ = layer_id;

        if engine.active_stroke.is_some() || !engine.pending.is_empty() {
            return InkFfiStatus::InvalidArgument;
        }

        engine.live_points.clear();
        engine.last_sample_timestamp = None;
        engine.active_stroke = Some((stroke_id_lo, stroke_id_hi));
        InkFfiStatus::Ok
    };
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe { with_engine_status(eng, op) }
}

/// Pushes a 240 Hz `coalescedTouches` batch into the pre-allocated fixed-capacity scratch buffer
/// without heap growth.
///
/// Requires an active stroke started with [`ink_stroke_begin`]; otherwise returns
/// [`InkFfiStatus::StrokeNotActive`]. Atomically validates finiteness of all float fields
/// (`x`, `y`, `force`, `altitude`, `azimuth`, `roll_angle`, `zoom_scale`, `timestamp_sec`),
/// `zoom_scale > 0.0`, and monotonic bounded timestamp deltas before pushing ANY sample from
/// the batch (rejecting invalid batches with [`InkFfiStatus::InvalidArgument`] and adding 0
/// samples). Returns [`InkFfiStatus::BufferTooSmall`] without reallocating if accumulated +
/// pending + `sample_count` would exceed the pre-allocated capacity.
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
    let op = |engine: &mut InkEngine| {
        if sample_count > 0 {
            if samples.is_null() {
                return InkFfiStatus::NullPointer;
            }
            if !samples.is_aligned() || !valid_buffer_len::<RawTouchSample>(sample_count) {
                return InkFfiStatus::InvalidArgument;
            }
        }
        if engine.active_stroke.is_none() {
            return InkFfiStatus::StrokeNotActive;
        }
        if engine
            .live_points
            .len()
            .saturating_add(engine.pending.len())
            .saturating_add(sample_count)
            > engine.max_pending_capacity
        {
            return InkFfiStatus::BufferTooSmall;
        }
        if sample_count > 0 {
            // SAFETY: `samples` is non-null, aligned, within `isize::MAX` bytes, and valid for
            // `sample_count` reads per caller contract.
            let batch = unsafe { slice::from_raw_parts(samples, sample_count) };
            let mut prev = engine
                .pending
                .last()
                .map(|sample| sample.timestamp_sec)
                .or(engine.last_sample_timestamp);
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
            engine.pending.extend_from_slice(batch);
        }
        InkFfiStatus::Ok
    };
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe { with_engine_status(eng, op) }
}

/// Cancels any active stroke, clearing pending and live hot-path buffers and timestamp state
/// while preserving the previously committed stroke in [`ink_stroke_export_points`].
///
/// # Safety
/// `eng` must be a valid non-null pointer from [`ink_engine_create`].
#[no_mangle]
pub unsafe extern "C" fn ink_stroke_cancel(eng: *mut InkEngine) -> InkFfiStatus {
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe {
        with_engine_status(eng, |engine| {
            engine.pending.clear();
            engine.live_points.clear();
            engine.active_stroke = None;
            engine.last_sample_timestamp = None;
            InkFfiStatus::Ok
        })
    }
}

/// Writes full 56-byte [`InkVertex`] output directly into a `Swift` `.storageModeShared`
/// `MTLBuffer`. Returns bit-packed `(first_offset << 32) | written_count`, or `u64::MAX` on error.
///
/// Requires an active stroke started with [`ink_stroke_begin`]; otherwise records
/// [`InkFfiStatus::StrokeNotActive`] and returns `u64::MAX`. On [`InkFfiStatus::BufferTooSmall`],
/// pending samples are preserved so the caller can grow the output buffer and retry (or call
/// [`ink_stroke_cancel`] to discard). `out_verts` and `out_patch` may be uninitialized writable
/// memory; only `0..written` elements are written.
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
        if out_verts.is_null() {
            return Err(InkFfiStatus::NullPointer);
        }
        if !out_verts.is_aligned() || !valid_buffer_len::<InkVertex>(out_cap) {
            return Err(InkFfiStatus::InvalidArgument);
        }
        if !out_patch.is_null() && !out_patch.is_aligned() {
            return Err(InkFfiStatus::InvalidArgument);
        }
        // SAFETY: Pointers validated above; caller guarantees buffer lifetimes & non-aliasing.
        let written = unsafe { engine.flush_pending_vertices(out_verts, out_cap, out_patch)? };
        Ok(u64::from(written))
    };
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe { with_engine_packed(eng, op) }
}

/// Writes lightweight 24-byte [`InkRibbonVertex`] output directly into a shared `MTLBuffer`.
/// Returns bit-packed `(first_offset << 32) | written_count`, or `u64::MAX` on error.
///
/// Requires an active stroke started with [`ink_stroke_begin`]; otherwise records
/// [`InkFfiStatus::StrokeNotActive`] and returns `u64::MAX`. `out_verts` and `out_patch` may be
/// uninitialized writable memory; only `0..written` elements are written.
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
        if out_verts.is_null() {
            return Err(InkFfiStatus::NullPointer);
        }
        if !out_verts.is_aligned() || !valid_buffer_len::<InkRibbonVertex>(out_cap) {
            return Err(InkFfiStatus::InvalidArgument);
        }
        if !out_patch.is_null() && !out_patch.is_aligned() {
            return Err(InkFfiStatus::InvalidArgument);
        }
        // SAFETY: Pointers validated above; caller guarantees buffer lifetimes & non-aliasing.
        let written =
            unsafe { engine.flush_pending_ribbon_vertices(out_verts, out_cap, out_patch)? };
        Ok(u64::from(written))
    };
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe { with_engine_packed(eng, op) }
}

/// Flushes any remaining pending vertices and atomically commits the active stroke into the
/// export buffer read by [`ink_stroke_export_points`].
///
/// On [`InkFfiStatus::BufferTooSmall`], the active stroke and pending samples are preserved so the
/// caller can grow `out_verts` and retry cleanly. Output pointers may be uninitialized writable
/// memory.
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
        if out_verts.is_null() {
            return InkFfiStatus::NullPointer;
        }
        if !out_verts.is_aligned() || !valid_buffer_len::<InkVertex>(out_cap) {
            return InkFfiStatus::InvalidArgument;
        }
        if !out_patch.is_null() && !out_patch.is_aligned() {
            return InkFfiStatus::InvalidArgument;
        }
        // SAFETY: Pointers validated above; caller guarantees buffer lifetimes & non-aliasing.
        if let Err(status) = unsafe { engine.flush_pending_vertices(out_verts, out_cap, out_patch) }
        {
            return status;
        }

        core::mem::swap(&mut engine.live_points, &mut engine.last_finished_points);
        engine.live_points.clear();
        engine.active_stroke = None;
        engine.last_sample_timestamp = None;
        if !out_gesture_kind.is_null() {
            // SAFETY: Caller guarantees `out_gesture_kind` is writable when non-null.
            unsafe {
                out_gesture_kind.write(0);
            }
        }
        InkFfiStatus::Ok
    };
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe { with_engine_status(eng, op) }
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
        if out_written.is_null() {
            return InkFfiStatus::NullPointer;
        }
        if !out_written.is_aligned() {
            return InkFfiStatus::InvalidArgument;
        }
        let required = engine.last_finished_points.len();
        if out_points.is_null() {
            // SAFETY: `out_written` is non-null, aligned, and writable per caller contract.
            unsafe {
                out_written.write(required);
            }
            return InkFfiStatus::Ok;
        }
        if !out_points.is_aligned() || !valid_buffer_len::<StrokePoint>(out_cap) {
            return InkFfiStatus::InvalidArgument;
        }
        if out_cap < required {
            // SAFETY: `out_written` is non-null, aligned, and writable per caller contract.
            unsafe {
                out_written.write(required);
            }
            return InkFfiStatus::BufferTooSmall;
        }
        // SAFETY: `out_points` is non-null, aligned, non-overlapping, and valid for `out_cap >= required`.
        let written = unsafe { write_slice_uninit(out_points, &engine.last_finished_points) };
        // SAFETY: `out_written` is non-null, aligned, and writable per caller contract.
        unsafe {
            out_written.write(written);
        }
        InkFfiStatus::Ok
    };
    // SAFETY: Caller guarantees `eng` is valid and serialized for this call.
    unsafe { with_engine_const_status(eng, op) }
}

/// Clears all active page strokes, R*-Tree spatial index entries, and queued eraser splits.
///
/// # Safety
/// `eng` must be a valid non-null pointer from [`ink_engine_create`].
#[no_mangle]
pub unsafe extern "C" fn ink_page_clear(eng: *mut InkEngine) -> InkFfiStatus {
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe {
        with_engine_status(eng, |engine| {
            engine.pending.clear();
            engine.active_stroke = None;
            engine.live_points.clear();
            engine.last_sample_timestamp = None;
            engine.last_finished_points.clear();
            engine.pending_eraser_splits.clear();
            engine.pending_eraser_points.clear();
            engine.hydrated_strokes.clear();
            InkFfiStatus::Ok
        })
    }
}

/// Hydrates or updates a persisted stroke in the engine's active page spatial index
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
        if brush.is_null() || (point_count > 0 && points.is_null()) {
            return InkFfiStatus::NullPointer;
        }
        if !brush.is_aligned() {
            return InkFfiStatus::InvalidArgument;
        }
        if point_count > 0
            && (!points.is_aligned() || !valid_buffer_len::<StrokePoint>(point_count))
        {
            return InkFfiStatus::InvalidArgument;
        }
        // SAFETY: `brush` is non-null, aligned, and valid for reads per caller contract.
        let _brush = unsafe { &*brush };
        let _ = layer_id;
        if point_count > 0 {
            // SAFETY: `points` is non-null, aligned, within `isize::MAX` bytes, and valid for reads.
            let pts = unsafe { slice::from_raw_parts(points, point_count) };
            for point in pts {
                if !is_valid_stroke_point(point) {
                    return InkFfiStatus::InvalidArgument;
                }
            }
        }
        let key = (stroke_id_lo, stroke_id_hi);
        if !engine.hydrated_strokes.contains(&key) {
            if engine.hydrated_strokes.len() == engine.hydrated_strokes.capacity() {
                return InkFfiStatus::OutOfMemory;
            }
            engine.hydrated_strokes.push(key);
        }
        InkFfiStatus::Ok
    };
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe { with_engine_status(eng, op) }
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
    // SAFETY: Caller guarantees `eng` is valid and exclusively owned for this serialized call.
    unsafe {
        with_engine_status(eng, |engine| {
            let key = (stroke_id_lo, stroke_id_hi);
            engine.hydrated_strokes.retain(|item| *item != key);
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
        if out_splits_written.is_null() || out_points_written.is_null() {
            return InkFfiStatus::NullPointer;
        }
        if !out_splits_written.is_aligned() || !out_points_written.is_aligned() {
            return InkFfiStatus::InvalidArgument;
        }

        let req_splits = engine.pending_eraser_splits.len();
        let req_points = engine.pending_eraser_points.len();

        if out_splits.is_null() || out_points.is_null() {
            // SAFETY: Output count pointers are non-null, aligned, and writable.
            unsafe {
                out_splits_written.write(req_splits);
                out_points_written.write(req_points);
            }
            return InkFfiStatus::Ok;
        }

        if !out_splits.is_aligned()
            || !valid_buffer_len::<EraserSplitDescriptorC>(out_split_cap)
            || !out_points.is_aligned()
            || !valid_buffer_len::<StrokePoint>(out_point_cap)
        {
            return InkFfiStatus::InvalidArgument;
        }

        if out_split_cap < req_splits || out_point_cap < req_points {
            // SAFETY: Output count pointers are non-null, aligned, and writable.
            unsafe {
                out_splits_written.write(req_splits);
                out_points_written.write(req_points);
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
            out_splits_written.write(splits_written);
            out_points_written.write(points_written);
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

    use ink_contracts::{ERASER_FLAG_SPLIT_REPLACEMENT, ERASER_FLAG_WHOLE_REMOVED};

    use super::*;

    fn sample(x: f32, y: f32, timestamp_sec: f64) -> RawTouchSample {
        RawTouchSample {
            x,
            y,
            force: 0.5,
            timestamp_sec,
            zoom_scale: 1.0,
            ..RawTouchSample::default()
        }
    }

    #[test]
    fn abi_roundtrip_writes_vertices_without_copy() {
        assert_eq!(ink_core_abi_version(), ABI_VERSION);
        let engine = ink_engine_create(4096, 1024);
        assert!(!engine.is_null());

        let brush = BrushConfigC::default();
        let samples = [sample(12.5, 34.5, 0.004)];
        let mut verts = [InkVertex::default(); 4];
        let mut patch = StrokePatchHeader::default();

        // SAFETY: Valid engine pointer and stack buffers.
        assert_eq!(
            unsafe { ink_stroke_begin(engine, 10, 20, 0, &raw const brush) },
            InkFfiStatus::Ok
        );
        let status = unsafe { ink_push_samples(engine, samples.as_ptr(), samples.len()) };
        assert_eq!(status, InkFfiStatus::Ok);

        let patch_ptr = &raw mut patch;

        // SAFETY: Valid engine pointer and stack buffers.
        let packed =
            unsafe { ink_tessellate_into(engine, verts.as_mut_ptr(), verts.len(), patch_ptr) };
        assert_eq!(packed & 0xFFFF_FFFF, 1);
        assert_eq!(patch.stroke_id_lo, 10);
        assert_eq!(patch.stroke_id_hi, 20);
        assert_eq!(patch.vertex_count, 1);
        assert_eq!(verts[0].pos, [12.5, 34.5]);

        // SAFETY: Valid pointer destroyed once.
        unsafe { ink_engine_destroy(engine) };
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
        assert_eq!(
            unsafe { ink_stroke_begin(engine, 1, 2, 0, &raw const brush) },
            InkFfiStatus::Ok
        );

        let oversized = vec![sample(1.0, 1.0, 0.004); initial_cap + 1];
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
        let brush = BrushConfigC::default();
        let samples = [
            sample(1.0, 2.0, 0.004),
            sample(3.0, 4.0, 0.008),
            sample(5.0, 6.0, 0.012),
        ];

        // SAFETY: Valid pointers.
        assert_eq!(
            unsafe { ink_stroke_begin(engine, 7, 8, 0, &raw const brush) },
            InkFfiStatus::Ok
        );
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
    fn stroke_cancel_clears_pending_latch_and_allows_fresh_stroke_at_t0() {
        let engine = ink_engine_create(512, 128);
        let brush = BrushConfigC::default();
        let samples = [
            sample(10.0, 10.0, 5.0),
            sample(11.0, 11.0, 5.004),
            sample(12.0, 12.0, 5.008),
        ];

        // SAFETY: Valid pointers.
        assert_eq!(
            unsafe { ink_stroke_begin(engine, 1, 1, 0, &raw const brush) },
            InkFfiStatus::Ok
        );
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

        // SAFETY: Valid pointer; cancel clears active stroke, pending queue, and error latch.
        assert_eq!(unsafe { ink_stroke_cancel(engine) }, InkFfiStatus::Ok);
        assert_eq!(unsafe { ink_get_last_error(engine) }, InkFfiStatus::Ok);

        // SAFETY: No stroke is active after cancel.
        let inactive =
            unsafe { ink_tessellate_ribbon_into(engine, tiny.as_mut_ptr(), 1, null_patch) };
        assert_eq!(inactive, u64::MAX);
        assert_eq!(
            unsafe { ink_get_last_error(engine) },
            InkFfiStatus::StrokeNotActive
        );

        // Fresh stroke starting at `t = 0.0` succeeds cleanly (timestamp state was reset).
        let fresh = [sample(1.0, 2.0, 0.0), sample(3.0, 4.0, 0.004)];
        let mut verts = [InkVertex::default(); 4];
        let mut exported = [StrokePoint::default(); 4];
        let mut written = 0usize;
        // SAFETY: Valid engine and stack buffers.
        unsafe {
            assert_eq!(
                ink_stroke_begin(engine, 2, 2, 0, &raw const brush),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_push_samples(engine, fresh.as_ptr(), fresh.len()),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_stroke_end(engine, verts.as_mut_ptr(), 4, null_patch, ptr::null_mut()),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_stroke_export_points(engine, exported.as_mut_ptr(), 4, &raw mut written),
                InkFfiStatus::Ok
            );
            assert_eq!(written, 2);
            assert_eq!(exported[0].dt_micros, 0);
            assert_eq!(exported[1].dt_micros, 4000);
            ink_engine_destroy(engine);
        }
    }

    #[test]
    fn page_lifecycle_point_export_and_eraser_drain_work() {
        let engine = ink_engine_create(512, 128);
        let brush = BrushConfigC::default();
        let samples = [RawTouchSample {
            force: 0.75,
            ..sample(7.0, 9.0, 1.0)
        }];
        let mut verts = [InkVertex::default(); 2];
        let null_patch = ptr::null_mut();

        // SAFETY: Valid pointers.
        assert_eq!(
            unsafe { ink_stroke_begin(engine, 11, 22, 0, &raw const brush) },
            InkFfiStatus::Ok
        );
        let push = unsafe { ink_push_samples(engine, samples.as_ptr(), samples.len()) };
        assert_eq!(push, InkFfiStatus::Ok);
        let written_verts =
            unsafe { ink_tessellate_into(engine, verts.as_mut_ptr(), 2, null_patch) };
        assert_eq!(written_verts, 1);
        assert_eq!(
            unsafe { ink_stroke_end(engine, verts.as_mut_ptr(), 2, null_patch, ptr::null_mut()) },
            InkFfiStatus::Ok
        );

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
    fn multi_frame_accumulation_commit_retry_and_monotonic_timestamps() {
        let engine = ink_engine_create(256, 8);
        assert!(!engine.is_null());
        let brush = BrushConfigC::default();
        let mut verts = [InkVertex::default(); 4];
        let mut patch = StrokePatchHeader {
            stamp_count: 77,
            ..StrokePatchHeader::default()
        };
        let mut gesture_kind = 99u8;
        let samples =
            [1u32, 2, 3, 4].map(|i| sample(i as f32, (i * 2) as f32, f64::from(i) * 0.004));
        let backwards = [sample(99.0, 0.0, 0.001)];
        let mut exported = [StrokePoint::default(); 4];
        let mut count = 0usize;

        // SAFETY: Live engine, bounded disjoint arrays, and valid stack objects.
        unsafe {
            assert_eq!(
                ink_stroke_begin(engine, 1, 2, 0, &raw const brush),
                InkFfiStatus::Ok
            );
            // Duplicate begin while stroke is active is rejected.
            assert_eq!(
                ink_stroke_begin(engine, 9, 9, 0, &raw const brush),
                InkFfiStatus::InvalidArgument
            );
            // Frame 1: push 2 samples and tessellate.
            assert_eq!(
                ink_push_samples(engine, samples.as_ptr(), 2),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_tessellate_into(engine, verts.as_mut_ptr(), 4, &raw mut patch),
                2
            );
            assert_eq!(
                (patch.stamp_count, patch.stroke_id_lo, patch.stroke_id_hi),
                (0, 1, 2)
            );

            // Decreasing timestamp is rejected atomically without corrupting active stroke.
            assert_eq!(
                ink_push_samples(engine, backwards.as_ptr(), backwards.len()),
                InkFfiStatus::InvalidArgument
            );

            // Frame 2: push remaining 2 samples, trigger `BufferTooSmall` retry on `ink_stroke_end`.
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

            // Grow-and-retry succeeds and commits all 4 accumulated points with exact dt_micros.
            assert_eq!(
                ink_stroke_end(
                    engine,
                    verts.as_mut_ptr(),
                    4,
                    &raw mut patch,
                    &raw mut gesture_kind
                ),
                InkFfiStatus::Ok
            );
            assert_eq!(gesture_kind, 0);
            assert_eq!(patch.vertex_count, 2);

            // Starting and cancelling a subsequent stroke preserves the previously committed stroke.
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
                ink_stroke_export_points(engine, exported.as_mut_ptr(), 4, &raw mut count),
                InkFfiStatus::Ok
            );
            assert_eq!(count, 4);
            assert_eq!(exported.map(|pt| pt.dt_micros), [0, 4000, 4000, 4000]);
            assert_eq!(
                exported.map(|pt| pt.x.to_bits()),
                samples.map(|s| s.x.to_bits())
            );

            ink_engine_destroy(engine);
        }
        assert!(ink_engine_create(usize::MAX, 1).is_null());
    }

    #[test]
    fn inactive_stroke_returns_stroke_not_active_without_mutating_committed_export() {
        let engine = ink_engine_create(256, 8);
        assert!(!engine.is_null());
        let brush = BrushConfigC::default();
        let one = [sample(42.0, 24.0, 0.010)];
        let mut verts = [InkVertex::default(); 4];
        let mut ribbon = [InkRibbonVertex::default(); 4];
        let mut patch = StrokePatchHeader::default();

        // SAFETY: Valid engine and stack buffers.
        unsafe {
            // Before any `ink_stroke_begin`:
            assert_eq!(
                ink_push_samples(engine, one.as_ptr(), one.len()),
                InkFfiStatus::StrokeNotActive
            );
            assert_eq!(
                ink_tessellate_into(engine, verts.as_mut_ptr(), 4, &raw mut patch),
                u64::MAX
            );
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::StrokeNotActive);
            assert_eq!(
                ink_tessellate_ribbon_into(engine, ribbon.as_mut_ptr(), 4, &raw mut patch),
                u64::MAX
            );
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::StrokeNotActive);
            assert_eq!(
                ink_stroke_end(
                    engine,
                    verts.as_mut_ptr(),
                    4,
                    &raw mut patch,
                    ptr::null_mut()
                ),
                InkFfiStatus::StrokeNotActive
            );

            // Commit one stroke of 1 point:
            assert_eq!(
                ink_stroke_begin(engine, 5, 6, 0, &raw const brush),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_push_samples(engine, one.as_ptr(), one.len()),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_stroke_end(
                    engine,
                    verts.as_mut_ptr(),
                    4,
                    &raw mut patch,
                    ptr::null_mut()
                ),
                InkFfiStatus::Ok
            );

            // After `ink_stroke_end`: calls without a new `begin` return `StrokeNotActive`
            // and must NEVER append to or mutate `last_finished_points`.
            assert_eq!(
                ink_push_samples(engine, one.as_ptr(), one.len()),
                InkFfiStatus::StrokeNotActive
            );
            assert_eq!(
                ink_tessellate_into(engine, verts.as_mut_ptr(), 4, &raw mut patch),
                u64::MAX
            );
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::StrokeNotActive);
            assert_eq!(
                ink_tessellate_ribbon_into(engine, ribbon.as_mut_ptr(), 4, &raw mut patch),
                u64::MAX
            );
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::StrokeNotActive);

            let mut exported = [StrokePoint::default(); 2];
            let mut written = 0usize;
            assert_eq!(
                ink_stroke_export_points(engine, exported.as_mut_ptr(), 2, &raw mut written),
                InkFfiStatus::Ok
            );
            assert_eq!(written, 1);
            assert_eq!(exported[0].x, 42.0);

            ink_engine_destroy(engine);
        }
    }

    #[test]
    fn push_samples_atomically_rejects_non_finite_and_invalid_zoom_even_on_last_sample() {
        let engine = ink_engine_create(256, 8);
        assert!(!engine.is_null());
        let brush = BrushConfigC::default();

        // SAFETY: Valid engine and brush pointer.
        unsafe {
            assert_eq!(
                ink_stroke_begin(engine, 10, 20, 0, &raw const brush),
                InkFfiStatus::Ok
            );

            let invalid_tails = [
                RawTouchSample {
                    x: f32::NAN,
                    ..sample(3.0, 4.0, 0.012)
                },
                RawTouchSample {
                    y: f32::INFINITY,
                    ..sample(3.0, 4.0, 0.012)
                },
                RawTouchSample {
                    force: f32::NEG_INFINITY,
                    ..sample(3.0, 4.0, 0.012)
                },
                RawTouchSample {
                    altitude: f32::NAN,
                    ..sample(3.0, 4.0, 0.012)
                },
                RawTouchSample {
                    azimuth: f32::INFINITY,
                    ..sample(3.0, 4.0, 0.012)
                },
                RawTouchSample {
                    roll_angle: f32::NAN,
                    ..sample(3.0, 4.0, 0.012)
                },
                RawTouchSample {
                    zoom_scale: 0.0,
                    ..sample(3.0, 4.0, 0.012)
                },
                RawTouchSample {
                    zoom_scale: -2.0,
                    ..sample(3.0, 4.0, 0.012)
                },
                RawTouchSample {
                    zoom_scale: f32::NAN,
                    ..sample(3.0, 4.0, 0.012)
                },
                RawTouchSample {
                    timestamp_sec: f64::NAN,
                    ..sample(3.0, 4.0, 0.012)
                },
                RawTouchSample {
                    timestamp_sec: f64::INFINITY,
                    ..sample(3.0, 4.0, 0.012)
                },
            ];

            for bad_last in invalid_tails {
                let batch = [sample(1.0, 2.0, 0.004), sample(2.0, 3.0, 0.008), bad_last];
                assert_eq!(
                    ink_push_samples(engine, batch.as_ptr(), batch.len()),
                    InkFfiStatus::InvalidArgument
                );
                assert_eq!(ink_get_last_error(engine), InkFfiStatus::InvalidArgument);
                // Atomicity: ZERO samples from the failed batch were added.
                assert_eq!((*engine).pending.len(), 0);
            }

            // Confirm the active stroke is still clean and accepts a valid batch afterwards.
            let good = [sample(5.0, 6.0, 0.004)];
            assert_eq!(
                ink_push_samples(engine, good.as_ptr(), good.len()),
                InkFfiStatus::Ok
            );
            assert_eq!((*engine).pending.len(), 1);
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::Ok);

            ink_engine_destroy(engine);
        }
    }

    #[test]
    fn live_handle_errors_and_packed_paths_consistently_latch_last_error() {
        let engine = ink_engine_create(256, 8);
        assert!(!engine.is_null());
        let brush = BrushConfigC::default();
        let mut verts = [InkVertex::default(); 4];
        let mut ribbon = [InkRibbonVertex::default(); 4];

        // SAFETY: Valid handle; intentionally passes null/misaligned/oversized args to test latching.
        unsafe {
            // `push(NULL, 1)` on a live handle MUST latch `NullPointer`.
            assert_eq!(
                ink_push_samples(engine, ptr::null(), 1),
                InkFfiStatus::NullPointer
            );
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::NullPointer);

            // `ink_stroke_begin` with null brush latches `NullPointer`.
            assert_eq!(
                ink_stroke_begin(engine, 1, 2, 0, ptr::null()),
                InkFfiStatus::NullPointer
            );
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::NullPointer);

            // Start valid stroke, then test `u64::MAX` packed error latches.
            assert_eq!(
                ink_stroke_begin(engine, 1, 2, 0, &raw const brush),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_tessellate_into(engine, ptr::null_mut(), 4, ptr::null_mut()),
                u64::MAX
            );
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::NullPointer);

            assert_eq!(
                ink_tessellate_ribbon_into(
                    engine,
                    ribbon.as_mut_ptr(),
                    usize::MAX,
                    ptr::null_mut()
                ),
                u64::MAX
            );
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::InvalidArgument);

            #[allow(clippy::cast_ptr_alignment)]
            let misaligned_verts = verts.as_mut_ptr().cast::<u8>().add(1).cast::<InkVertex>();
            assert_eq!(
                ink_tessellate_into(engine, misaligned_verts, 1, ptr::null_mut()),
                u64::MAX
            );
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::InvalidArgument);

            // Export with null `out_written` latches `NullPointer` through `*const InkEngine`.
            assert_eq!(
                ink_stroke_export_points(engine, ptr::null_mut(), 0, ptr::null_mut()),
                InkFfiStatus::NullPointer
            );
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::NullPointer);

            // Sentinel & null engine pointers never crash.
            let sentinel = usize::MAX as *mut InkEngine;
            assert_eq!(ink_get_last_error(ptr::null()), InkFfiStatus::NullPointer);
            assert_eq!(ink_get_last_error(sentinel), InkFfiStatus::InvalidHandle);
            assert_eq!(ink_stroke_cancel(sentinel), InkFfiStatus::InvalidHandle);
            assert_eq!(
                ink_tessellate_into(sentinel, verts.as_mut_ptr(), 4, ptr::null_mut()),
                u64::MAX
            );
            ink_engine_destroy(ptr::null_mut());
            ink_engine_destroy(sentinel);

            ink_engine_destroy(engine);
        }
    }

    #[test]
    fn uninitialized_output_buffers_and_patch_work_without_ub() {
        let engine = ink_engine_create(256, 16);
        assert!(!engine.is_null());
        let brush = BrushConfigC::default();
        let batch1 = [sample(10.0, 20.0, 0.004), sample(30.0, 40.0, 0.008)];
        let batch2 = [sample(50.0, 60.0, 0.012)];

        let mut uninit_verts: [MaybeUninit<InkVertex>; 8] = [MaybeUninit::uninit(); 8];
        let mut uninit_ribbon: [MaybeUninit<InkRibbonVertex>; 8] = [MaybeUninit::uninit(); 8];
        let mut uninit_patch: MaybeUninit<StrokePatchHeader> = MaybeUninit::uninit();
        let mut uninit_gesture: MaybeUninit<u8> = MaybeUninit::uninit();
        let mut uninit_points: [MaybeUninit<StrokePoint>; 8] = [MaybeUninit::uninit(); 8];
        let mut uninit_written: MaybeUninit<usize> = MaybeUninit::uninit();

        // SAFETY: Uninitialized caller-owned buffers are valid writable output buffers under C-ABI.
        unsafe {
            assert_eq!(
                ink_stroke_begin(engine, 100, 200, 0, &raw const brush),
                InkFfiStatus::Ok
            );
            assert_eq!(
                ink_push_samples(engine, batch1.as_ptr(), batch1.len()),
                InkFfiStatus::Ok
            );
            let packed = ink_tessellate_into(
                engine,
                uninit_verts.as_mut_ptr().cast::<InkVertex>(),
                uninit_verts.len(),
                uninit_patch.as_mut_ptr(),
            );
            assert_eq!(packed, 2);
            let patch = uninit_patch.assume_init();
            assert_eq!(patch.stroke_id_lo, 100);
            assert_eq!(patch.stroke_id_hi, 200);
            assert_eq!(patch.vertex_count, 2);
            assert_eq!(uninit_verts[0].assume_init().pos, [10.0, 20.0]);
            assert_eq!(uninit_verts[1].assume_init().pos, [30.0, 40.0]);

            assert_eq!(
                ink_push_samples(engine, batch2.as_ptr(), batch2.len()),
                InkFfiStatus::Ok
            );
            let ribbon_packed = ink_tessellate_ribbon_into(
                engine,
                uninit_ribbon.as_mut_ptr().cast::<InkRibbonVertex>(),
                uninit_ribbon.len(),
                uninit_patch.as_mut_ptr(),
            );
            assert_eq!(ribbon_packed, 1);
            assert_eq!(uninit_ribbon[0].assume_init().pos, [50.0, 60.0]);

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
            assert_eq!(uninit_gesture.assume_init(), 0);

            assert_eq!(
                ink_stroke_export_points(
                    engine,
                    uninit_points.as_mut_ptr().cast::<StrokePoint>(),
                    uninit_points.len(),
                    uninit_written.as_mut_ptr(),
                ),
                InkFfiStatus::Ok
            );
            assert_eq!(uninit_written.assume_init(), 3);
            assert_eq!(uninit_points[0].assume_init().x, 10.0);
            assert_eq!(uninit_points[2].assume_init().x, 50.0);

            ink_engine_destroy(engine);
        }
    }

    #[test]
    fn uninitialized_eraser_drain_buffers_work_without_ub() {
        let engine = ink_engine_create(256, 16);
        assert!(!engine.is_null());

        let mut uninit_splits: [MaybeUninit<EraserSplitDescriptorC>; 4] =
            [MaybeUninit::uninit(); 4];
        let mut uninit_points: [MaybeUninit<StrokePoint>; 4] = [MaybeUninit::uninit(); 4];
        let mut splits_written: MaybeUninit<usize> = MaybeUninit::uninit();
        let mut points_written: MaybeUninit<usize> = MaybeUninit::uninit();

        // SAFETY: Valid engine and uninitialized caller-owned output buffers.
        unsafe {
            (*engine)
                .pending_eraser_splits
                .push(EraserSplitDescriptorC {
                    removed_id_lo: 1,
                    removed_id_hi: 2,
                    replacement_id_lo: 3,
                    replacement_id_hi: 4,
                    first_point_offset: 0,
                    point_count: 1,
                    flags: ERASER_FLAG_SPLIT_REPLACEMENT,
                    reserved: 0,
                });
            (*engine).pending_eraser_points.push(StrokePoint {
                x: 10.0,
                y: 20.0,
                width: 2.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 0,
            });

            assert_eq!(
                ink_eraser_drain_splits(
                    engine,
                    uninit_splits.as_mut_ptr().cast::<EraserSplitDescriptorC>(),
                    uninit_splits.len(),
                    splits_written.as_mut_ptr(),
                    uninit_points.as_mut_ptr().cast::<StrokePoint>(),
                    uninit_points.len(),
                    points_written.as_mut_ptr(),
                ),
                InkFfiStatus::Ok
            );
            assert_eq!(splits_written.assume_init(), 1);
            assert_eq!(points_written.assume_init(), 1);
            assert_eq!(
                uninit_splits[0].assume_init().flags,
                ERASER_FLAG_SPLIT_REPLACEMENT
            );
            assert_eq!(uninit_points[0].assume_init().x, 10.0);

            ink_engine_destroy(engine);
        }
    }

    #[test]
    fn ffi_panic_barriers_catch_panic_and_latch_internal_panic() {
        let engine = ink_engine_create(256, 8);
        assert!(!engine.is_null());

        // SAFETY: Valid engine handle; exercises the exact `catch_unwind` barriers used by all
        // exported C-ABI entrypoints.
        unsafe {
            let status = with_engine_status(engine, |_| -> InkFfiStatus {
                panic!("synthetic panic inside status barrier");
            });
            assert_eq!(status, InkFfiStatus::InternalPanic);
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::InternalPanic);

            // Reset latch via normal call before testing packed barrier.
            assert_eq!(ink_stroke_cancel(engine), InkFfiStatus::Ok);
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::Ok);

            let packed = with_engine_packed(engine, |_| -> Result<u64, InkFfiStatus> {
                panic!("synthetic panic inside packed u64 barrier");
            });
            assert_eq!(packed, u64::MAX);
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::InternalPanic);

            assert_eq!(ink_stroke_cancel(engine), InkFfiStatus::Ok);
            let const_status = with_engine_const_status(engine, |_| -> InkFfiStatus {
                panic!("synthetic panic inside const barrier");
            });
            assert_eq!(const_status, InkFfiStatus::InternalPanic);
            assert_eq!(ink_get_last_error(engine), InkFfiStatus::InternalPanic);

            ink_engine_destroy(engine);
        }
    }

    #[test]
    fn engine_create_rejects_capacities_exceeding_abi_limits() {
        assert!(ink_engine_create(MAX_ABI_VERTEX_CAPACITY.saturating_add(1), 1).is_null());
        assert!(ink_engine_create(256, MAX_ABI_STAMP_CAPACITY.saturating_add(1)).is_null());
    }
}
