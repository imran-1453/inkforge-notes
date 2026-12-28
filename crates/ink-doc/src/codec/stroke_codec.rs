//! Structure-of-Arrays (`SoA`) binary stroke codec (`INKS` v1 & `INKB` v1 + `Zstd`).
//!
//! Implements `docs/CONTRACTS.md` §5.4 and `docs/specs/05_document_format_storage_and_undo.md`
//! (`T-025`) with:
//! - 2nd-order linear prediction for `(x, y)` coordinates (`0.01 pt` fixed-point)
//! - 1st-order deltas for `width`, `force`, `altitude_u10`, `azimuth_u11`, `roll_u11`, `opacity`
//! - Bit-exact `dt_micros` unsigned `LEB128` column for audio-ink synchronization (`T-037`)
//! - Selective channel elision for vector pens (`WIDTH | AUDIO_OFFSET` only)
//! - OOM `DoS` guards (bounded initial allocations, remaining-byte checks, 64 MiB `Zstd` cap)

use std::io::{Read, Write};

use ink_contracts::{decode_brush_blob, StrokePoint, BRUSH_BLOB_V1_LEN};

use crate::codec::header::{
    validate_brush_config, BrushKind, ChannelMask, CodecError, InkbBatchHeader, InksStrokeHeader,
    StrokeRecord, INKB_BATCH_VERSION_V1, INKB_BATCH_VERSION_V2, MAX_DECOMPRESSED_BLOB_BYTES,
    MAX_POINTS_PER_STROKE, MAX_STROKES_PER_BLOB,
};
use crate::codec::quantize::{
    dequantize_coord, dequantize_force, dequantize_width, pack_tilt_bits, quantize_coord,
    quantize_force, quantize_width, unpack_tilt_bits, MAX_ABS_COORD_PT, MAX_WIDTH_PT,
};
use crate::codec::varint::{
    read_varint_u32, read_varint_u64, read_zigzag_i32, read_zigzag_i64, write_varint_u32,
    write_varint_u64, write_zigzag_i32, write_zigzag_i64, zigzag_decode_i32,
};

/// Upper bound on initial `Vec::with_capacity` allocations from untrusted counts (OOM `DoS` guard).
const INITIAL_ALLOC_CAP: usize = 4096;

/// Maximum valid quantized width (`MAX_WIDTH_PT = 512.0` at `0.01 pt` resolution).
const MAX_WIDTH_QUANTIZED: i64 = 51_200;

/// Maximum valid quantized `altitude_u10` (`(1 << 10) - 1`).
const MAX_ALTITUDE_U10: i64 = 1_023;

/// Maximum valid quantized `azimuth_u11` (`(1 << 11) - 1`).
const MAX_AZIMUTH_U11: i64 = 2_047;

/// Maximum valid quantized `roll_u11` (`(1 << 11) - 1`).
const MAX_ROLL_U11: i64 = 2_047;

/// Fixed prefix size of an `INKB` stroke entry: `id` (16 B) + `brush` (1 B) + `shape_flags` (1 B)
/// + `color_rgba8` (4 B).
const INKB_ENTRY_FIXED_PREFIX_BYTES: usize = 22;

/// Minimum serialized byte size of a valid `INKB` v1 stroke entry:
/// 22 B fixed prefix + 4 minimum 1-byte varints (`base_width_c01`, `created_at_ms`,
/// `author_replica`, `inks_len`) + 7 B minimum `INKS` stream (6 B header + 1 B `point_count`).
const MIN_INKB_V1_STROKE_ENTRY_BYTES: usize = 33;

/// Minimum serialized byte size of a valid `INKB` v2 stroke entry (`33 + 49 = 82` bytes).
const MIN_INKB_V2_STROKE_ENTRY_BYTES: usize = MIN_INKB_V1_STROKE_ENTRY_BYTES + BRUSH_BLOB_V1_LEN;

/// Encodes a single stroke's [`StrokePoint`] sequence into the canonical `INKS` v1 binary stream
/// (`docs/CONTRACTS.md` §5.4).
///
/// Column order when `points` is non-empty:
/// 1. `x_deltas` (2nd-order linear prediction, `0.01 pt`, `ZigZag` varint)
/// 2. `y_deltas` (2nd-order linear prediction, `0.01 pt`, `ZigZag` varint)
/// 3. `width_deltas` (`ChannelMask::WIDTH`, 1st-order delta, `0.01 pt`, `ZigZag` varint)
/// 4. `dt_micros` (`ChannelMask::AUDIO_OFFSET`, raw `u32` `LEB128` varint)
/// 5. `force` (`ChannelMask::FORCE`, `u16` 1st-order delta, `ZigZag` varint)
/// 6. `altitude_u10` then `azimuth_u11` (`ChannelMask::TILT_AZIMUTH`, 1st-order `ZigZag` varint)
/// 7. `roll_u11` (`ChannelMask::ROLL`, 1st-order `ZigZag` varint)
/// 8. `opacity` (`ChannelMask::OPACITY`, `u8` 1st-order `ZigZag` varint; defaults to `255` if `None`)
pub fn encode_stroke_points_inks(
    points: &[StrokePoint],
    channel_mask: ChannelMask,
    point_opacities: Option<&[u8]>,
) -> Result<Vec<u8>, CodecError> {
    let mut out = Vec::with_capacity(16 + points.len().min(INITIAL_ALLOC_CAP).saturating_mul(4));
    encode_stroke_points_inks_into(points, channel_mask, point_opacities, &mut out)?;
    Ok(out)
}

