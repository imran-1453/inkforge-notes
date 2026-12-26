//! Pure-`std` Android `@CriticalNative` JNI bridge and 16 KiB ELF alignment contract.
//!
//! Android ART `@CriticalNative` entrypoints omit both `JNIEnv*` and `jclass`/`jobject`
//! parameters and pass only primitive JNI types (`jint`/`i32`, `jlong`/`i64`, `jfloat`/`f32`).
//! All `Java_com_inkforge_*` `extern "C"` symbols are compiled strictly under
//! `#[cfg(target_os = "android")]` and excluded from `ink_core.h` via `cbindgen.toml` so iOS
//! `InkCore.xcframework` headers remain clean.

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used)
)]
#![warn(missing_docs)]

#[cfg(any(target_os = "android", test))]
use ink_contracts::InkFfiStatus;

/// Required ELF `PT_LOAD` page alignment (`16 KiB` / `0x4000`) for Google Play Android 15+ (API 35+).
///
/// Matches `-C link-arg=-Wl,-z,max-page-size=16384` in `.cargo/config.toml` and
/// `scripts/build_android_so.sh`.
pub const ANDROID_ELF_PAGE_ALIGNMENT: usize = 16_384;

/// Converts a JNI `jlong` engine handle into a raw `*mut InkEngine` pointer.
///
/// Rejects `0` (null), `-1` (Freenotes sentinel), all negative values, `usize::MAX`,
/// out-of-range addresses on 32-bit targets, and misaligned pointers by returning null.
#[inline]
#[must_use]
pub fn handle_from_jlong(handle: i64) -> *mut super::InkEngine {
    if handle <= 0 {
        return core::ptr::null_mut();
    }
    let Ok(addr) = usize::try_from(handle) else {
        return core::ptr::null_mut();
    };
    if addr == usize::MAX {
        return core::ptr::null_mut();
    }
    let ptr: *mut super::InkEngine = core::ptr::with_exposed_provenance_mut(addr);
    if !ptr.is_aligned() {
        return core::ptr::null_mut();
    }
    ptr
}

/// Converts a live `*mut InkEngine` pointer into a positive JNI `jlong` handle.
///
/// Returns `0` for null, sentinel (`usize::MAX`), misaligned, or non-`i64`-representable pointers.
#[inline]
#[must_use]
pub fn handle_to_jlong(ptr: *mut super::InkEngine) -> i64 {
    if ptr.is_null() || !ptr.is_aligned() {
        return 0;
    }
    let addr = ptr.expose_provenance();
    if addr == usize::MAX {
        return 0;
    }
    i64::try_from(addr).unwrap_or(0)
}

#[cfg(any(target_os = "android", test))]
#[inline]
fn validate_jlong_handle(handle: i64) -> Result<*mut super::InkEngine, InkFfiStatus> {
    if handle == 0 {
        return Err(InkFfiStatus::NullPointer);
    }
    let ptr = handle_from_jlong(handle);
    if ptr.is_null() {
        return Err(InkFfiStatus::InvalidHandle);
    }
    Ok(ptr)
}

#[cfg(any(target_os = "android", test))]
#[inline]
fn validate_jint_capacity(cap: i32) -> Option<usize> {
    usize::try_from(cap).ok()
}

/// `@CriticalNative` Android JNI entrypoint returning the compiled C-ABI version (`jint`).
#[cfg(target_os = "android")]
#[no_mangle]
#[allow(non_snake_case)]
pub extern "C" fn Java_com_inkforge_core_InkNativeBridge_nativeAbiVersion() -> i32 {
    std::panic::catch_unwind(|| i32::try_from(super::ink_core_abi_version()).unwrap_or(0))
        .unwrap_or(0)
}

/// `@CriticalNative` Android JNI entrypoint allocating a new [`super::InkEngine`].
///
/// Returns a positive `jlong` handle on success, or `0` if either capacity is negative or
/// fallible pre-allocation fails.
#[cfg(target_os = "android")]
#[no_mangle]
#[allow(non_snake_case)]
pub extern "C" fn Java_com_inkforge_core_InkNativeBridge_nativeCreateEngine(
    max_vertex_capacity: i32,
    max_stamp_capacity: i32,
) -> i64 {
    std::panic::catch_unwind(|| {
        let (Some(max_v), Some(max_s)) = (
            validate_jint_capacity(max_vertex_capacity),
            validate_jint_capacity(max_stamp_capacity),
        ) else {
            return 0;
        };
        let ptr = super::ink_engine_create(max_v, max_s);
        handle_to_jlong(ptr)
    })
    .unwrap_or(0)
}

