//! Fixed-point `0.01 pt` quantization, input sanitization, canonical `tilt_packed` bit-field
//! helpers, and overflow-safe 1st/2nd-order delta predictors (`T-025`, `CONTRACTS.md` §5.4).

use crate::codec::header::CodecError;
use crate::codec::varint::{read_zigzag_i64, write_zigzag_i64};

/// Coordinate quantization scale (`0.01 pt` resolution; max rounding error `<= 0.005 pt`).
pub const COORD_SCALE: f32 = 100.0;

/// Width quantization scale (`0.01 pt` resolution; max rounding error `<= 0.005 pt`).
pub const WIDTH_SCALE: f32 = 100.0;

/// Force quantization scale (`u16` `[0..=65535]`; max rounding error `<= 1 / 65535`).
pub const FORCE_SCALE: f32 = 65_535.0;

/// Symmetric page-space coordinate clamp bound (`[-1_000_000.0, 1_000_000.0]` pt).
pub const MAX_ABS_COORD_PT: f32 = 1_000_000.0;

/// Maximum sanitized stroke width (`[0.0, 512.0]` pt).
pub const MAX_WIDTH_PT: f32 = 512.0;

/// Maximum initial `Vec` pre-allocation cap for untrusted point streams (`OOM` `DoS` guard).
const INITIAL_VEC_CAP: usize = 4096;

/// Sanitizes a page-space coordinate: non-finite values (`NaN`, `±Inf`) map to `0.0`,
/// and finite values are clamped to `[-MAX_ABS_COORD_PT, MAX_ABS_COORD_PT]`.
#[must_use]
pub fn sanitize_coord(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(-MAX_ABS_COORD_PT, MAX_ABS_COORD_PT)
    } else {
        0.0
    }
}

/// Sanitizes a stroke width: non-finite values map to `0.0`, and finite values are clamped
/// to `[0.0, MAX_WIDTH_PT]`.
#[must_use]
pub fn sanitize_width(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, MAX_WIDTH_PT)
    } else {
        0.0
    }
}