/// Internal zero-reallocating helper that appends a canonical `INKS` v1 stream to `out`.
fn encode_stroke_points_inks_into(
    points: &[StrokePoint],
    channel_mask: ChannelMask,
    point_opacities: Option<&[u8]>,
    out: &mut Vec<u8>,
) -> Result<(), CodecError> {
    let valid_mask = channel_mask.validate()?;
    if points.len() > MAX_POINTS_PER_STROKE as usize {
        return Err(CodecError::LimitExceeded(
            "point_count exceeds MAX_POINTS_PER_STROKE",
        ));
    }

    if let Some(opacities) = point_opacities {
        if opacities.len() != points.len() {
            return Err(CodecError::InvalidInput("point_opacities length mismatch"));
        }
    }

    let header = InksStrokeHeader::new(valid_mask)?;
    header.encode(out);
    write_varint_u32(out, points.len() as u32);

    if points.is_empty() {
        return Ok(());
    }

    // 1. x_deltas (2nd-order linear prediction, 0.01 pt)
    encode_second_order_iter(points.iter().map(|pt| quantize_coord(pt.x)), out);

    // 2. y_deltas (2nd-order linear prediction, 0.01 pt)
    encode_second_order_iter(points.iter().map(|pt| quantize_coord(pt.y)), out);

    // 3. width_deltas (bit0: WIDTH, 1st-order delta, 0.01 pt)
    if valid_mask.has(ChannelMask::WIDTH) {
        encode_first_order_iter(points.iter().map(|pt| quantize_width(pt.width)), out);
    }

    // 4. dt_micros (bit5: AUDIO_OFFSET, unsigned LEB128 u32)
    if valid_mask.has(ChannelMask::AUDIO_OFFSET) {
        for pt in points {
            write_varint_u32(out, pt.dt_micros);
        }
    }

    // 5. force (bit1: FORCE, u16 1st-order delta)
    if valid_mask.has(ChannelMask::FORCE) {
        encode_first_order_iter(
            points.iter().map(|pt| i32::from(quantize_force(pt.force))),
            out,
        );
    }

    // 6. tilt_azimuth (bit2: TILT_AZIMUTH -> altitude_u10 then azimuth_u11)
    if valid_mask.has(ChannelMask::TILT_AZIMUTH) {
        encode_first_order_iter(
            points
                .iter()
                .map(|pt| i32::from(unpack_tilt_bits(pt.tilt_packed).0)),
            out,
        );
        encode_first_order_iter(
            points
                .iter()
                .map(|pt| i32::from(unpack_tilt_bits(pt.tilt_packed).1)),
            out,
        );
    }

    // 7. roll (bit3: ROLL -> roll_u11)
    if valid_mask.has(ChannelMask::ROLL) {
        encode_first_order_iter(
            points
                .iter()
                .map(|pt| i32::from(unpack_tilt_bits(pt.tilt_packed).2)),
            out,
        );
    }

    // 8. opacity (bit4: OPACITY -> u8 1st-order delta; defaults to 255 if None)
    if valid_mask.has(ChannelMask::OPACITY) {
        match point_opacities {
            Some(opacities) => {
                encode_first_order_iter(opacities.iter().map(|&op| i32::from(op)), out);
            }
            None => {
                encode_first_order_iter(std::iter::repeat_n(255_i32, points.len()), out);
            }
        }
    }

    Ok(())
}

/// Decodes a canonical `INKS` v1 binary stream back into its [`ChannelMask`], [`StrokePoint`]
/// vector, and optional per-point opacity vector.
///
/// Omitted channels are reconstructed as zero (`0.0` / `0`), out-of-range deltas return
/// [`CodecError::LimitExceeded`], and trailing unread bytes are rejected.
#[allow(clippy::type_complexity)]
pub fn decode_stroke_points_inks(
    raw_inks: &[u8],
) -> Result<(ChannelMask, Vec<StrokePoint>, Option<Vec<u8>>), CodecError> {
    let (header, mut cursor) = InksStrokeHeader::decode(raw_inks)?;
    let channel_mask = ChannelMask(header.channel_mask);

    let point_count_u32 = read_varint_u32(&mut cursor, "point_count")?;
    if point_count_u32 > MAX_POINTS_PER_STROKE {
        return Err(CodecError::LimitExceeded(
            "point_count exceeds MAX_POINTS_PER_STROKE",
        ));
    }
    let point_count = point_count_u32 as usize;

    if point_count == 0 {
        if !cursor.is_empty() {
            return Err(CodecError::LimitExceeded("trailing bytes in INKS stream"));
        }
        let opacities = channel_mask.has(ChannelMask::OPACITY).then(Vec::new);
        return Ok((channel_mask, Vec::new(), opacities));
    }

    // OOM DoS guard: each point consumes at least `min_bytes_per_point(mask) >= 2` bytes.
    let min_bytes = min_bytes_per_point(channel_mask);
    if point_count > cursor.len() / min_bytes {
        return Err(CodecError::UnexpectedEof {
            context: "INKS point columns",
        });
    }

    // 1. x_deltas (2nd-order linear prediction) — allocates points incrementally with capped seed.
    let mut points = Vec::with_capacity(point_count.min(INITIAL_ALLOC_CAP));
    decode_x_column(&mut cursor, point_count, &mut points)?;

    // 2. y_deltas (2nd-order linear prediction)
    decode_y_column(&mut cursor, &mut points)?;

    // 3..8. Optional channels in canonical CONTRACTS.md §5.4 order.
    let point_opacities = decode_optional_channels(&mut cursor, channel_mask, &mut points)?;

    if !cursor.is_empty() {
        return Err(CodecError::LimitExceeded("trailing bytes in INKS stream"));
    }

    Ok((channel_mask, points, point_opacities))
}

