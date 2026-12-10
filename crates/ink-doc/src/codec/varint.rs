//! Branch-light `ZigZag` signed-to-unsigned mapping and `LEB128` varint codecs (`T-025`).

use crate::codec::header::CodecError;

/// Maps a signed `i32` onto an unsigned `u32` via `ZigZag` encoding so small-magnitude
/// negative and positive integers share small unsigned representations (`0->0, -1->1, 1->2, ...`).
#[must_use]
pub const fn zigzag_encode_i32(v: i32) -> u32 {
    ((v << 1) ^ (v >> 31)) as u32
}

/// Inverse of [`zigzag_encode_i32`], mapping every `u32` losslessly back to `i32`.
#[must_use]
#[allow(clippy::cast_possible_wrap)]
pub const fn zigzag_decode_i32(v: u32) -> i32 {
    ((v >> 1) as i32) ^ -((v & 1) as i32)
}

/// Maps a signed `i64` onto an unsigned `u64` via `ZigZag` encoding (`0->0, -1->1, 1->2, ...`).
#[must_use]
pub const fn zigzag_encode_i64(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

/// Inverse of [`zigzag_encode_i64`], mapping every `u64` losslessly back to `i64`.
#[must_use]
#[allow(clippy::cast_possible_wrap)]
pub const fn zigzag_decode_i64(v: u64) -> i64 {
    ((v >> 1) as i64) ^ -((v & 1) as i64)
}

/// Encodes `val` as an unsigned `LEB128` varint (`1..=5` bytes) and appends it to `out`.
pub fn write_varint_u32(out: &mut Vec<u8>, mut val: u32) {
    while val >= 0x80 {
        out.push(((val as u8) & 0x7F) | 0x80);
        val >>= 7;
    }
    out.push(val as u8);
}

/// Reads an unsigned `LEB128` `u32` varint from `cursor`, advancing it past the consumed bytes.
///
/// Rejects truncated streams with [`CodecError::UnexpectedEof`] and >32-bit payloads (more than
/// 5 bytes or a 5th byte `> 0x0F`) with [`CodecError::VarintOverflow`].
pub fn read_varint_u32(cursor: &mut &[u8], context: &'static str) -> Result<u32, CodecError> {
    let mut result: u32 = 0;
    let mut shift: u32 = 0;

    for byte_idx in 0..5 {
        let Some((&byte, rest)) = cursor.split_first() else {
            return Err(CodecError::UnexpectedEof { context });
        };
        *cursor = rest;

        if byte_idx == 4 && byte > 0x0F {
            return Err(CodecError::VarintOverflow);
        }

        result |= u32::from(byte & 0x7F) << shift;
        if (byte & 0x80) == 0 {
            return Ok(result);
        }
        shift += 7;
    }

    Err(CodecError::VarintOverflow)
}

/// Encodes `val` as an unsigned `LEB128` varint (`1..=10` bytes) and appends it to `out`.
pub fn write_varint_u64(out: &mut Vec<u8>, mut val: u64) {
    while val >= 0x80 {
        out.push(((val as u8) & 0x7F) | 0x80);
        val >>= 7;
    }
    out.push(val as u8);
}

/// Reads an unsigned `LEB128` `u64` varint from `cursor`, advancing it past the consumed bytes.
///
/// Rejects truncated streams with [`CodecError::UnexpectedEof`] and >64-bit payloads (more than
/// 10 bytes or a 10th byte `> 0x01`) with [`CodecError::VarintOverflow`].
pub fn read_varint_u64(cursor: &mut &[u8], context: &'static str) -> Result<u64, CodecError> {
    let mut result: u64 = 0;
    let mut shift: u32 = 0;

    for byte_idx in 0..10 {
        let Some((&byte, rest)) = cursor.split_first() else {
            return Err(CodecError::UnexpectedEof { context });
        };
        *cursor = rest;

        if byte_idx == 9 && byte > 0x01 {
            return Err(CodecError::VarintOverflow);
        }

        result |= u64::from(byte & 0x7F) << shift;
        if (byte & 0x80) == 0 {
            return Ok(result);
        }
        shift += 7;
    }

    Err(CodecError::VarintOverflow)
}

/// Encodes a signed `i32` using [`zigzag_encode_i32`] followed by [`write_varint_u32`].
pub fn write_zigzag_i32(out: &mut Vec<u8>, val: i32) {
    write_varint_u32(out, zigzag_encode_i32(val));
}

/// Decodes a `ZigZag`-encoded `i32` varint from `cursor`.
pub fn read_zigzag_i32(cursor: &mut &[u8], context: &'static str) -> Result<i32, CodecError> {
    let encoded = read_varint_u32(cursor, context)?;
    Ok(zigzag_decode_i32(encoded))
}

/// Encodes a signed `i64` using [`zigzag_encode_i64`] followed by [`write_varint_u64`].
pub fn write_zigzag_i64(out: &mut Vec<u8>, val: i64) {
    write_varint_u64(out, zigzag_encode_i64(val));
}

/// Decodes a `ZigZag`-encoded `i64` varint from `cursor`.
pub fn read_zigzag_i64(cursor: &mut &[u8], context: &'static str) -> Result<i64, CodecError> {
    let encoded = read_varint_u64(cursor, context)?;
    Ok(zigzag_decode_i64(encoded))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zigzag_i32_exact_mapping_and_extremes() {
        let cases = [
            (0_i32, 0_u32),
            (-1, 1),
            (1, 2),
            (-2, 3),
            (2, 4),
            (50, 100),
            (100, 200),
            (200, 400),
            (i32::MAX, u32::MAX - 1),
            (i32::MIN, u32::MAX),
        ];

        for (signed, unsigned) in cases {
            assert_eq!(zigzag_encode_i32(signed), unsigned);
            assert_eq!(zigzag_decode_i32(unsigned), signed);
        }
    }

    #[test]
    fn zigzag_i64_exact_mapping_and_extremes() {
        let cases = [
            (0_i64, 0_u64),
            (-1, 1),
            (1, 2),
            (-2, 3),
            (2, 4),
            (i64::from(i32::MIN), 0xFFFF_FFFF),
            (i64::from(i32::MAX), 0xFFFF_FFFE),
            (i64::MAX, u64::MAX - 1),
            (i64::MIN, u64::MAX),
        ];

        for (signed, unsigned) in cases {
            assert_eq!(zigzag_encode_i64(signed), unsigned);
            assert_eq!(zigzag_decode_i64(unsigned), signed);
        }
    }

    #[test]
    fn golden_vector_varint_bytes_match_contracts_md() {
        // Golden vector (CONTRACTS.md §5.4):
        // x=1.00 -> 100 -> zigzag 200 -> [0xC8, 0x01]
        // y=2.00 -> 200 -> zigzag 400 -> [0x90, 0x03]
        // w=0.50 ->  50 -> zigzag 100 -> [0x64]
        // dt=0   ->   0 ->            -> [0x00]
        let mut buf = Vec::new();
        write_zigzag_i32(&mut buf, 100);
        write_zigzag_i32(&mut buf, 200);
        write_zigzag_i32(&mut buf, 50);
        write_varint_u32(&mut buf, 0);
        assert_eq!(buf, [0xC8, 0x01, 0x90, 0x03, 0x64, 0x00]);

        let mut cursor: &[u8] = &buf;
        assert_eq!(read_zigzag_i32(&mut cursor, "x"), Ok(100));
        assert_eq!(read_zigzag_i32(&mut cursor, "y"), Ok(200));
        assert_eq!(read_zigzag_i32(&mut cursor, "w"), Ok(50));
        assert_eq!(read_varint_u32(&mut cursor, "dt"), Ok(0));
        assert_eq!(cursor, b"");
    }

    #[test]
    fn varint_u32_boundary_roundtrip_and_overflow_rejection() {
        let values = [
            0_u32,
            1,
            127,
            128,
            16_383,
            16_384,
            2_097_151,
            2_097_152,
            268_435_455,
            268_435_456,
            u32::MAX - 1,
            u32::MAX,
        ];

        for v in values {
            let mut buf = Vec::new();
            write_varint_u32(&mut buf, v);
            assert!((1..=5).contains(&buf.len()));

            let mut cursor: &[u8] = &buf;
            assert_eq!(read_varint_u32(&mut cursor, "u32_boundary"), Ok(v));
            assert_eq!(cursor, b"");
        }

        // Exact 5-byte maximum: u32::MAX
        let mut max_cursor: &[u8] = &[0xFF, 0xFF, 0xFF, 0xFF, 0x0F];
        assert_eq!(read_varint_u32(&mut max_cursor, "max"), Ok(u32::MAX));
        assert_eq!(max_cursor, b"");

        // 5th byte overflow bit (0x10)
        let mut overflow_bit: &[u8] = &[0x80, 0x80, 0x80, 0x80, 0x10];
        assert_eq!(
            read_varint_u32(&mut overflow_bit, "overflow_bit"),
            Err(CodecError::VarintOverflow)
        );

        // 5th byte continuation bit set (6+ bytes)
        let mut six_bytes: &[u8] = &[0x80, 0x80, 0x80, 0x80, 0x80, 0x01];
        assert_eq!(
            read_varint_u32(&mut six_bytes, "six_bytes"),
            Err(CodecError::VarintOverflow)
        );

        // Empty and truncated mid-varint
        let mut empty: &[u8] = &[];
        assert_eq!(
            read_varint_u32(&mut empty, "empty_u32"),
            Err(CodecError::UnexpectedEof {
                context: "empty_u32",
            })
        );
        let mut truncated: &[u8] = &[0x80, 0x80];
        assert_eq!(
            read_varint_u32(&mut truncated, "trunc_u32"),
            Err(CodecError::UnexpectedEof {
                context: "trunc_u32",
            })
        );
    }

    #[test]
    fn varint_u64_boundary_roundtrip_and_overflow_rejection() {
        let values = [
            0_u64,
            1,
            127,
            128,
            u64::from(u32::MAX),
            u64::from(u32::MAX) + 1,
            (1_u64 << 56) - 1,
            1_u64 << 56,
            (1_u64 << 63) - 1,
            1_u64 << 63,
            u64::MAX - 1,
            u64::MAX,
        ];

        for v in values {
            let mut buf = Vec::new();
            write_varint_u64(&mut buf, v);
            assert!((1..=10).contains(&buf.len()));

            let mut cursor: &[u8] = &buf;
            assert_eq!(read_varint_u64(&mut cursor, "u64_boundary"), Ok(v));
            assert_eq!(cursor, b"");
        }

        // Exact 10-byte maximum: u64::MAX
        let mut max_cursor: &[u8] = &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01];
        assert_eq!(read_varint_u64(&mut max_cursor, "max_u64"), Ok(u64::MAX));
        assert_eq!(max_cursor, b"");

        // 10th byte overflow bit (0x02)
        let mut overflow_bit: &[u8] = &[0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x02];
        assert_eq!(
            read_varint_u64(&mut overflow_bit, "overflow_u64"),
            Err(CodecError::VarintOverflow)
        );

        // 10th byte continuation bit set (11+ bytes)
        let mut eleven_bytes: &[u8] = &[
            0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x01,
        ];
        assert_eq!(
            read_varint_u64(&mut eleven_bytes, "eleven_bytes"),
            Err(CodecError::VarintOverflow)
        );

        // Empty and truncated mid-varint
        let mut empty: &[u8] = &[];
        assert_eq!(
            read_varint_u64(&mut empty, "empty_u64"),
            Err(CodecError::UnexpectedEof {
                context: "empty_u64",
            })
        );
        let mut truncated: &[u8] = &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
        assert_eq!(
            read_varint_u64(&mut truncated, "trunc_u64"),
            Err(CodecError::UnexpectedEof {
                context: "trunc_u64",
            })
        );
    }

    #[test]
    fn zigzag_varint_i32_and_i64_extremes_roundtrip() {
        let i32_cases = [
            i32::MIN,
            i32::MIN + 1,
            -1_000_000,
            -1,
            0,
            1,
            1_000_000,
            i32::MAX,
        ];
        for v in i32_cases {
            let mut buf = Vec::new();
            write_zigzag_i32(&mut buf, v);
            let mut cursor: &[u8] = &buf;
            assert_eq!(read_zigzag_i32(&mut cursor, "zz_i32"), Ok(v));
            assert_eq!(cursor, b"");
        }

        let i64_cases = [
            i64::MIN,
            i64::MIN + 1,
            -1_733_836_800_000,
            -1,
            0,
            1,
            1_733_836_800_000,
            i64::MAX - 1,
            i64::MAX,
        ];
        for v in i64_cases {
            let mut buf = Vec::new();
            write_zigzag_i64(&mut buf, v);
            let mut cursor: &[u8] = &buf;
            assert_eq!(read_zigzag_i64(&mut cursor, "zz_i64"), Ok(v));
            assert_eq!(cursor, b"");
        }
    }
}