/// Sanitizes stylus force: non-finite values map to `0.0`, and finite values are clamped
/// to `[0.0, 1.0]`.
#[must_use]
pub fn sanitize_force(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Quantizes a page-space coordinate to signed `0.01 pt` fixed-point units.
#[must_use]
pub fn quantize_coord(v: f32) -> i32 {
    (f64::from(sanitize_coord(v)) * f64::from(COORD_SCALE)).round() as i32
}

/// Dequantizes a signed `0.01 pt` fixed-point coordinate back to `f32` points.
#[must_use]
pub fn dequantize_coord(q: i32) -> f32 {
    (f64::from(q) / f64::from(COORD_SCALE)) as f32
}

/// Quantizes a stroke width to `0.01 pt` fixed-point units (`[0..=51_200]`).
#[must_use]
pub fn quantize_width(v: f32) -> i32 {
    (f64::from(sanitize_width(v)) * f64::from(WIDTH_SCALE)).round() as i32
}

/// Dequantizes a `0.01 pt` fixed-point stroke width back to `f32` points.
#[must_use]
pub fn dequantize_width(q: i32) -> f32 {
    (f64::from(q) / f64::from(WIDTH_SCALE)) as f32
}

/// Quantizes a normalized stylus force `[0.0, 1.0]` to `u16` `[0..=65_535]`.
#[must_use]
pub fn quantize_force(v: f32) -> u16 {
    (f64::from(sanitize_force(v)) * f64::from(FORCE_SCALE)).round() as u16
}

/// Dequantizes a `u16` force value back to `[0.0, 1.0]`.
#[must_use]
pub fn dequantize_force(q: u16) -> f32 {
    (f64::from(q) / f64::from(FORCE_SCALE)) as f32
}

/// Unpacks canonical `StrokePoint::tilt_packed` (`altitude_u10 | azimuth_u11 << 10 | roll_u11 << 21`)
/// matching `ink-math/src/width/mod.rs` into `(alt_u10, az_u11, roll_u11)`.
#[must_use]
pub const fn unpack_tilt_bits(tilt_packed: u32) -> (u16, u16, u16) {
    let alt_u10 = (tilt_packed & 0x03FF) as u16;
    let az_u11 = ((tilt_packed >> 10) & 0x07FF) as u16;
    let roll_u11 = ((tilt_packed >> 21) & 0x07FF) as u16;
    (alt_u10, az_u11, roll_u11)
}

/// Packs quantized `(alt_u10, az_u11, roll_u11)` into canonical `StrokePoint::tilt_packed`
/// (`altitude_u10 | azimuth_u11 << 10 | roll_u11 << 21`), masking each field to its bit width.
#[must_use]
#[allow(clippy::cast_lossless)]
pub const fn pack_tilt_bits(alt_u10: u16, az_u11: u16, roll_u11: u16) -> u32 {
    let alt = (alt_u10 as u32) & 0x03FF;
    let az = (az_u11 as u32) & 0x07FF;
    let roll = (roll_u11 as u32) & 0x07FF;
    alt | (az << 10) | (roll << 21)
}

/// Encodes `values` using a 2nd-order linear predictor (`CONTRACTS.md` §5.4):
/// - `i == 0`: `q[0]`
/// - `i == 1`: `q[1] - q[0]`
/// - `i >= 2`: `q[i] - (2 * q[i - 1] - q[i - 2])`
///
/// Uses `i64` arithmetic internally so extreme `i32` inputs never overflow, while producing
/// bit-identical `ZigZag` `LEB128` bytes for all `i32`-range residuals.
pub fn encode_second_order_i32(values: &[i32], out: &mut Vec<u8>) {
    let mut prev2: i64 = 0;
    let mut prev1: i64 = 0;

    for (i, &v) in values.iter().enumerate() {
        let cur = i64::from(v);
        match i {
            0 => write_zigzag_i64(out, cur),
            1 => write_zigzag_i64(out, cur - prev1),
            _ => {
                let pred = 2 * prev1 - prev2;
                write_zigzag_i64(out, cur - pred);
            }
        }
        prev2 = prev1;
        prev1 = cur;
    }
}

/// Decodes `count` values previously encoded with [`encode_second_order_i32`].
///
/// Caps initial `Vec` allocation to `min(count, 4096, cursor.len())` to prevent `OOM` `DoS` on
/// untrusted inputs, and rejects any `i64` arithmetic overflow or out-of-`i32` reconstructed value
/// with [`CodecError::VarintOverflow`].
pub fn decode_second_order_i32(
    cursor: &mut &[u8],
    count: usize,
    context: &'static str,
) -> Result<Vec<i32>, CodecError> {
    if count == 0 {
        return Ok(Vec::new());
    }

    let mut out = Vec::with_capacity(count.min(INITIAL_VEC_CAP).min(cursor.len()));
    let mut prev2: i64 = 0;
    let mut prev1: i64 = 0;

    for i in 0..count {
        let val_i64 = match i {
            0 => read_zigzag_i64(cursor, context)?,
            1 => {
                let delta = read_zigzag_i64(cursor, context)?;
                prev1.checked_add(delta).ok_or(CodecError::VarintOverflow)?
            }
            _ => {
                let residual = read_zigzag_i64(cursor, context)?;
                let pred = prev1
                    .checked_mul(2)
                    .and_then(|v| v.checked_sub(prev2))
                    .ok_or(CodecError::VarintOverflow)?;
                pred.checked_add(residual)
                    .ok_or(CodecError::VarintOverflow)?
            }
        };

        let val = i32::try_from(val_i64).map_err(|_| CodecError::VarintOverflow)?;
        out.push(val);
        prev2 = prev1;
        prev1 = val_i64;
    }

    Ok(out)
}

/// Encodes `values` using 1st-order delta coding (`i == 0`: `q[0]`, `i >= 1`: `q[i] - q[i - 1]`).
///
/// Uses `i64` arithmetic internally so extreme `i32` inputs never overflow.
pub fn encode_first_order_i32(values: &[i32], out: &mut Vec<u8>) {
    let mut prev: i64 = 0;

    for (i, &v) in values.iter().enumerate() {
        let cur = i64::from(v);
        if i == 0 {
            write_zigzag_i64(out, cur);
        } else {
            write_zigzag_i64(out, cur - prev);
        }
        prev = cur;
    }
}

/// Decodes `count` values previously encoded with [`encode_first_order_i32`].
///
/// Caps initial `Vec` allocation to `min(count, 4096, cursor.len())` and rejects any overflow
/// or out-of-`i32` reconstructed value with [`CodecError::VarintOverflow`].
pub fn decode_first_order_i32(
    cursor: &mut &[u8],
    count: usize,
    context: &'static str,
) -> Result<Vec<i32>, CodecError> {
    if count == 0 {
        return Ok(Vec::new());
    }

    let mut out = Vec::with_capacity(count.min(INITIAL_VEC_CAP).min(cursor.len()));
    let mut prev: i64 = 0;

    for i in 0..count {
        let val_i64 = if i == 0 {
            read_zigzag_i64(cursor, context)?
        } else {
            let delta = read_zigzag_i64(cursor, context)?;
            prev.checked_add(delta).ok_or(CodecError::VarintOverflow)?
        };

        let val = i32::try_from(val_i64).map_err(|_| CodecError::VarintOverflow)?;
        out.push(val);
        prev = val_i64;
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitization_clamps_out_of_range_and_non_finite_values() {
        assert_eq!(sanitize_coord(f32::NAN).to_bits(), 0.0_f32.to_bits());
        assert_eq!(sanitize_coord(f32::INFINITY).to_bits(), 0.0_f32.to_bits());
        assert_eq!(
            sanitize_coord(f32::NEG_INFINITY).to_bits(),
            0.0_f32.to_bits()
        );
        assert!((sanitize_coord(5_000_000.0) - MAX_ABS_COORD_PT).abs() <= f32::EPSILON);
        assert!((sanitize_coord(-5_000_000.0) + MAX_ABS_COORD_PT).abs() <= f32::EPSILON);

        assert_eq!(sanitize_width(f32::NAN).to_bits(), 0.0_f32.to_bits());
        assert_eq!(sanitize_width(f32::INFINITY).to_bits(), 0.0_f32.to_bits());
        assert_eq!(sanitize_width(-10.0).to_bits(), 0.0_f32.to_bits());
        assert!((sanitize_width(999.0) - MAX_WIDTH_PT).abs() <= f32::EPSILON);

        assert_eq!(sanitize_force(f32::NAN).to_bits(), 0.0_f32.to_bits());
        assert_eq!(
            sanitize_force(f32::NEG_INFINITY).to_bits(),
            0.0_f32.to_bits()
        );
        assert_eq!(sanitize_force(-0.5).to_bits(), 0.0_f32.to_bits());
        assert!((sanitize_force(2.5) - 1.0).abs() <= f32::EPSILON);
    }

    #[test]
    fn quantization_error_bounds_match_spec_05() {
        for sample in [
            -1_000_000.0_f32,
            -123.456,
            -0.004,
            0.0,
            1.0,
            2.0,
            314.159,
            1_000_000.0,
        ] {
            let q = quantize_coord(sample);
            let dq = dequantize_coord(q);
            assert!(
                (sample - dq).abs() <= 0.005_01,
                "coord error exceeded 0.005 pt for {sample}: dq={dq}"
            );
        }
        assert_eq!(quantize_coord(1.0), 100);
        assert_eq!(quantize_coord(2.0), 200);

        for w in [0.0_f32, 0.25, 0.50, 2.753, 18.999, 512.0] {
            let q = quantize_width(w);
            let dq = dequantize_width(q);
            assert!(
                (w - dq).abs() <= 0.005_01,
                "width error exceeded 0.005 pt for {w}: dq={dq}"
            );
        }
        assert_eq!(quantize_width(0.50), 50);

        for f in [0.0_f32, 0.001, 0.123_45, 0.5, 0.999_9, 1.0] {
            let q = quantize_force(f);
            let dq = dequantize_force(q);
            assert!(
                (f - dq).abs() <= (1.0 / 65_535.0) + 1e-7,
                "force error exceeded 1/65535 for {f}: dq={dq}"
            );
        }
        assert_eq!(quantize_force(0.0), 0);
        assert_eq!(quantize_force(1.0), u16::MAX);
    }

    #[test]
    fn tilt_packed_bit_layout_matches_ink_math_canon() {
        // Canonical layout: altitude_u10 | (azimuth_u11 << 10) | (roll_u11 << 21)
        let alt: u16 = 0x03AB; // 10 bits
        let az: u16 = 0x05CD; // 11 bits
        let roll: u16 = 0x06EF; // 11 bits
        let expected = u32::from(alt) | (u32::from(az) << 10) | (u32::from(roll) << 21);

        let packed = pack_tilt_bits(alt, az, roll);
        assert_eq!(packed, expected);
        assert_eq!(unpack_tilt_bits(packed), (alt, az, roll));

        // Exhaustive boundary masks
        assert_eq!(pack_tilt_bits(0x03FF, 0x07FF, 0x07FF), u32::MAX);
        assert_eq!(unpack_tilt_bits(u32::MAX), (1023, 2047, 2047));
        assert_eq!(pack_tilt_bits(0, 0, 0), 0);
        assert_eq!(unpack_tilt_bits(0), (0, 0, 0));

        // Excess upper bits are masked safely
        assert_eq!(pack_tilt_bits(u16::MAX, u16::MAX, u16::MAX), u32::MAX);
    }

    #[test]
    fn second_order_predictor_matches_golden_vector_and_constant_velocity() {
        // Golden vector 1-point columns: x=100 -> [0xC8, 0x01], y=200 -> [0x90, 0x03]
        let mut x_buf = Vec::new();
        encode_second_order_i32(&[100], &mut x_buf);
        assert_eq!(x_buf, [0xC8, 0x01]);

        let mut y_buf = Vec::new();
        encode_second_order_i32(&[200], &mut y_buf);
        assert_eq!(y_buf, [0x90, 0x03]);

        // Constant velocity sequence: 100, 110, 120, 130, 140
        // Residuals: q0=100, d1=10, r2=0, r3=0, r4=0
        let seq = [100, 110, 120, 130, 140];
        let mut buf = Vec::new();
        encode_second_order_i32(&seq, &mut buf);
        // 100->zz 200=[0xC8,0x01], 10->zz 20=[0x14], 0->[0x00] x3
        assert_eq!(buf, [0xC8, 0x01, 0x14, 0x00, 0x00, 0x00]);

        let mut cursor: &[u8] = &buf;
        let decoded = decode_second_order_i32(&mut cursor, seq.len(), "const_vel")
            .expect("decode constant velocity");
        assert_eq!(decoded, seq);
        assert_eq!(cursor, b"");
    }

    #[test]
    fn first_and_second_order_handle_empty_single_and_extreme_i32_values() {
        let cases: &[&[i32]] = &[
            &[],
            &[0],
            &[-1],
            &[i32::MIN],
            &[i32::MAX],
            &[i32::MIN, i32::MAX],
            &[i32::MAX, i32::MIN],
            &[i32::MIN, i32::MAX, i32::MIN, i32::MAX],
            &[-100_000_000, 100_000_000, -100_000_000, 0, 42],
        ];

        for &case in cases {
            let mut buf2 = Vec::new();
            encode_second_order_i32(case, &mut buf2);
            let mut c2: &[u8] = &buf2;
            let dec2 =
                decode_second_order_i32(&mut c2, case.len(), "2nd").expect("2nd-order roundtrip");
            assert_eq!(dec2, case);
            assert_eq!(c2, b"");

            let mut buf1 = Vec::new();
            encode_first_order_i32(case, &mut buf1);
            let mut c1: &[u8] = &buf1;
            let dec1 =
                decode_first_order_i32(&mut c1, case.len(), "1st").expect("1st-order roundtrip");
            assert_eq!(dec1, case);
            assert_eq!(c1, b"");
        }
    }

    #[test]
    fn decoders_reject_out_of_i32_reconstructed_values_and_forged_counts() {
        // Reconstructed value > i32::MAX via 1st-order delta
        let mut overflow_1st = Vec::new();
        write_zigzag_i64(&mut overflow_1st, i64::from(i32::MAX));
        write_zigzag_i64(&mut overflow_1st, 1);
        let mut c1: &[u8] = &overflow_1st;
        assert_eq!(
            decode_first_order_i32(&mut c1, 2, "overflow_1st"),
            Err(CodecError::VarintOverflow)
        );

        // Reconstructed value < i32::MIN via 2nd-order predictor
        let mut overflow_2nd = Vec::new();
        write_zigzag_i64(&mut overflow_2nd, 0);
        write_zigzag_i64(&mut overflow_2nd, i64::from(i32::MIN));
        write_zigzag_i64(&mut overflow_2nd, 0); // pred = 2 * i32::MIN < i32::MIN
        let mut c2: &[u8] = &overflow_2nd;
        assert_eq!(
            decode_second_order_i32(&mut c2, 3, "overflow_2nd"),
            Err(CodecError::VarintOverflow)
        );

        // Forged huge count on tiny input must return UnexpectedEof without OOM
        let tiny = [0x00_u8, 0x00];
        let mut c_huge: &[u8] = &tiny;
        assert_eq!(
            decode_second_order_i32(&mut c_huge, 100_000_000, "huge_count"),
            Err(CodecError::UnexpectedEof {
                context: "huge_count",
            })
        );
    }
}