fn decode_optional_channels(
    cursor: &mut &[u8],
    channel_mask: ChannelMask,
    points: &mut [StrokePoint],
) -> Result<Option<Vec<u8>>, CodecError> {
    let point_count = points.len();

    // 3. width_deltas (bit0: WIDTH)
    if channel_mask.has(ChannelMask::WIDTH) {
        let mut prev: i64 = 0;
        for (idx, pt) in points.iter_mut().enumerate() {
            let delta = i64::from(read_zigzag_i32_fast(cursor, "width_deltas")?);
            let current = if idx == 0 { delta } else { prev + delta };
            if !(0..=MAX_WIDTH_QUANTIZED).contains(&current) {
                return Err(CodecError::LimitExceeded("width_deltas out of range"));
            }
            pt.width = dequantize_width(current as i32);
            prev = current;
        }
    }

    // 4. dt_micros (bit5: AUDIO_OFFSET)
    if channel_mask.has(ChannelMask::AUDIO_OFFSET) {
        for pt in points.iter_mut() {
            pt.dt_micros = read_varint_u32_fast(cursor, "dt_micros")?;
        }
    }

    // 5. force (bit1: FORCE)
    if channel_mask.has(ChannelMask::FORCE) {
        decode_first_order_checked(
            cursor,
            point_count,
            0,
            i64::from(u16::MAX),
            "force_deltas",
            "force out of range",
            |idx, val| {
                if let Some(pt) = points.get_mut(idx) {
                    pt.force = dequantize_force(val as u16);
                }
            },
        )?;
    }

    // 6. tilt_azimuth (bit2: TILT_AZIMUTH -> altitude_u10 then azimuth_u11)
    if channel_mask.has(ChannelMask::TILT_AZIMUTH) {
        decode_first_order_checked(
            cursor,
            point_count,
            0,
            MAX_ALTITUDE_U10,
            "altitude_u10",
            "altitude_u10 out of range",
            |idx, val| {
                if let Some(pt) = points.get_mut(idx) {
                    pt.tilt_packed = pack_tilt_bits(val as u16, 0, 0);
                }
            },
        )?;
        decode_first_order_checked(
            cursor,
            point_count,
            0,
            MAX_AZIMUTH_U11,
            "azimuth_u11",
            "azimuth_u11 out of range",
            |idx, val| {
                if let Some(pt) = points.get_mut(idx) {
                    let (altitude, _, _) = unpack_tilt_bits(pt.tilt_packed);
                    pt.tilt_packed = pack_tilt_bits(altitude, val as u16, 0);
                }
            },
        )?;
    }

    // 7. roll (bit3: ROLL -> roll_u11)
    if channel_mask.has(ChannelMask::ROLL) {
        decode_first_order_checked(
            cursor,
            point_count,
            0,
            MAX_ROLL_U11,
            "roll_u11",
            "roll_u11 out of range",
            |idx, val| {
                if let Some(pt) = points.get_mut(idx) {
                    let (altitude, azimuth, _) = unpack_tilt_bits(pt.tilt_packed);
                    pt.tilt_packed = pack_tilt_bits(altitude, azimuth, val as u16);
                }
            },
        )?;
    }

    // 8. opacity (bit4: OPACITY)
    if channel_mask.has(ChannelMask::OPACITY) {
        let mut opacities = Vec::with_capacity(point_count.min(INITIAL_ALLOC_CAP));
        decode_first_order_checked(
            cursor,
            point_count,
            0,
            i64::from(u8::MAX),
            "opacity_deltas",
            "opacity out of range",
            |_, val| {
                opacities.push(val as u8);
            },
        )?;
        Ok(Some(opacities))
    } else {
        Ok(None)
    }
}

