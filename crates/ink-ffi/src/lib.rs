//! Zero-copy `extern "C"` hot-path FFI bridge for Swift 6 / Metal 3 (`iPadOS`) & future Android JNI.
//!
//! Owned by Dev A (Imran). See `docs/CONTRACTS.md` & `docs/specs/03_rust_c_abi_and_metal3_renderer.md`.
//! STRICT INVARIANT: Never serialize with JSON/Protobuf/`UniFFI` on the 240 Hz hot path.

use core::slice;
use std::panic::{catch_unwind, AssertUnwindSafe};

use ink_contracts::{
    InkFfiStatus, InkRibbonVertex, InkVertex, RawTouchSample, StrokePatchHeader, ABI_VERSION,
};
use ink_math::{passthrough_tessellate, passthrough_tessellate_ribbon};

/// Opaque engine handle owned by the native host shell (`Swift` / `Kotlin`).
#[derive(Debug)]
pub struct InkEngine {
    pending: Vec<RawTouchSample>,
    max_vertex_capacity: usize,
    max_stamp_capacity: usize,
    last_error: InkFfiStatus,
}

impl InkEngine {
    fn new(max_vertex_capacity: usize, max_stamp_capacity: usize) -> Self {
        Self {
            pending: Vec::with_capacity(256),
            max_vertex_capacity,
            max_stamp_capacity,
            last_error: InkFfiStatus::Ok,
        }
    }
}

/// Returns the compiled C-ABI version so Swift/Kotlin can assert header/library parity at boot.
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

/// Pushes a 240 Hz `coalescedTouches` batch into the pre-allocated engine buffer.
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
        if sample_count > 0 {
            let batch = unsafe { slice::from_raw_parts(samples, sample_count) };
            engine.pending.extend_from_slice(batch);
        }
        engine.last_error = InkFfiStatus::Ok;
        InkFfiStatus::Ok
    }));

    result.unwrap_or(InkFfiStatus::InternalPanic)
}

/// Writes full 56-byte [`InkVertex`] output directly into a Swift `.storageModeShared` `MTLBuffer`.
/// Returns bit-packed `(first_offset << 32) | written_count`, or `u64::MAX` on error.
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
        engine.pending.clear();
        if !out_patch.is_null() {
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
        engine.pending.clear();
        if !out_patch.is_null() {
            let patch = unsafe { &mut *out_patch };
            patch.first_vertex_offset = 0;
            patch.vertex_count = written as u32;
        }
        engine.last_error = InkFfiStatus::Ok;
        written as u64
    }));

    result.unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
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
}
