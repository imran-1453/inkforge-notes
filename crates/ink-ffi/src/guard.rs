//! Panic barriers, pointer/alignment/byte-bound validators, and `MaybeUninit` output writers for
//! the zero-copy `extern "C"` hot-path bridge (`docs/CONTRACTS.md` §3, `T-013`).
//!
//! # Single-Ownership RAII Contract
//! `InkEngine` handles obey unique ownership: the native shell (`Swift` / `Kotlin`) destroys each
//! live handle at most once via `ink_engine_destroy` and immediately zeroes its pointer. This
//! module intentionally never reads magic tags from freed memory (which would be UAF UB); instead
//! it rejects `NULL`, `-1` (`usize::MAX`) sentinel values, misaligned pointers, and `isize::MAX`
//! byte-size overflows before dereferencing any pointer.

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used)
)]
#![warn(missing_docs)]

use core::mem::{size_of, MaybeUninit};
use core::slice;
use std::panic::{catch_unwind, AssertUnwindSafe};

use ink_contracts::{BrushConfigC, InkFfiStatus, RawTouchSample, StrokePoint};

use super::packing::PACKED_ERROR_SENTINEL;
use super::InkEngine;

/// Validates an opaque [`InkEngine`] handle pointer for `NULL`, `-1` (`usize::MAX`) sentinel, and
/// natural alignment without dereferencing it.
#[inline]
pub fn validate_handle_ptr(ptr: *const InkEngine) -> Result<(), InkFfiStatus> {
    if ptr.is_null() {
        return Err(InkFfiStatus::NullPointer);
    }
    if (ptr as usize) == usize::MAX || !ptr.is_aligned() {
        return Err(InkFfiStatus::InvalidHandle);
    }
    Ok(())
}

/// Validates a non-null, non-sentinel, properly aligned input pointer to a single `T`.
#[inline]
pub fn validate_input_ptr<T>(ptr: *const T) -> Result<(), InkFfiStatus> {
    if ptr.is_null() {
        return Err(InkFfiStatus::NullPointer);
    }
    if (ptr as usize) == usize::MAX || !ptr.is_aligned() {
        return Err(InkFfiStatus::InvalidArgument);
    }
    Ok(())
}

/// Validates a non-null, non-sentinel, properly aligned writable pointer to a single `T`.
#[inline]
pub fn validate_output_ptr<T>(ptr: *mut T) -> Result<(), InkFfiStatus> {
    if ptr.is_null() {
        return Err(InkFfiStatus::NullPointer);
    }
    if (ptr as usize) == usize::MAX || !ptr.is_aligned() {
        return Err(InkFfiStatus::InvalidArgument);
    }
    Ok(())
}

/// Validates an optional writable pointer (`NULL` is allowed; non-null pointers must not be `-1`
/// sentinel and must be aligned for `T`).
#[inline]
pub fn validate_optional_output_ptr<T>(ptr: *mut T) -> Result<(), InkFfiStatus> {
    if ptr.is_null() {
        return Ok(());
    }
    if (ptr as usize) == usize::MAX || !ptr.is_aligned() {
        return Err(InkFfiStatus::InvalidArgument);
    }
    Ok(())
}

/// Returns `true` when `cap * size_of::<T>()` does not overflow `usize` or exceed `isize::MAX`.
#[inline]
#[must_use]
pub fn valid_buffer_len<T>(cap: usize) -> bool {
    cap.checked_mul(size_of::<T>())
        .is_some_and(|bytes| isize::try_from(bytes).is_ok())
}

/// Validates a C input array `(ptr, count)`. When `count == 0`, `ptr` is not dereferenced.
#[inline]
pub fn validate_slice_input<T>(ptr: *const T, count: usize) -> Result<(), InkFfiStatus> {
    if count == 0 {
        return Ok(());
    }
    if ptr.is_null() {
        return Err(InkFfiStatus::NullPointer);
    }
    if (ptr as usize) == usize::MAX || !ptr.is_aligned() || !valid_buffer_len::<T>(count) {
        return Err(InkFfiStatus::InvalidArgument);
    }
    Ok(())
}

/// Validates a mandatory C writable output array `(ptr, cap)` against `NULL`, `-1` sentinel,
/// alignment, and `isize::MAX` byte-length limits.
#[inline]
pub fn validate_slice_output<T>(ptr: *mut T, cap: usize) -> Result<(), InkFfiStatus> {
    if ptr.is_null() {
        return Err(InkFfiStatus::NullPointer);
    }
    if (ptr as usize) == usize::MAX || !ptr.is_aligned() || !valid_buffer_len::<T>(cap) {
        return Err(InkFfiStatus::InvalidArgument);
    }
    Ok(())
}