/// Encodes a batch of [`StrokeRecord`]s into the raw (uncompressed) canonical `INKB` v2
/// binary envelope (`CONTRACTS.md` §5.4 & §5.5).
///
/// Every stroke MUST carry a valid, consistent 49-byte `brush_blob`; missing or inconsistent
/// inputs return [`CodecError::MissingBrushBlob`] or [`CodecError::InvalidBrushInput`]
/// (mapping to `InkCoreError::InvalidArgument`).
pub fn encode_strokes_inkb(strokes: &[StrokeRecord]) -> Result<Vec<u8>, CodecError> {
    if strokes.len() > MAX_STROKES_PER_BLOB as usize {
        return Err(CodecError::LimitExceeded(
            "stroke_count exceeds MAX_STROKES_PER_BLOB",
        ));
    }

    let header = InkbBatchHeader::new_v2(strokes.len() as u32)?;
    let mut inkb_buf =
        Vec::with_capacity(10 + strokes.len().min(INITIAL_ALLOC_CAP).saturating_mul(112));
    header.encode(&mut inkb_buf);

    let mut inks_scratch = Vec::with_capacity(256);

    for stroke in strokes {
        let Some(blob_bytes) = stroke.brush_blob else {
            return Err(CodecError::MissingBrushBlob);
        };
        if !stroke.base_width_pt.is_finite()
            || !(0.0..=MAX_WIDTH_PT).contains(&stroke.base_width_pt)
        {
            return Err(CodecError::InvalidBrushInput(format!(
                "stroke base_width_pt out of range 0.0..={MAX_WIDTH_PT}: {}",
                stroke.base_width_pt
            )));
        }

        let cfg = decode_brush_blob(&blob_bytes)
            .map_err(|err| CodecError::InvalidBrushInput(err.to_string()))?;
        let blob_brush = validate_brush_config(&cfg).map_err(CodecError::InvalidBrushInput)?;
        if blob_brush != stroke.brush {
            return Err(CodecError::InvalidBrushInput(format!(
                "brush_blob brush_kind {} does not match stroke brush {}",
                cfg.brush_kind, stroke.brush as u8
            )));
        }
        if cfg.rgba_packed != stroke.color_rgba8 {
            return Err(CodecError::InvalidBrushInput(format!(
                "brush_blob rgba_packed {:#010x} does not match stroke color_rgba8 {:#010x}",
                cfg.rgba_packed, stroke.color_rgba8
            )));
        }
        let cfg_width_q = quantize_width(cfg.base_width);
        let stroke_width_q = quantize_width(stroke.base_width_pt);
        if cfg_width_q != stroke_width_q {
            return Err(CodecError::InvalidBrushInput(format!(
                "brush_blob quantized width {cfg_width_q} does not match stroke quantized width {stroke_width_q}"
            )));
        }

        inkb_buf.extend_from_slice(&stroke.id);
        inkb_buf.push(cfg.brush_kind);
        inkb_buf.push(stroke.shape_flags);
        inkb_buf.extend_from_slice(&cfg.rgba_packed.to_le_bytes());

        write_varint_u32(&mut inkb_buf, cfg_width_q as u32);
        write_zigzag_i64(&mut inkb_buf, stroke.created_at_ms);
        write_varint_u64(&mut inkb_buf, stroke.author_replica);
        inkb_buf.extend_from_slice(&blob_bytes);

        let range = -MAX_ABS_COORD_PT..=MAX_ABS_COORD_PT;
        if stroke
            .points
            .iter()
            .any(|point| !range.contains(&point.x) || !range.contains(&point.y))
        {
            return Err(CodecError::InvalidInput(
                "stroke coordinate outside codec range",
            ));
        }
        inks_scratch.clear();
        encode_stroke_points_inks_into(
            &stroke.points,
            ChannelMask::for_brush(blob_brush),
            stroke.point_opacities.as_deref(),
            &mut inks_scratch,
        )?;

        let inks_len = u32::try_from(inks_scratch.len())
            .map_err(|_| CodecError::LimitExceeded("INKS stream length exceeds u32::MAX"))?;
        write_varint_u32(&mut inkb_buf, inks_len);
        if inkb_buf.len().saturating_add(inks_scratch.len()) > MAX_DECOMPRESSED_BLOB_BYTES {
            return Err(CodecError::LimitExceeded(
                "encoded INKB blob exceeds MAX_DECOMPRESSED_BLOB_BYTES",
            ));
        }
        inkb_buf.extend_from_slice(&inks_scratch);
        if inkb_buf.len() > MAX_DECOMPRESSED_BLOB_BYTES {
            return Err(CodecError::LimitExceeded(
                "encoded INKB blob exceeds MAX_DECOMPRESSED_BLOB_BYTES",
            ));
        }
    }

    if inkb_buf.len() > MAX_DECOMPRESSED_BLOB_BYTES {
        return Err(CodecError::LimitExceeded(
            "encoded INKB blob exceeds MAX_DECOMPRESSED_BLOB_BYTES",
        ));
    }

    Ok(inkb_buf)
}

/// Decodes a raw (uncompressed) `INKB` v1 or v2 stroke batch envelope (`CONTRACTS.md` §5.4 & §5.5).
///
/// - `INKB` v1 yields `brush_blob: None` and quantized `base_width_pt`.
/// - `INKB` v2 validates every 49-byte `brush_blob` and its consistency with header fields; any
///   corruption or mismatch rejects the entire batch with [`CodecError::InvalidBrushBlob`]
///   (`InkCoreError::CorruptPackage`) and NEVER falls back to v1 defaults.
pub fn decode_strokes_inkb(raw_inkb: &[u8]) -> Result<Vec<StrokeRecord>, CodecError> {
    if raw_inkb.len() > MAX_DECOMPRESSED_BLOB_BYTES {
        return Err(CodecError::LimitExceeded(
            "raw INKB exceeds MAX_DECOMPRESSED_BLOB_BYTES",
        ));
    }
    let (header, mut cursor) = InkbBatchHeader::decode(raw_inkb)?;
    let stroke_count = header.stroke_count as usize;

    let min_entry_bytes = match header.batch_version {
        INKB_BATCH_VERSION_V1 => MIN_INKB_V1_STROKE_ENTRY_BYTES,
        INKB_BATCH_VERSION_V2 => MIN_INKB_V2_STROKE_ENTRY_BYTES,
        other => return Err(CodecError::UnsupportedVersion(other)),
    };

    // OOM DoS guard: each valid stroke record requires at least min_entry_bytes.
    if stroke_count > cursor.len() / min_entry_bytes {
        return Err(CodecError::UnexpectedEof {
            context: "INKB stroke entries",
        });
    }

    let mut strokes = Vec::with_capacity(stroke_count.min(INITIAL_ALLOC_CAP));

    for _ in 0..stroke_count {
        if cursor.len() < INKB_ENTRY_FIXED_PREFIX_BYTES {
            return Err(CodecError::UnexpectedEof {
                context: "INKB stroke metadata",
            });
        }
        let (prefix, rest) = cursor.split_at(INKB_ENTRY_FIXED_PREFIX_BYTES);
        cursor = rest;

        let mut id = [0u8; 16];
        id.copy_from_slice(prefix.get(0..16).ok_or(CodecError::UnexpectedEof {
            context: "stroke id",
        })?);
        let brush_byte = *prefix.get(16).ok_or(CodecError::UnexpectedEof {
            context: "brush kind",
        })?;
        let brush = BrushKind::try_from(brush_byte)?;
        let shape_flags = *prefix.get(17).ok_or(CodecError::UnexpectedEof {
            context: "shape_flags",
        })?;
        let mut color_bytes = [0u8; 4];
        color_bytes.copy_from_slice(prefix.get(18..22).ok_or(CodecError::UnexpectedEof {
            context: "color_rgba8",
        })?);
        let color_rgba8 = u32::from_le_bytes(color_bytes);

        let base_width_c01 = read_varint_u32(&mut cursor, "base_width_c01")?;
        if i64::from(base_width_c01) > MAX_WIDTH_QUANTIZED {
            return Err(CodecError::LimitExceeded("base_width_c01 out of range"));
        }

        let created_at_ms = read_zigzag_i64(&mut cursor, "created_at_ms")?;
        let author_replica = read_varint_u64(&mut cursor, "author_replica")?;

        let (brush_blob, base_width_pt) = if header.batch_version == INKB_BATCH_VERSION_V2 {
            decode_v2_brush_blob(&mut cursor, brush, color_rgba8, base_width_c01)?
        } else {
            (None, dequantize_width(base_width_c01.cast_signed()))
        };

        let inks_len_u32 = read_varint_u32(&mut cursor, "inks_len")?;
        let inks_len = inks_len_u32 as usize;
        if inks_len > cursor.len() {
            return Err(CodecError::UnexpectedEof {
                context: "INKS payload slice",
            });
        }
        let (inks_bytes, after_inks) = cursor.split_at(inks_len);
        cursor = after_inks;

        let (mask, points, point_opacities) = decode_stroke_points_inks(inks_bytes)?;
        if mask != ChannelMask::for_brush(brush) {
            return Err(CodecError::InvalidChannelMask(mask.0));
        }

        strokes.push(StrokeRecord {
            id,
            brush,
            color_rgba8,
            base_width_pt,
            created_at_ms,
            author_replica,
            shape_flags,
            brush_blob,
            points,
            point_opacities,
        });
    }

    if !cursor.is_empty() {
        return Err(CodecError::LimitExceeded("trailing bytes in INKB payload"));
    }

    Ok(strokes)
}