/// `@CriticalNative` Android JNI entrypoint destroying an [`super::InkEngine`] handle.
///
/// Zero, `-1`, negative, and misaligned handles are safely ignored as no-ops.
///
/// # Safety
/// `handle` must either be invalid/zero or a live handle previously returned by
/// `nativeCreateEngine` that has not already been destroyed.
#[cfg(target_os = "android")]
#[no_mangle]
#[allow(non_snake_case)]
pub unsafe extern "C" fn Java_com_inkforge_core_InkNativeBridge_nativeDestroyEngine(handle: i64) {
    let ptr = handle_from_jlong(handle);
    if ptr.is_null() {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees `handle` is a uniquely-owned live engine handle.
        unsafe {
            super::ink_engine_destroy(ptr);
        }
    }));
}

/// `@CriticalNative` Android JNI entrypoint reading the last recorded [`InkFfiStatus`] (`jint`).
///
/// # Safety
/// When valid, `handle` must refer to a live serialized [`super::InkEngine`].
#[cfg(target_os = "android")]
#[no_mangle]
#[allow(non_snake_case)]
pub unsafe extern "C" fn Java_com_inkforge_core_InkNativeBridge_nativeGetLastError(
    handle: i64,
) -> i32 {
    let ptr = match validate_jlong_handle(handle) {
        Ok(ptr) => ptr,
        Err(status) => return status as i32,
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `ptr` was validated non-null/aligned and caller guarantees live serialized handle.
        unsafe { super::ink_get_last_error(ptr) as i32 }
    }))
    .unwrap_or(InkFfiStatus::InternalPanic as i32)
}

/// `@CriticalNative` Android JNI entrypoint cancelling the active stroke.
///
/// # Safety
/// When valid, `handle` must refer to a live exclusively-owned [`super::InkEngine`].
#[cfg(target_os = "android")]
#[no_mangle]
#[allow(non_snake_case)]
pub unsafe extern "C" fn Java_com_inkforge_core_InkNativeBridge_nativeStrokeCancel(
    handle: i64,
) -> i32 {
    let ptr = match validate_jlong_handle(handle) {
        Ok(ptr) => ptr,
        Err(status) => return status as i32,
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `ptr` was validated non-null/aligned and caller guarantees exclusive access.
        unsafe { super::ink_stroke_cancel(ptr) as i32 }
    }))
    .unwrap_or(InkFfiStatus::InternalPanic as i32)
}

/// `@CriticalNative` Android JNI entrypoint clearing transient predicted stylus samples.
///
/// # Safety
/// When valid, `handle` must refer to a live exclusively-owned [`super::InkEngine`].
#[cfg(target_os = "android")]
#[no_mangle]
#[allow(non_snake_case)]
pub unsafe extern "C" fn Java_com_inkforge_core_InkNativeBridge_nativeClearPredicted(
    handle: i64,
) -> i32 {
    let ptr = match validate_jlong_handle(handle) {
        Ok(ptr) => ptr,
        Err(status) => return status as i32,
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `ptr` was validated non-null/aligned and caller guarantees exclusive access.
        unsafe { super::ink_clear_predicted(ptr) as i32 }
    }))
    .unwrap_or(InkFfiStatus::InternalPanic as i32)
}

/// `@CriticalNative` Android JNI entrypoint clearing all page strokes and spatial index entries.
///
/// # Safety
/// When valid, `handle` must refer to a live exclusively-owned [`super::InkEngine`].
#[cfg(target_os = "android")]
#[no_mangle]
#[allow(non_snake_case)]
pub unsafe extern "C" fn Java_com_inkforge_core_InkNativeBridge_nativePageClear(
    handle: i64,
) -> i32 {
    let ptr = match validate_jlong_handle(handle) {
        Ok(ptr) => ptr,
        Err(status) => return status as i32,
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `ptr` was validated non-null/aligned and caller guarantees exclusive access.
        unsafe { super::ink_page_clear(ptr) as i32 }
    }))
    .unwrap_or(InkFfiStatus::InternalPanic as i32)
}

/// `@CriticalNative` Android JNI entrypoint removing a stroke from the page R*-Tree spatial index.
///
/// # Safety
/// When valid, `handle` must refer to a live exclusively-owned [`super::InkEngine`].
#[cfg(target_os = "android")]
#[no_mangle]
#[allow(non_snake_case)]
pub unsafe extern "C" fn Java_com_inkforge_core_InkNativeBridge_nativePageRemoveStroke(
    handle: i64,
    stroke_id_lo: i64,
    stroke_id_hi: i64,
) -> i32 {
    let ptr = match validate_jlong_handle(handle) {
        Ok(ptr) => ptr,
        Err(status) => return status as i32,
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `ptr` was validated non-null/aligned and caller guarantees exclusive access.
        unsafe {
            super::ink_page_remove_stroke(
                ptr,
                stroke_id_lo.cast_unsigned(),
                stroke_id_hi.cast_unsigned(),
            ) as i32
        }
    }))
    .unwrap_or(InkFfiStatus::InternalPanic as i32)
}