/// Validates finiteness of all floating-point fields on [`RawTouchSample`] plus `zoom_scale > 0.0`.
#[inline]
#[must_use]
pub fn is_valid_touch_sample(sample: &RawTouchSample) -> bool {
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

/// Validates finiteness of all floating-point fields on [`StrokePoint`].
#[inline]
#[must_use]
pub fn is_valid_stroke_point(point: &StrokePoint) -> bool {
    point.x.is_finite() && point.y.is_finite() && point.width.is_finite() && point.force.is_finite()
}

/// Validates finiteness and physical non-negativity bounds on [`BrushConfigC`].
#[inline]
#[must_use]
pub fn is_valid_brush_config(brush: &BrushConfigC) -> bool {
    brush.base_width.is_finite()
        && brush.min_width_mul.is_finite()
        && brush.max_width_mul.is_finite()
        && brush.nib_angle_rad.is_finite()
        && brush.nib_thin.is_finite()
        && brush.streamline.is_finite()
        && brush.opacity.is_finite()
        && brush.stamp_spacing.is_finite()
        && brush.base_width >= 0.0
        && brush.min_width_mul >= 0.0
        && brush.max_width_mul >= brush.min_width_mul
        && brush.opacity >= 0.0
        && brush.stamp_spacing >= 0.0
}

/// Writes `src` into potentially uninitialized destination buffer `dst` without creating `&mut [T]`.
///
/// # Safety
/// When `!src.is_empty()`, `dst` must be non-null, aligned for `T`, non-overlapping with `src`,
/// and valid for writes of at least `src.len()` elements with byte length `<= isize::MAX`.
pub unsafe fn write_slice_uninit<T: Copy>(dst: *mut T, src: &[T]) -> usize {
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

/// Writes a single scalar value into potentially uninitialized memory using `ptr::write`.
///
/// # Safety
/// `dst` must be non-null, aligned for `T`, and valid for a write of `size_of::<T>()` bytes.
#[inline]
pub unsafe fn write_scalar_uninit<T>(dst: *mut T, value: T) {
    // SAFETY: Caller verified `dst` is non-null, aligned, and writable; `ptr::write` does not
    // read prior uninitialized contents.
    unsafe {
        dst.write(value);
    }
}

/// Writes a single scalar value into an optional output pointer when `dst` is non-null.
///
/// # Safety
/// When `dst` is non-null, it must be aligned for `T` and valid for a write of `size_of::<T>()`
/// bytes.
#[inline]
pub unsafe fn write_optional_uninit<T>(dst: *mut T, value: T) {
    if !dst.is_null() {
        // SAFETY: Caller verified non-null `dst` is aligned and writable.
        unsafe {
            dst.write(value);
        }
    }
}

/// Executes a fallible FFI closure on a live mutable [`InkEngine`] handle, catching any unwinding
/// Rust panic and consistently latching `engine.last_error` on every outcome.
///
/// # Safety
/// When non-null and valid, `eng` must point to a live, exclusively borrowed [`InkEngine`] created
/// by `ink_engine_create`.
pub unsafe fn with_engine_status<F>(eng: *mut InkEngine, f: F) -> InkFfiStatus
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

/// Executes a fallible FFI closure on a live shared [`InkEngine`] handle (`*const InkEngine`),
/// catching any unwinding panic and consistently latching `engine.last_error` via `Cell`.
///
/// # Safety
/// When non-null and valid, `eng` must point to a live, serialized [`InkEngine`] created by
/// `ink_engine_create`.
pub unsafe fn with_engine_const_status<F>(eng: *const InkEngine, f: F) -> InkFfiStatus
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

/// Executes a bit-packed `u64` FFI closure on a live mutable [`InkEngine`] handle, returning
/// [`PACKED_ERROR_SENTINEL`] (`u64::MAX`) on any `Err(status)` or caught panic and latching
/// `engine.last_error`.
///
/// # Safety
/// When non-null and valid, `eng` must point to a live, exclusively borrowed [`InkEngine`] created
/// by `ink_engine_create`.
pub unsafe fn with_engine_packed<F>(eng: *mut InkEngine, f: F) -> u64
where
    F: FnOnce(&mut InkEngine) -> Result<u64, InkFfiStatus>,
{
    if validate_handle_ptr(eng).is_err() {
        return PACKED_ERROR_SENTINEL;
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
                PACKED_ERROR_SENTINEL
            }
        }
    })) {
        packed
    } else {
        // SAFETY: `eng` was validated non-null and aligned before entering `catch_unwind`.
        unsafe {
            (*eng).set_last_error(InkFfiStatus::InternalPanic);
        }
        PACKED_ERROR_SENTINEL
    }
}