#[allow(clippy::type_complexity)]
fn decode_v2_brush_blob(
    cursor: &mut &[u8],
    header_brush: BrushKind,
    header_color: u32,
    header_width_c01: u32,
) -> Result<(Option<[u8; BRUSH_BLOB_V1_LEN]>, f32), CodecError> {
    let Some((blob_ref, after_blob)) = cursor.split_first_chunk::<BRUSH_BLOB_V1_LEN>() else {
        return Err(CodecError::UnexpectedEof {
            context: "INKB v2 brush_blob",
        });
    };
    *cursor = after_blob;
    let blob_bytes = *blob_ref;

    let cfg = decode_brush_blob(&blob_bytes)
        .map_err(|err| CodecError::InvalidBrushBlob(err.to_string()))?;
    let blob_brush = validate_brush_config(&cfg).map_err(CodecError::InvalidBrushBlob)?;
    if blob_brush != header_brush {
        return Err(CodecError::InvalidBrushBlob(format!(
            "brush_blob brush_kind {} does not match header brush {}",
            cfg.brush_kind, header_brush as u8
        )));
    }
    if cfg.rgba_packed != header_color {
        return Err(CodecError::InvalidBrushBlob(format!(
            "brush_blob rgba_packed {:#010x} does not match header color_rgba8 {:#010x}",
            cfg.rgba_packed, header_color
        )));
    }
    if quantize_width(cfg.base_width) != header_width_c01.cast_signed() {
        return Err(CodecError::InvalidBrushBlob(format!(
            "brush_blob quantized width {} does not match header base_width_c01 {}",
            quantize_width(cfg.base_width),
            header_width_c01
        )));
    }
    Ok((Some(blob_bytes), cfg.base_width))
}

/// Encodes a batch of [`StrokeRecord`]s into the canonical `INKB` v2 binary envelope and
/// compresses it with `Zstd` (`include_checksum(true)` for `xxHash64` frame integrity).
pub fn encode_strokes_zstd(
    strokes: &[StrokeRecord],
    zstd_level: i32,
) -> Result<Vec<u8>, CodecError> {
    let inkb_buf = encode_strokes_inkb(strokes)?;

    let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), zstd_level)
        .map_err(|err| CodecError::Zstd(err.to_string()))?;
    encoder
        .include_checksum(true)
        .map_err(|err| CodecError::Zstd(err.to_string()))?;
    encoder
        .set_pledged_src_size(Some(inkb_buf.len() as u64))
        .map_err(|err| CodecError::Zstd(err.to_string()))?;
    encoder
        .write_all(&inkb_buf)
        .map_err(|err| CodecError::Zstd(err.to_string()))?;
    encoder
        .finish()
        .map_err(|err| CodecError::Zstd(err.to_string()))
}

/// Decompresses a `Zstd`-framed `INKB` v1 or v2 stroke batch (capped at `64 MiB` against
/// decompression bombs) and decodes all contained [`StrokeRecord`] entries.
pub fn decode_strokes_zstd(compressed: &[u8]) -> Result<Vec<StrokeRecord>, CodecError> {
    let decoder = zstd::stream::read::Decoder::with_buffer(compressed)
        .map_err(|err| CodecError::Zstd(err.to_string()))?;
    let cap_plus_one = (MAX_DECOMPRESSED_BLOB_BYTES as u64).saturating_add(1);
    let mut limited = decoder.take(cap_plus_one);
    let mut decompressed = Vec::with_capacity(compressed.len().saturating_mul(4).min(262_144));
    limited
        .read_to_end(&mut decompressed)
        .map_err(|err| CodecError::Zstd(err.to_string()))?;

    if decompressed.len() > MAX_DECOMPRESSED_BLOB_BYTES {
        return Err(CodecError::LimitExceeded(
            "decompressed INKB blob exceeds MAX_DECOMPRESSED_BLOB_BYTES",
        ));
    }

    decode_strokes_inkb(&decompressed)
}

#[inline]
const fn min_bytes_per_point(mask: ChannelMask) -> usize {
    let mut bytes = 2; // x_deltas + y_deltas (each >= 1 byte)
    if mask.has(ChannelMask::WIDTH) {
        bytes += 1;
    }
    if mask.has(ChannelMask::AUDIO_OFFSET) {
        bytes += 1;
    }
    if mask.has(ChannelMask::FORCE) {
        bytes += 1;
    }
    if mask.has(ChannelMask::TILT_AZIMUTH) {
        bytes += 2; // altitude_u10 + azimuth_u11
    }
    if mask.has(ChannelMask::ROLL) {
        bytes += 1;
    }
    if mask.has(ChannelMask::OPACITY) {
        bytes += 1;
    }
    bytes
}