/// `@CriticalNative` Android JNI entrypoint reconciling delayed stylus force/tilt updates.
///
/// # Safety
/// When valid, `handle` must refer to a live exclusively-owned [`super::InkEngine`].
#[cfg(target_os = "android")]
#[no_mangle]
#[allow(non_snake_case)]
pub unsafe extern "C" fn Java_com_inkforge_core_InkNativeBridge_nativeUpdateForce(
    handle: i64,
    estimation_update_index: i64,
    real_force: f32,
    real_altitude: f32,
    real_azimuth: f32,
) -> i32 {
    let ptr = match validate_jlong_handle(handle) {
        Ok(ptr) => ptr,
        Err(status) => return status as i32,
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `ptr` was validated non-null/aligned and caller guarantees exclusive access.
        unsafe {
            super::ink_update_force(
                ptr,
                estimation_update_index.cast_unsigned(),
                real_force,
                real_altitude,
                real_azimuth,
            ) as i32
        }
    }))
    .unwrap_or(InkFfiStatus::InternalPanic as i32)
}

#[cfg(test)]
mod tests {
    use core::mem::align_of;

    use ink_contracts::InkFfiStatus;

    use super::{
        handle_from_jlong, handle_to_jlong, validate_jint_capacity, validate_jlong_handle,
        ANDROID_ELF_PAGE_ALIGNMENT,
    };

    #[test]
    fn android_elf_page_alignment_matches_google_play_16kb_requirement() {
        assert_eq!(ANDROID_ELF_PAGE_ALIGNMENT, 16_384);
        assert_eq!(ANDROID_ELF_PAGE_ALIGNMENT, 0x4000);
        assert!(ANDROID_ELF_PAGE_ALIGNMENT.is_power_of_two());
    }

    #[test]
    fn handle_from_jlong_rejects_sentinels_negative_and_misaligned_values() {
        assert!(handle_from_jlong(0).is_null());
        assert!(handle_from_jlong(-1).is_null());
        assert!(handle_from_jlong(-42).is_null());
        assert!(handle_from_jlong(i64::MIN).is_null());

        if align_of::<super::super::InkEngine>() > 1 {
            assert!(handle_from_jlong(1).is_null());
            assert!(handle_from_jlong(3).is_null());
        }
    }

    #[test]
    fn handle_to_jlong_rejects_null_sentinel_and_misaligned_pointers() {
        assert_eq!(handle_to_jlong(core::ptr::null_mut()), 0);
        assert_eq!(
            handle_to_jlong(core::ptr::without_provenance_mut(usize::MAX)),
            0
        );

        if align_of::<super::super::InkEngine>() > 1 {
            assert_eq!(handle_to_jlong(core::ptr::without_provenance_mut(1)), 0);
        }
    }

    #[test]
    fn validate_jlong_handle_maps_zero_and_invalid_sentinels_to_abi_status() {
        assert_eq!(validate_jlong_handle(0), Err(InkFfiStatus::NullPointer));
        assert_eq!(validate_jlong_handle(-1), Err(InkFfiStatus::InvalidHandle));
        assert_eq!(
            validate_jlong_handle(-999),
            Err(InkFfiStatus::InvalidHandle)
        );
        assert_eq!(
            validate_jlong_handle(i64::MIN),
            Err(InkFfiStatus::InvalidHandle)
        );
        if align_of::<super::super::InkEngine>() > 1 {
            assert_eq!(validate_jlong_handle(1), Err(InkFfiStatus::InvalidHandle));
        }
    }

    #[test]
    fn validate_jint_capacity_rejects_negative_and_accepts_non_negative() {
        assert_eq!(validate_jint_capacity(-1), None);
        assert_eq!(validate_jint_capacity(i32::MIN), None);
        assert_eq!(validate_jint_capacity(0), Some(0));
        assert_eq!(validate_jint_capacity(16_384), Some(16_384));
    }

    #[test]
    fn handle_jlong_roundtrip_with_live_engine() {
        let engine = super::super::ink_engine_create(256, 256);
        assert!(!engine.is_null(), "ink_engine_create should succeed");

        let jlong_handle = handle_to_jlong(engine);
        assert!(
            jlong_handle > 0,
            "live handle must encode as positive jlong"
        );

        let recovered = handle_from_jlong(jlong_handle);
        assert_eq!(recovered, engine);
        assert_eq!(validate_jlong_handle(jlong_handle), Ok(engine));

        // SAFETY: `recovered` is the uniquely-owned live engine created above.
        unsafe {
            assert_eq!(
                super::super::ink_get_last_error(recovered),
                InkFfiStatus::Ok
            );
            super::super::ink_engine_destroy(recovered);
        }
    }
}
