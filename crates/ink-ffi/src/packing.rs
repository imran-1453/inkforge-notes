//! Bit-packed `(first_offset << 32) | written_count` delta encoding for 240 Hz C-ABI hot-path
//! tessellation calls (`docs/CONTRACTS.md` §2.7, `T-013`).

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used)
)]
#![warn(missing_docs)]

/// Error sentinel returned by `u64`-returning hot-path C-ABI entry points (`0xFFFF_FFFF_FFFF_FFFF`).
///
/// Whenever a tessellation function returns [`PACKED_ERROR_SENTINEL`], the exact failure reason is
/// latched on the live `InkEngine` handle and retrievable via `ink_get_last_error`.
pub const PACKED_ERROR_SENTINEL: u64 = u64::MAX;

/// Bit-packs a `u32` destination buffer `offset` (upper 32 bits) and element `count` (lower 32
/// bits) into a single register-passed `u64` return value.
///
/// Note: `(u32::MAX, u32::MAX)` collides with [`PACKED_ERROR_SENTINEL`]; prefer
/// [`pack_delta_checked`] when validating dynamic `usize` counts before returning across C-ABI.
#[allow(clippy::inline_always)]
#[inline(always)]
#[must_use]
pub const fn pack_delta(offset: u32, count: u32) -> u64 {
    ((offset as u64) << 32) | (count as u64)
}

/// Unpacks a bit-packed `u64` delta into `Some((offset, count))`, or `None` when `packed` equals
/// [`PACKED_ERROR_SENTINEL`].
#[allow(clippy::inline_always)]
#[inline(always)]
#[must_use]
pub const fn unpack_delta(packed: u64) -> Option<(u32, u32)> {
    if packed == PACKED_ERROR_SENTINEL {
        return None;
    }
    let offset = (packed >> 32) as u32;
    let count = (packed & 0xFFFF_FFFF) as u32;
    Some((offset, count))
}

/// Fallibly validates `offset` and `count` against `u32` bounds and rejects any combination that
/// would alias [`PACKED_ERROR_SENTINEL`].
#[inline]
#[must_use]
pub fn pack_delta_checked(offset: usize, count: usize) -> Option<u64> {
    let offset_u32 = u32::try_from(offset).ok()?;
    let count_u32 = u32::try_from(count).ok()?;
    let packed = pack_delta(offset_u32, count_u32);
    if packed == PACKED_ERROR_SENTINEL {
        return None;
    }
    Some(packed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_and_unpack_roundtrip_boundaries() {
        assert_eq!(pack_delta(0, 0), 0);
        assert_eq!(unpack_delta(0), Some((0, 0)));

        let mid = pack_delta(128, 4096);
        assert_eq!(unpack_delta(mid), Some((128, 4096)));

        let near_max = pack_delta(u32::MAX - 1, u32::MAX - 1);
        assert_ne!(near_max, PACKED_ERROR_SENTINEL);
        assert_eq!(unpack_delta(near_max), Some((u32::MAX - 1, u32::MAX - 1)));

        let hi_max = pack_delta(u32::MAX, 0);
        assert_eq!(unpack_delta(hi_max), Some((u32::MAX, 0)));

        let lo_max = pack_delta(0, u32::MAX);
        assert_eq!(unpack_delta(lo_max), Some((0, u32::MAX)));

        assert_eq!(unpack_delta(PACKED_ERROR_SENTINEL), None);
    }

    #[test]
    fn pack_delta_checked_rejects_sentinel_and_overflow() {
        assert_eq!(pack_delta_checked(0, 0), Some(0));
        assert_eq!(
            pack_delta_checked((u32::MAX - 1) as usize, (u32::MAX - 1) as usize),
            Some(pack_delta(u32::MAX - 1, u32::MAX - 1))
        );
        assert_eq!(
            pack_delta_checked(u32::MAX as usize, u32::MAX as usize),
            None
        );
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(pack_delta_checked(usize::MAX, 0), None);
            assert_eq!(pack_delta_checked(0, usize::MAX), None);
            assert_eq!(pack_delta_checked((u32::MAX as usize) + 1, 1), None);
        }
    }
}