#[inline]
fn encode_second_order_iter(iter: impl Iterator<Item = i32>, out: &mut Vec<u8>) {
    let mut prev1: i64 = 0;
    let mut prev2: i64 = 0;
    for (idx, value) in iter.enumerate() {
        let current = i64::from(value);
        let residual = match idx {
            0 => current,
            1 => current - prev1,
            _ => current - (2 * prev1 - prev2),
        };
        write_zigzag_i32(out, residual as i32);
        prev2 = prev1;
        prev1 = current;
    }
}

#[inline]
fn encode_first_order_iter(iter: impl Iterator<Item = i32>, out: &mut Vec<u8>) {
    let mut prev: i64 = 0;
    for (idx, value) in iter.enumerate() {
        let current = i64::from(value);
        let delta = if idx == 0 { current } else { current - prev };
        write_zigzag_i32(out, delta as i32);
        prev = current;
    }
}

#[inline]
fn read_zigzag_i32_fast(cursor: &mut &[u8], context: &'static str) -> Result<i32, CodecError> {
    if let Some((&b, rest)) = cursor.split_first() {
        if b < 0x80 {
            *cursor = rest;
            return Ok(zigzag_decode_i32(u32::from(b)));
        }
    }
    read_zigzag_i32(cursor, context)
}

#[inline]
fn read_varint_u32_fast(cursor: &mut &[u8], context: &'static str) -> Result<u32, CodecError> {
    if let Some((&b0, rest0)) = cursor.split_first() {
        if b0 < 0x80 {
            *cursor = rest0;
            return Ok(u32::from(b0));
        }
        if let Some((&b1, rest1)) = rest0.split_first() {
            if b1 < 0x80 {
                *cursor = rest1;
                return Ok(u32::from(b0 & 0x7F) | (u32::from(b1) << 7));
            }
        }
    }
    read_varint_u32(cursor, context)
}

#[inline]
fn decode_x_column(
    cursor: &mut &[u8],
    point_count: usize,
    points: &mut Vec<StrokePoint>,
) -> Result<(), CodecError> {
    let mut prev1: i64 = 0;
    let mut prev2: i64 = 0;
    for idx in 0..point_count {
        let residual = i64::from(read_zigzag_i32_fast(cursor, "x_deltas")?);
        let current = match idx {
            0 => residual,
            1 => prev1 + residual,
            _ => (2 * prev1 - prev2) + residual,
        };
        let quantized = i32::try_from(current).map_err(|_| CodecError::VarintOverflow)?;
        points.push(StrokePoint {
            x: dequantize_coord(quantized),
            ..StrokePoint::default()
        });
        prev2 = prev1;
        prev1 = current;
    }
    Ok(())
}

#[inline]
fn decode_y_column(cursor: &mut &[u8], points: &mut [StrokePoint]) -> Result<(), CodecError> {
    let mut prev1: i64 = 0;
    let mut prev2: i64 = 0;
    for (idx, pt) in points.iter_mut().enumerate() {
        let residual = i64::from(read_zigzag_i32_fast(cursor, "y_deltas")?);
        let current = match idx {
            0 => residual,
            1 => prev1 + residual,
            _ => (2 * prev1 - prev2) + residual,
        };
        let quantized = i32::try_from(current).map_err(|_| CodecError::VarintOverflow)?;
        pt.y = dequantize_coord(quantized);
        prev2 = prev1;
        prev1 = current;
    }
    Ok(())
}

#[inline]
fn decode_first_order_checked(
    cursor: &mut &[u8],
    count: usize,
    min_val: i64,
    max_val: i64,
    eof_context: &'static str,
    range_err: &'static str,
    mut apply: impl FnMut(usize, i64),
) -> Result<(), CodecError> {
    let mut prev: i64 = 0;
    for idx in 0..count {
        let delta = i64::from(read_zigzag_i32_fast(cursor, eof_context)?);
        let current = if idx == 0 { delta } else { prev + delta };
        if current < min_val || current > max_val {
            return Err(CodecError::LimitExceeded(range_err));
        }
        apply(idx, current);
        prev = current;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::header::DEFAULT_ZSTD_LEVEL;

    #[test]
    fn golden_inks_v1_single_point_exact_bytes() {
        let point = StrokePoint {
            x: 1.00,
            y: 2.00,
            width: 0.50,
            force: 0.88,
            tilt_packed: 0xDEAD_BEEF,
            dt_micros: 0,
        };
        let mask = ChannelMask(ChannelMask::WIDTH | ChannelMask::AUDIO_OFFSET);
        let encoded = encode_stroke_points_inks(&[point], mask, None).expect("encode golden");

        let expected: [u8; 13] = [
            0x49, 0x4E, 0x4B, 0x53, 0x01, 0x21, 0x01, 0xC8, 0x01, 0x90, 0x03, 0x64, 0x00,
        ];
        assert_eq!(encoded.as_slice(), &expected);

        let (decoded_mask, decoded_points, decoded_opacities) =
            decode_stroke_points_inks(&encoded).expect("decode golden");
        assert_eq!(decoded_mask, mask);
        assert_eq!(decoded_opacities, None);
        assert_eq!(decoded_points.len(), 1);
        assert!((decoded_points[0].x - 1.00).abs() <= 0.005);
        assert!((decoded_points[0].y - 2.00).abs() <= 0.005);
        assert!((decoded_points[0].width - 0.50).abs() <= 0.005);
        assert_eq!(decoded_points[0].dt_micros, 0);
        assert_eq!(decoded_points[0].force.to_bits(), 0.0_f32.to_bits());
        assert_eq!(decoded_points[0].tilt_packed, 0);
    }

    #[test]
    fn empty_stroke_skips_columns_and_rejects_trailing_bytes() {
        let mask = ChannelMask::for_brush(BrushKind::Fountain);
        let encoded = encode_stroke_points_inks(&[], mask, None).expect("encode empty");
        assert_eq!(encoded, vec![0x49, 0x4E, 0x4B, 0x53, 0x01, 0x21, 0x00]);

        let (decoded_mask, points, ops) =
            decode_stroke_points_inks(&encoded).expect("decode empty");
        assert_eq!(decoded_mask, mask);
        assert_eq!(points, Vec::new());
        assert!(ops.is_none());

        let mut with_trailing = encoded;
        with_trailing.push(0x00);
        let err = decode_stroke_points_inks(&with_trailing).expect_err("trailing bytes must fail");
        assert!(matches!(err, CodecError::LimitExceeded(_)));
    }

    #[test]
    fn opacity_channel_defaults_to_255_and_validates_length() {
        let pts = vec![
            StrokePoint {
                x: 10.0,
                y: 20.0,
                width: 2.0,
                force: 0.5,
                tilt_packed: pack_tilt_bits(512, 1024, 333),
                dt_micros: 4167,
            },
            StrokePoint {
                x: 11.0,
                y: 21.0,
                width: 2.2,
                force: 0.6,
                tilt_packed: pack_tilt_bits(520, 1030, 340),
                dt_micros: 4166,
            },
        ];
        let mask = ChannelMask::for_brush(BrushKind::Pencil);

        let mismatch = encode_stroke_points_inks(&pts, mask, Some(&[200]))
            .expect_err("length mismatch must fail");
        assert!(
            matches!(mismatch, CodecError::InvalidInput(_)),
            "expected CodecError::InvalidInput, got {mismatch:?}"
        );
        assert!(
            matches!(
                ink_contracts::InkCoreError::from(mismatch.clone()),
                ink_contracts::InkCoreError::InvalidArgument { .. }
            ),
            "expected InvalidArgument, got {mismatch:?}"
        );

        // Non-opacity mask must also reject mismatched Some(opacities) with InvalidArgument.
        let vector_mask = ChannelMask::for_brush(BrushKind::Fountain);
        let vector_mismatch = encode_stroke_points_inks(&pts, vector_mask, Some(&[200]))
            .expect_err("non-opacity mask length mismatch must fail");
        assert!(
            matches!(vector_mismatch, CodecError::InvalidInput(_)),
            "expected CodecError::InvalidInput for vector mask, got {vector_mismatch:?}"
        );
        assert!(
            matches!(
                ink_contracts::InkCoreError::from(vector_mismatch.clone()),
                ink_contracts::InkCoreError::InvalidArgument { .. }
            ),
            "expected InvalidArgument for vector mask opacity mismatch, got {vector_mismatch:?}"
        );

        // encode_strokes_inkb must propagate InvalidArgument on opacity length mismatch too.
        let cfg = ink_contracts::BrushConfigC {
            brush_kind: BrushKind::Pencil as u8,
            width_source: 1,
            nib_rule: 0,
            rotation_mode: 0,
            base_width: 2.0,
            min_width_mul: 0.3,
            max_width_mul: 1.8,
            nib_angle_rad: 0.0,
            nib_thin: 0.5,
            streamline: 0.5,
            opacity: 1.0,
            rgba_packed: 0xFF00_0000,
            stamp_spacing: 0.1,
            flags: 0,
            reserved: 0,
        };
        let bad_rec = StrokeRecord {
            id: [0x33; 16],
            brush: BrushKind::Pencil,
            color_rgba8: 0xFF00_0000,
            base_width_pt: 2.0,
            created_at_ms: 0,
            author_replica: 1,
            shape_flags: 0,
            brush_blob: Some(ink_contracts::encode_brush_blob(&cfg)),
            points: pts.clone(),
            point_opacities: Some(vec![200]),
        };
        let inkb_mismatch = encode_strokes_inkb(&[bad_rec])
            .expect_err("encode_strokes_inkb opacity mismatch must fail");
        assert!(
            matches!(
                ink_contracts::InkCoreError::from(inkb_mismatch.clone()),
                ink_contracts::InkCoreError::InvalidArgument { .. }
            ),
            "expected InvalidArgument from encode_strokes_inkb, got {inkb_mismatch:?}"
        );

        let encoded_default = encode_stroke_points_inks(&pts, mask, None).expect("encode default");
        let (_, _, ops) = decode_stroke_points_inks(&encoded_default).expect("decode default");
        assert_eq!(ops, Some(vec![255, 255]));
    }

    #[test]
    fn encode_strokes_inkb_rejects_payload_exceeding_64_mib() {
        let cfg = ink_contracts::BrushConfigC {
            brush_kind: BrushKind::Pencil as u8,
            width_source: 1,
            nib_rule: 0,
            rotation_mode: 0,
            base_width: 2.0,
            min_width_mul: 0.3,
            max_width_mul: 1.8,
            nib_angle_rad: 0.0,
            nib_thin: 0.5,
            streamline: 0.5,
            opacity: 1.0,
            rgba_packed: 0xFF00_0000,
            stamp_spacing: 0.1,
            flags: 0,
            reserved: 0,
        };
        let blob = ink_contracts::encode_brush_blob(&cfg);

        // Build one high-byte-density Pencil stroke (~29 B/pt * 262_144 pts ~= 7.6 MB per stroke).
        let pt_a = StrokePoint {
            x: 1_000_000.0,
            y: 1_000_000.0,
            width: 512.0,
            force: 1.0,
            tilt_packed: pack_tilt_bits(1023, 2047, 2047),
            dt_micros: u32::MAX,
        };
        let pt_b = StrokePoint {
            x: -1_000_000.0,
            y: -1_000_000.0,
            width: 0.0,
            force: 0.0,
            tilt_packed: pack_tilt_bits(0, 0, 0),
            dt_micros: u32::MAX,
        };
        let n = MAX_POINTS_PER_STROKE as usize;
        let mut points = Vec::with_capacity(n);
        let mut opacities = Vec::with_capacity(n);
        for i in 0..n {
            if (i & 1) == 0 {
                points.push(pt_a);
                opacities.push(255);
            } else {
                points.push(pt_b);
                opacities.push(0);
            }
        }

        let heavy_stroke = StrokeRecord {
            id: [0x77; 16],
            brush: BrushKind::Pencil,
            color_rgba8: 0xFF00_0000,
            base_width_pt: 2.0,
            created_at_ms: 1_765_000_000_000,
            author_replica: 1,
            shape_flags: 0,
            brush_blob: Some(blob),
            points,
            point_opacities: Some(opacities),
        };

        // 10 strokes * ~7.6 MB = ~76 MB > 64 MiB; must abort early inside the loop.
        let batch = vec![heavy_stroke; 10];
        let err = match encode_strokes_inkb(&batch) {
            Ok(buf) => panic!(
                "encode_strokes_inkb must reject payloads > 64 MiB, got Ok({} bytes)",
                buf.len()
            ),
            Err(err) => err,
        };
        assert_eq!(
            err,
            CodecError::LimitExceeded("encoded INKB blob exceeds MAX_DECOMPRESSED_BLOB_BYTES")
        );
    }

    #[test]
    fn out_of_range_corrupted_channel_deltas_return_limit_exceeded() {
        // Build a 1-point INKS stream with FORCE enabled and delta = 70_000 (> u16::MAX).
        let mask = ChannelMask(ChannelMask::FORCE);
        let mut raw = Vec::new();
        InksStrokeHeader::new(mask).expect("hdr").encode(&mut raw);
        write_varint_u32(&mut raw, 1);
        write_zigzag_i32(&mut raw, 0); // x
        write_zigzag_i32(&mut raw, 0); // y
        write_zigzag_i32(&mut raw, 70_000); // force out of u16 range

        let err = decode_stroke_points_inks(&raw).expect_err("out-of-range force must fail");
        assert!(matches!(err, CodecError::LimitExceeded(_)));
    }

    #[test]
    fn inkb_zstd_batch_roundtrip_and_trailing_byte_rejection() {
        let cfg = ink_contracts::BrushConfigC {
            brush_kind: BrushKind::Calligraphy as u8,
            width_source: 1,
            nib_rule: 1,
            rotation_mode: 2,
            base_width: 3.5,
            min_width_mul: 0.3,
            max_width_mul: 1.8,
            nib_angle_rad: 0.6,
            nib_thin: 0.25,
            streamline: 0.5,
            opacity: 1.0,
            rgba_packed: 0xFF10_2030,
            stamp_spacing: 0.0,
            flags: 0,
            reserved: 0,
        };
        let blob = ink_contracts::encode_brush_blob(&cfg);
        let record = StrokeRecord {
            id: [0x11; 16],
            brush: BrushKind::Calligraphy,
            color_rgba8: 0xFF10_2030,
            base_width_pt: 3.5,
            created_at_ms: 1_765_000_000_000,
            author_replica: 42,
            shape_flags: 0b0000_0101,
            brush_blob: Some(blob),
            points: vec![
                StrokePoint {
                    x: 12.34,
                    y: 56.78,
                    width: 3.50,
                    force: 0.9, // elided for Calligraphy
                    tilt_packed: pack_tilt_bits(700, 1500, 1800),
                    dt_micros: 0,
                },
                StrokePoint {
                    x: 15.00,
                    y: 60.00,
                    width: 3.25,
                    force: 0.4,
                    tilt_packed: pack_tilt_bits(705, 1510, 1805),
                    dt_micros: 4167,
                },
            ],
            point_opacities: None,
        };

        let compressed = encode_strokes_zstd(std::slice::from_ref(&record), DEFAULT_ZSTD_LEVEL)
            .expect("encode batch");
        let decoded = decode_strokes_zstd(&compressed).expect("decode batch");
        assert_eq!(decoded.len(), 1);
        let d = &decoded[0];
        assert_eq!(d.id, record.id);
        assert_eq!(d.brush, BrushKind::Calligraphy);
        assert_eq!(d.color_rgba8, record.color_rgba8);
        assert_eq!(d.base_width_pt.to_bits(), record.base_width_pt.to_bits());
        assert_eq!(d.brush_blob, Some(blob));
        assert_eq!(d.created_at_ms, record.created_at_ms);
        assert_eq!(d.author_replica, record.author_replica);
        assert_eq!(d.shape_flags, record.shape_flags);
        assert_eq!(d.point_opacities, None);
        assert_eq!(d.points.len(), 2);
        assert_eq!(d.points[0].force.to_bits(), 0.0_f32.to_bits());
        assert_eq!(d.points[0].tilt_packed, record.points[0].tilt_packed);
        assert_eq!(d.points[1].tilt_packed, record.points[1].tilt_packed);
        assert_eq!(d.points[1].dt_micros, 4167);

        // Corrupt a byte inside the compressed payload -> Zstd error (xxHash64 / frame corruption).
        let mut tampered = compressed;
        let last = tampered.len() - 1;
        tampered[last] ^= 0x55;
        let err = decode_strokes_zstd(&tampered).expect_err("tampered zstd must fail");
        assert!(matches!(err, CodecError::Zstd(_)));
    }
}
