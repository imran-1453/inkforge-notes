//! Comprehensive property-based, golden-vector, compression/speed, fuzz, and edge-case tests
//! for the `T-025` compact binary stroke codec (`INKS` v1 & `INKB` v1 + `Zstd`).

use std::io::Write;
use std::time::Instant;

use ink_contracts::{
    decode_brush_blob, encode_brush_blob, BrushConfigC, InkCoreError, BRUSH_BLOB_V1_LEN,
};
use ink_doc::codec::header::{
    InkbBatchHeader, InksStrokeHeader, INKB_BATCH_VERSION_V1, INKB_BATCH_VERSION_V2,
    MAX_POINTS_PER_STROKE, MAX_STROKES_PER_BLOB,
};
use ink_doc::codec::quantize::{
    dequantize_width, pack_tilt_bits, quantize_width, unpack_tilt_bits,
};
use ink_doc::codec::varint::{
    write_varint_u32, write_varint_u64, write_zigzag_i32, write_zigzag_i64,
};
use ink_doc::codec::{
    decode_stroke_points_inks, decode_strokes_inkb, decode_strokes_zstd, encode_stroke_points_inks,
    encode_strokes_inkb, encode_strokes_zstd, BrushKind, ChannelMask, CodecError, StrokePoint,
    StrokeRecord, DEFAULT_ZSTD_LEVEL,
};
use proptest::prelude::*;

/// Fast deterministic `SplitMix64` PRNG for generating reproducible strokes without proptest
/// collection-shrinking overhead in debug builds.
#[derive(Debug, Clone)]
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    fn next_f32_unit(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) / ((1u32 << 24) as f32)
    }

    fn next_f32_range(&mut self, min: f32, max: f32) -> f32 {
        min + self.next_f32_unit() * (max - min)
    }
}

const VECTOR_BRUSHES: [BrushKind; 6] = [
    BrushKind::Fountain,
    BrushKind::Ballpoint,
    BrushKind::Technical,
    BrushKind::Highlighter,
    BrushKind::Dashed,
    BrushKind::MaskingTape,
];

const ALL_PERSISTENT_BRUSHES: [BrushKind; 9] = [
    BrushKind::Fountain,
    BrushKind::Ballpoint,
    BrushKind::Technical,
    BrushKind::Calligraphy,
    BrushKind::Pencil,
    BrushKind::Highlighter,
    BrushKind::Watercolor,
    BrushKind::Dashed,
    BrushKind::MaskingTape,
];

fn make_brush_config(
    brush: BrushKind,
    color_rgba8: u32,
    base_width: f32,
    variant: u8,
) -> BrushConfigC {
    BrushConfigC {
        brush_kind: brush as u8,
        width_source: variant % 5,
        nib_rule: variant % 3,
        rotation_mode: variant % 5,
        base_width,
        min_width_mul: 0.25 + f32::from(variant % 4) * 0.1,
        max_width_mul: 1.5 + f32::from(variant % 5) * 0.2,
        nib_angle_rad: 0.42 + f32::from(variant) * 0.05,
        nib_thin: 0.15 + f32::from(variant % 7) * 0.1,
        streamline: 0.35 + f32::from(variant % 5) * 0.1,
        opacity: 0.60 + f32::from(variant % 4) * 0.1,
        rgba_packed: color_rgba8,
        stamp_spacing: 0.125 * f32::from(variant % 6),
        flags: 0x1000 | u32::from(variant),
        reserved: 0,
    }
}

fn make_brush_blob(
    brush: BrushKind,
    color_rgba8: u32,
    base_width: f32,
    variant: u8,
) -> [u8; BRUSH_BLOB_V1_LEN] {
    encode_brush_blob(&make_brush_config(brush, color_rgba8, base_width, variant))
}

fn make_random_points(seed: u64, len: usize) -> (Vec<StrokePoint>, Vec<u8>) {
    let mut rng = SplitMix64::new(seed);
    let mut points = Vec::with_capacity(len);
    let mut opacities = Vec::with_capacity(len);

    let mut x = rng.next_f32_range(-2000.0, 2000.0);
    let mut y = rng.next_f32_range(-2000.0, 2000.0);
    let mut width = rng.next_f32_range(0.1, 64.0);

    for idx in 0..len {
        x = (x + rng.next_f32_range(-25.0, 25.0)).clamp(-4096.0, 4096.0);
        y = (y + rng.next_f32_range(-25.0, 25.0)).clamp(-4096.0, 4096.0);
        width = (width + rng.next_f32_range(-2.0, 2.0)).clamp(0.0, 256.0);

        let force = rng.next_f32_unit();
        let altitude = (rng.next_u32() & 0x3FF) as u16;
        let azimuth = (rng.next_u32() & 0x7FF) as u16;
        let roll = (rng.next_u32() & 0x7FF) as u16;
        let tilt_packed = pack_tilt_bits(altitude, azimuth, roll);
        let dt_micros = if idx == 0 { 0 } else { rng.next_u32() % 50_000 };
        let opacity = (rng.next_u32() & 0xFF) as u8;

        points.push(StrokePoint {
            x,
            y,
            width,
            force,
            tilt_packed,
            dt_micros,
        });
        opacities.push(opacity);
    }

    (points, opacities)
}

#[inline]
fn within_quant_bound(actual: f32, expected: f32) -> bool {
    let diff = (f64::from(actual) - f64::from(expected)).abs();
    // Exact 0.01 pt quantization error is <= 0.005 pt plus <= 0.5 ULP of IEEE-754 f32 representation.
    let ulp_slack = f64::from(expected.abs()) * f64::from(f32::EPSILON);
    diff <= 0.005 + ulp_slack
}

fn zstd_wrap(raw: &[u8]) -> Vec<u8> {
    let mut enc = zstd::stream::write::Encoder::new(Vec::new(), DEFAULT_ZSTD_LEVEL).expect("enc");
    enc.include_checksum(true).expect("checksum");
    enc.write_all(raw).expect("write");
    enc.finish().expect("finish")
}

/// Encodes synthetic handwriting points into canonical Protobuf3 wire format for baseline sizing:
/// `message Point { float x = 1; float y = 2; float width = 3; double timestamp_sec = 4; }`
/// embedded as repeated field 1 (`tag = 0x0A`, length-delimited) inside a `Stroke` message.
fn encode_protobuf3_baseline(strokes: &[StrokeRecord]) -> Vec<u8> {
    let mut out = Vec::new();
    for stroke in strokes {
        let mut t_sec = (stroke.created_at_ms as f64) / 1_000.0;
        for pt in &stroke.points {
            t_sec += f64::from(pt.dt_micros) / 1_000_000.0;
            // Embedded Point message: 4 fields -> 5 + 5 + 5 + 9 = 24 bytes
            out.push(0x0A); // field 1, wire type 2 (length-delimited)
            out.push(24); // message byte length
            out.push(0x0D); // field 1: float x (fixed32)
            out.extend_from_slice(&pt.x.to_le_bytes());
            out.push(0x15); // field 2: float y (fixed32)
            out.extend_from_slice(&pt.y.to_le_bytes());
            out.push(0x1D); // field 3: float width (fixed32)
            out.extend_from_slice(&pt.width.to_le_bytes());
            out.push(0x21); // field 4: double t (fixed64)
            out.extend_from_slice(&t_sec.to_le_bytes());
        }
    }
    out
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 10_000,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Spec 05 §5 Test 1: 10,000 random vector-pen strokes (0..500 pts) round-trip cleanly
    /// with `<= 0.005 pt` coordinate/width error, bit-exact `dt_micros`, and elided force/tilt.
    #[test]
    fn prop_vector_pen_roundtrip_10k(
        brush_idx in 0usize..6,
        point_len in 0usize..=500,
        seed in any::<u64>(),
    ) {
        let brush = VECTOR_BRUSHES[brush_idx];
        let mask = ChannelMask::for_brush(brush);
        prop_assert_eq!(mask, ChannelMask(ChannelMask::WIDTH | ChannelMask::AUDIO_OFFSET));

        let (points, _) = make_random_points(seed, point_len);
        let encoded = encode_stroke_points_inks(&points, mask, None)
            .expect("vector pen INKS encode must succeed");
        let (decoded_mask, decoded_points, decoded_opacities) =
            decode_stroke_points_inks(&encoded).expect("vector pen INKS decode must succeed");

        prop_assert_eq!(decoded_mask, mask);
        prop_assert!(decoded_opacities.is_none());
        prop_assert_eq!(decoded_points.len(), points.len());

        for (orig, dec) in points.iter().zip(decoded_points.iter()) {
            prop_assert!(
                within_quant_bound(dec.x, orig.x),
                "x error exceeded bound: orig={}, dec={}", orig.x, dec.x
            );
            prop_assert!(
                within_quant_bound(dec.y, orig.y),
                "y error exceeded bound: orig={}, dec={}", orig.y, dec.y
            );
            prop_assert!(
                within_quant_bound(dec.width, orig.width),
                "width error exceeded bound: orig={}, dec={}", orig.width, dec.width
            );
            prop_assert_eq!(dec.dt_micros, orig.dt_micros);
            prop_assert_eq!(dec.force.to_bits(), 0.0_f32.to_bits());
            prop_assert_eq!(dec.tilt_packed, 0);
        }

        // Also exercise full INKB + Zstd batch round-trip on a deterministic 1% sample (~100 batches)
        // so debug test execution remains well under 5 seconds while covering Zstd framing.
        if seed % 100 == 0 {
            let color_rgba8 = 0xFF11_2233;
            let base_width_pt = 2.25;
            let brush_blob = Some(make_brush_blob(brush, color_rgba8, base_width_pt, (seed % 7) as u8));
            let record = StrokeRecord {
                id: [(seed & 0xFF) as u8; 16],
                brush,
                color_rgba8,
                base_width_pt,
                created_at_ms: 1_765_000_000_000_i64.wrapping_add((seed % 10_000).cast_signed()),
                author_replica: seed,
                shape_flags: 0x01,
                brush_blob,
                points,
                point_opacities: None,
            };
            let compressed = encode_strokes_zstd(std::slice::from_ref(&record), DEFAULT_ZSTD_LEVEL)
                .expect("INKB+Zstd encode");
            let decoded_batch = decode_strokes_zstd(&compressed).expect("INKB+Zstd decode");
            prop_assert_eq!(decoded_batch.len(), 1);
            let dec_rec = &decoded_batch[0];
            prop_assert_eq!(dec_rec.id, record.id);
            prop_assert_eq!(dec_rec.brush, brush);
            prop_assert_eq!(dec_rec.color_rgba8, record.color_rgba8);
            prop_assert_eq!(dec_rec.base_width_pt.to_bits(), record.base_width_pt.to_bits());
            prop_assert_eq!(dec_rec.brush_blob, record.brush_blob);
            prop_assert_eq!(dec_rec.created_at_ms, record.created_at_ms);
            prop_assert_eq!(dec_rec.author_replica, record.author_replica);
            prop_assert_eq!(dec_rec.shape_flags, record.shape_flags);
            prop_assert_eq!(dec_rec.points.len(), record.points.len());
            prop_assert!(dec_rec.point_opacities.is_none());
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 2_000,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Spec 05 §5 Test 2: 2,000 random `Pencil`, `Watercolor`, and `Calligraphy` strokes verify
    /// bit-exact `tilt_packed`, bit-exact `point_opacities`, and `|force - force'| <= 1/65535`.
    #[test]
    fn prop_pencil_full_channels_roundtrip(
        brush_sel in 0u8..3,
        point_len in 0usize..=200,
        seed in any::<u64>(),
    ) {
        let brush = match brush_sel {
            0 => BrushKind::Pencil,
            1 => BrushKind::Watercolor,
            _ => BrushKind::Calligraphy,
        };
        let mask = ChannelMask::for_brush(brush);
        let (points, opacities) = make_random_points(seed, point_len);
        let input_opacities = mask.has(ChannelMask::OPACITY).then_some(opacities.clone());

        let encoded = encode_stroke_points_inks(&points, mask, input_opacities.as_deref())
            .expect("full-channel INKS encode must succeed");
        let (decoded_mask, decoded_points, decoded_opacities) =
            decode_stroke_points_inks(&encoded).expect("full-channel INKS decode must succeed");

        prop_assert_eq!(decoded_mask, mask);
        prop_assert_eq!(decoded_points.len(), points.len());

        match brush {
            BrushKind::Pencil => {
                prop_assert_eq!(decoded_opacities.as_ref(), Some(&opacities));
                for (orig, dec) in points.iter().zip(decoded_points.iter()) {
                    prop_assert!(within_quant_bound(dec.x, orig.x));
                    prop_assert!(within_quant_bound(dec.y, orig.y));
                    prop_assert!(within_quant_bound(dec.width, orig.width));
                    prop_assert_eq!(dec.dt_micros, orig.dt_micros);
                    prop_assert_eq!(dec.tilt_packed, orig.tilt_packed);
                    prop_assert_eq!(
                        unpack_tilt_bits(dec.tilt_packed),
                        unpack_tilt_bits(orig.tilt_packed)
                    );
                    let force_err = (f64::from(dec.force) - f64::from(orig.force)).abs();
                    prop_assert!(
                        force_err <= 1.0 / 65535.0,
                        "force err too high: {force_err}"
                    );
                }
            }
            BrushKind::Watercolor => {
                prop_assert_eq!(decoded_opacities.as_ref(), Some(&opacities));
                for (orig, dec) in points.iter().zip(decoded_points.iter()) {
                    prop_assert!(within_quant_bound(dec.x, orig.x));
                    prop_assert!(within_quant_bound(dec.y, orig.y));
                    prop_assert!(within_quant_bound(dec.width, orig.width));
                    prop_assert_eq!(dec.dt_micros, orig.dt_micros);
                    prop_assert_eq!(dec.tilt_packed, 0);
                    let force_err = (f64::from(dec.force) - f64::from(orig.force)).abs();
                    prop_assert!(
                        force_err <= 1.0 / 65535.0,
                        "force err too high: {force_err}"
                    );
                }
            }
            BrushKind::Calligraphy => {
                prop_assert!(decoded_opacities.is_none());
                for (orig, dec) in points.iter().zip(decoded_points.iter()) {
                    prop_assert!(within_quant_bound(dec.x, orig.x));
                    prop_assert!(within_quant_bound(dec.y, orig.y));
                    prop_assert!(within_quant_bound(dec.width, orig.width));
                    prop_assert_eq!(dec.dt_micros, orig.dt_micros);
                    prop_assert_eq!(dec.force.to_bits(), 0.0_f32.to_bits());
                    prop_assert_eq!(dec.tilt_packed, orig.tilt_packed);
                }
            }
            _ => unreachable!(),
        }

        // Exercise Zstd batch framing on 5% of cases (~100 batches).
        if seed % 20 == 0 {
            let color_rgba8 = 0xCC44_5566;
            let base_width_pt = 4.5;
            let record = StrokeRecord {
                id: [(seed.wrapping_shr(8) & 0xFF) as u8; 16],
                brush,
                color_rgba8,
                base_width_pt,
                created_at_ms: 1_765_123_456_789,
                author_replica: 99,
                shape_flags: 0,
                brush_blob: Some(make_brush_blob(brush, color_rgba8, base_width_pt, (seed % 5) as u8)),
                points,
                point_opacities: input_opacities,
            };
            let compressed = encode_strokes_zstd(std::slice::from_ref(&record), DEFAULT_ZSTD_LEVEL)
                .expect("encode zstd batch");
            let decoded_batch = decode_strokes_zstd(&compressed).expect("decode zstd batch");
            prop_assert_eq!(decoded_batch.len(), 1);
            prop_assert_eq!(decoded_batch[0].brush_blob, record.brush_blob);
            prop_assert_eq!(&decoded_batch[0].point_opacities, &decoded_opacities);
            prop_assert_eq!(decoded_batch[0].points.len(), record.points.len());
        }
    }
}

fn make_synthetic_handwriting_strokes(
    stroke_count: usize,
    points_per_stroke: usize,
) -> Vec<StrokeRecord> {
    let mut strokes = Vec::with_capacity(stroke_count);
    let mut rng = SplitMix64::new(0x2026_0025_DEAD_BEEF);

    for s_idx in 0..stroke_count {
        let line = (s_idx / 25) as f32;
        let word_in_line = (s_idx % 25) as f32;
        let base_x = 48.0 + word_in_line * 20.0;
        let base_y = 72.0 + line * 24.0;

        let mut points = Vec::with_capacity(points_per_stroke);
        for p_idx in 0..points_per_stroke {
            let t = (p_idx as f32) / (points_per_stroke as f32);
            let angle = t * std::f32::consts::TAU * 1.5;
            let x = base_x + t * 18.0 + angle.cos() * 2.5;
            let y = base_y + angle.sin() * 5.0;
            let width = 1.6 + 0.55 * (t * std::f32::consts::PI).sin();
            let dt_micros = if p_idx == 0 {
                0
            } else {
                // 240 Hz Apple Pencil cadence (~4167 us) with realistic +-25 us jitter.
                4_142 + (rng.next_u32() % 51)
            };

            points.push(StrokePoint {
                x,
                y,
                width,
                force: 0.5,
                tilt_packed: pack_tilt_bits(600, 1024, 512),
                dt_micros,
            });
        }

        let mut id = [0u8; 16];
        id[0..8].copy_from_slice(&(s_idx as u64).to_be_bytes());
        id[8..16].copy_from_slice(&0x0195_ABCD_0000_0001_u64.to_be_bytes());

        strokes.push(StrokeRecord {
            id,
            brush: BrushKind::Fountain,
            color_rgba8: 0xFF00_0000,
            base_width_pt: 2.0,
            created_at_ms: 1_765_000_000_000 + i64::from(s_idx as u32) * 200,
            author_replica: 1,
            shape_flags: 0,
            brush_blob: Some(make_brush_blob(BrushKind::Fountain, 0xFF00_0000, 2.0, 0)),
            points,
            point_opacities: None,
        });
    }

    strokes
}

/// Spec 05 §5 Test 3: 1,000 synthetic 240 Hz handwriting strokes (~40,000 points, `Fountain` pen)
/// proving `>= 80%` savings vs raw `24 B/pt`, `>= 45%` savings vs `Protobuf3`, and `< 2.5 ms`
/// release decode latency.
#[test]
fn test_storage_savings_vs_protobuf_baseline() {
    const STROKE_COUNT: usize = 1_000;
    const POINTS_PER_STROKE: usize = 40;

    let strokes = make_synthetic_handwriting_strokes(STROKE_COUNT, POINTS_PER_STROKE);

    let total_points: usize = strokes.iter().map(|s| s.points.len()).sum();
    assert_eq!(total_points, 40_000);

    let raw_bytes = total_points * std::mem::size_of::<StrokePoint>();
    let proto3_raw = encode_protobuf3_baseline(&strokes);
    let proto3_zst = zstd_wrap(&proto3_raw);

    let inks_zst = encode_strokes_zstd(&strokes, DEFAULT_ZSTD_LEVEL)
        .expect("encode 1,000 strokes to INKB+Zstd");

    // Warm-up decode once before timing, then measure clean decode latency.
    let decoded = decode_strokes_zstd(&inks_zst).expect("warm-up decode");
    assert_eq!(decoded.len(), STROKE_COUNT);

    let start = Instant::now();
    let decoded_timed = decode_strokes_zstd(&inks_zst).expect("timed decode");
    let decode_elapsed = start.elapsed();
    let decode_ms = decode_elapsed.as_secs_f64() * 1_000.0;
    assert_eq!(decoded_timed.len(), STROKE_COUNT);

    // Spot-check round-trip accuracy across decoded batch.
    for (orig_s, dec_s) in strokes.iter().zip(decoded_timed.iter()) {
        assert_eq!(orig_s.id, dec_s.id);
        assert_eq!(orig_s.points.len(), dec_s.points.len());
        for (orig_p, dec_p) in orig_s.points.iter().zip(dec_s.points.iter()) {
            assert!(within_quant_bound(dec_p.x, orig_p.x));
            assert!(within_quant_bound(dec_p.y, orig_p.y));
            assert!(within_quant_bound(dec_p.width, orig_p.width));
            assert_eq!(dec_p.dt_micros, orig_p.dt_micros);
            assert_eq!(dec_p.force.to_bits(), 0.0_f32.to_bits());
            assert_eq!(dec_p.tilt_packed, 0);
        }
    }

    let bytes_per_point = (inks_zst.len() as f64) / (total_points as f64);
    let savings_vs_raw_pct = (1.0 - (inks_zst.len() as f64) / (raw_bytes as f64)) * 100.0;
    let savings_vs_proto3_pct = (1.0 - (inks_zst.len() as f64) / (proto3_raw.len() as f64)) * 100.0;
    let savings_vs_proto3_zst_pct =
        (1.0 - (inks_zst.len() as f64) / (proto3_zst.len() as f64)) * 100.0;

    println!(
        "[T-025 benchmark] strokes={STROKE_COUNT} points={total_points} | \
         raw={raw_bytes} B (24.00 B/pt) | proto3_raw={} B | proto3_zst={} B | \
         inks_zst={} B ({bytes_per_point:.2} B/pt) | \
         savings_vs_raw={savings_vs_raw_pct:.2}% | \
         savings_vs_proto3={savings_vs_proto3_pct:.2}% | \
         savings_vs_proto3_zst={savings_vs_proto3_zst_pct:.2}% | \
         decode={decode_ms:.3} ms",
        proto3_raw.len(),
        proto3_zst.len(),
        inks_zst.len()
    );

    assert!(
        savings_vs_raw_pct >= 80.0,
        "expected >= 80% savings vs 24 B/pt raw, got {savings_vs_raw_pct:.2}%"
    );
    assert!(
        savings_vs_proto3_pct >= 45.0,
        "expected >= 45% savings vs Protobuf3, got {savings_vs_proto3_pct:.2}%"
    );
    assert!(
        savings_vs_proto3_zst_pct >= 45.0,
        "expected >= 45% savings even vs Zstd-compressed Protobuf3, got {savings_vs_proto3_zst_pct:.2}%"
    );

    #[cfg(not(debug_assertions))]
    assert!(
        decode_ms < 2.5,
        "release decode exceeded 2.5 ms budget: {decode_ms:.3} ms"
    );

    #[cfg(debug_assertions)]
    assert!(
        decode_ms < 100.0,
        "debug decode exceeded 100 ms CI safety budget: {decode_ms:.3} ms"
    );
}

fn assert_adversarial_oom_and_header_rejections() {
    let mut forged_points_max = Vec::new();
    InksStrokeHeader::new(ChannelMask(ChannelMask::WIDTH))
        .expect("hdr")
        .encode(&mut forged_points_max);
    write_varint_u32(&mut forged_points_max, MAX_POINTS_PER_STROKE);
    assert!(matches!(
        decode_stroke_points_inks(&forged_points_max),
        Err(CodecError::UnexpectedEof { .. })
    ));

    let mut forged_points_over = Vec::new();
    InksStrokeHeader::new(ChannelMask(ChannelMask::WIDTH))
        .expect("hdr")
        .encode(&mut forged_points_over);
    write_varint_u32(&mut forged_points_over, MAX_POINTS_PER_STROKE + 1);
    assert!(matches!(
        decode_stroke_points_inks(&forged_points_over),
        Err(CodecError::LimitExceeded(_))
    ));

    // Forged INKS with u32::MAX point_count.
    let mut forged_points_u32_max = vec![b'I', b'N', b'K', b'S', 0x01, 0x21];
    write_varint_u32(&mut forged_points_u32_max, u32::MAX);
    assert!(matches!(
        decode_stroke_points_inks(&forged_points_u32_max),
        Err(CodecError::LimitExceeded(_))
    ));

    // Forged INKS with 2nd-order predictor overflow (i32::MAX + i32::MAX -> i64 > i32::MAX).
    let mut overflow_inks = vec![b'I', b'N', b'K', b'S', 0x01, 0x00];
    write_varint_u32(&mut overflow_inks, 2);
    write_zigzag_i32(&mut overflow_inks, i32::MAX);
    write_zigzag_i32(&mut overflow_inks, i32::MAX);
    write_zigzag_i32(&mut overflow_inks, 0);
    write_zigzag_i32(&mut overflow_inks, 0);
    assert!(matches!(
        decode_stroke_points_inks(&overflow_inks),
        Err(CodecError::VarintOverflow)
    ));

    // Forged INKB with huge stroke_count (MAX_STROKES_PER_BLOB and u32::MAX) inside valid Zstd.
    let mut forged_batch_max = Vec::new();
    InkbBatchHeader::new(MAX_STROKES_PER_BLOB)
        .expect("hdr")
        .encode(&mut forged_batch_max);
    assert!(matches!(
        decode_strokes_zstd(&zstd_wrap(&forged_batch_max)),
        Err(CodecError::UnexpectedEof { .. })
    ));

    let mut forged_batch_over = Vec::new();
    forged_batch_over.extend_from_slice(b"INKB");
    forged_batch_over.push(0x01);
    forged_batch_over.push(0x00);
    forged_batch_over.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(
        decode_strokes_zstd(&zstd_wrap(&forged_batch_over)),
        Err(CodecError::LimitExceeded(_))
    ));

    // Forged INKB with non-zero reserved byte -> UnsupportedVersion.
    let forged_batch_reserved = zstd_wrap(&[b'I', b'N', b'K', b'B', 0x01, 0x01, 0, 0, 0, 0]);
    assert!(matches!(
        decode_strokes_zstd(&forged_batch_reserved),
        Err(CodecError::UnsupportedVersion(0x01))
    ));

    // Forged INKB with unknown BrushKind (8 = Laser is ephemeral, not persisted).
    let mut forged_unknown_brush = Vec::new();
    InkbBatchHeader::new_v1(1)
        .expect("hdr")
        .encode(&mut forged_unknown_brush);
    forged_unknown_brush.extend_from_slice(&[0u8; 16]); // id
    forged_unknown_brush.push(8); // unknown brush
    forged_unknown_brush.push(0); // shape_flags
    forged_unknown_brush.extend_from_slice(&[0u8; 4]); // color
    forged_unknown_brush.extend_from_slice(&[0, 0, 0, 7]); // varints
    forged_unknown_brush.extend_from_slice(&[b'I', b'N', b'K', b'S', 0x01, 0x21, 0x00]);
    assert!(matches!(
        decode_strokes_zstd(&zstd_wrap(&forged_unknown_brush)),
        Err(CodecError::UnknownBrushKind(8))
    ));
}

/// Spec 05 §5 Test 4: 5,000 random mutated, truncated, and adversarial OOM-header byte arrays
/// against BOTH `decode_stroke_points_inks` and `decode_strokes_zstd` -> 0 panics, 0 OOM,
/// deterministic `Err(CodecError::*)`.
#[test]
fn test_fuzz_truncated_and_corrupted_inputs() {
    let (sample_points, sample_ops) = make_random_points(0xABCD_1234, 16);
    let valid_inks = encode_stroke_points_inks(
        &sample_points,
        ChannelMask::for_brush(BrushKind::Pencil),
        Some(&sample_ops),
    )
    .expect("valid inks");

    let valid_record = StrokeRecord {
        id: [0x42; 16],
        brush: BrushKind::Pencil,
        color_rgba8: 0xFF22_3344,
        base_width_pt: 2.5,
        created_at_ms: 1_765_000_000_000,
        author_replica: 7,
        shape_flags: 0,
        brush_blob: Some(make_brush_blob(BrushKind::Pencil, 0xFF22_3344, 2.5, 2)),
        points: sample_points,
        point_opacities: Some(sample_ops),
    };
    let valid_zst = encode_strokes_zstd(std::slice::from_ref(&valid_record), DEFAULT_ZSTD_LEVEL)
        .expect("valid zst");

    // 1. Every strict prefix truncation of valid INKS & valid INKB+Zstd must return Err without panicking.
    for cut in 0..valid_inks.len() {
        assert!(
            decode_stroke_points_inks(&valid_inks[..cut]).is_err(),
            "truncated INKS at len {cut} must fail"
        );
    }
    for cut in 0..valid_zst.len() {
        assert!(
            decode_strokes_zstd(&valid_zst[..cut]).is_err(),
            "truncated INKB+Zstd at len {cut} must fail"
        );
    }

    // 2. Explicit adversarial OOM DoS headers & forged counts.
    assert_adversarial_oom_and_header_rejections();

    // 3. 5,000 randomized mutated / arbitrary corrupted inputs against both decoders.
    let mut rng = SplitMix64::new(0xF00D_CAFE_5000_0001);
    for case in 0..5_000_usize {
        match case % 4 {
            0 => {
                // Random byte mutation of valid INKS payload
                let mut buf = valid_inks.clone();
                let flips = 1 + (rng.next_u32() as usize % 4);
                for _ in 0..flips {
                    let pos = rng.next_u32() as usize % buf.len();
                    let xor = 1u8.wrapping_add((rng.next_u32() & 0xFE) as u8);
                    buf[pos] ^= xor;
                }
                let _ = decode_stroke_points_inks(&buf);
                assert!(decode_strokes_zstd(&buf).is_err());
            }
            1 => {
                // Random byte mutation of valid INKB+Zstd payload
                let mut buf = valid_zst.clone();
                let pos = rng.next_u32() as usize % buf.len();
                let xor = 1u8.wrapping_add((rng.next_u32() & 0xFE) as u8);
                buf[pos] ^= xor;
                assert!(
                    decode_strokes_zstd(&buf).is_err(),
                    "mutated Zstd frame must fail checksum/decode on case {case}"
                );
                assert!(decode_stroke_points_inks(&buf).is_err());
            }
            2 => {
                // Random garbage buffer (0..128 bytes)
                let len = rng.next_u32() as usize % 128;
                let mut buf = Vec::with_capacity(len);
                for _ in 0..len {
                    buf.push((rng.next_u32() & 0xFF) as u8);
                }
                assert!(decode_stroke_points_inks(&buf).is_err());
                assert!(decode_strokes_zstd(&buf).is_err());
            }
            _ => {
                // Valid INKS header followed by random body bytes
                let mask_byte = (rng.next_u32() & 0xFF) as u8;
                let len = rng.next_u32() as usize % 48;
                let mut buf = Vec::with_capacity(6 + len);
                buf.extend_from_slice(b"INKS");
                buf.push(0x01);
                buf.push(mask_byte);
                for _ in 0..len {
                    buf.push((rng.next_u32() & 0xFF) as u8);
                }
                // Must never panic or OOM regardless of mask/body
                let _ = decode_stroke_points_inks(&buf);
                assert!(decode_strokes_zstd(&buf).is_err());
            }
        }
    }
}

/// Spec 05 §5 Test 5: Exact golden byte-vector check (`CONTRACTS.md` §5.4) and reserved
/// `channel_mask` bits `6..7` rejection.
#[test]
fn test_golden_inks_v1_byte_vector() {
    const GOLDEN: [u8; 13] = [
        0x49, 0x4E, 0x4B, 0x53, // offset 0..4: b"INKS"
        0x01, // offset 4: codec_version = 0x01
        0x21, // offset 5: channel_mask = WIDTH (0x01) | AUDIO_OFFSET (0x20)
        0x01, // offset 6: point_count = 1
        0xC8, 0x01, // x_deltas[0] = zigzag(100) = 200 -> LEB128 [0xC8, 0x01]
        0x90, 0x03, // y_deltas[0] = zigzag(200) = 400 -> LEB128 [0x90, 0x03]
        0x64, // width_deltas[0] = zigzag(50) = 100 -> LEB128 [0x64]
        0x00, // dt_micros[0] = 0 -> LEB128 [0x00]
    ];

    let pt = StrokePoint {
        x: 1.00,
        y: 2.00,
        width: 0.50,
        force: 0.77,
        tilt_packed: pack_tilt_bits(512, 1024, 1024),
        dt_micros: 0,
    };
    let mask = ChannelMask(ChannelMask::WIDTH | ChannelMask::AUDIO_OFFSET);
    assert_eq!(mask.bits(), 0x21);

    let encoded = encode_stroke_points_inks(&[pt], mask, None).expect("encode golden vector");
    assert_eq!(encoded.as_slice(), &GOLDEN);
    assert_eq!(&encoded[0..4], b"INKS");
    assert_eq!(encoded[4], 0x01);
    assert_eq!(encoded[5], 0x21);

    let (dec_mask, dec_points, dec_ops) =
        decode_stroke_points_inks(&GOLDEN).expect("decode golden vector");
    assert_eq!(dec_mask, mask);
    assert!(dec_ops.is_none());
    assert_eq!(dec_points.len(), 1);
    assert!((dec_points[0].x - 1.00).abs() <= 0.005);
    assert!((dec_points[0].y - 2.00).abs() <= 0.005);
    assert!((dec_points[0].width - 0.50).abs() <= 0.005);
    assert_eq!(dec_points[0].dt_micros, 0);
    assert_eq!(dec_points[0].force.to_bits(), 0.0_f32.to_bits());
    assert_eq!(dec_points[0].tilt_packed, 0);

    // Reserved channel_mask bits 6..7 != 0 MUST be rejected with InvalidChannelMask.
    for bad_mask in [0x40_u8, 0x80, 0xC0, 0x61, 0xA1, 0xE1, 0xFF] {
        let enc_err = encode_stroke_points_inks(&[pt], ChannelMask(bad_mask), None)
            .expect_err("reserved bits must fail encode");
        assert_eq!(enc_err, CodecError::InvalidChannelMask(bad_mask));

        let mut bad_bytes = GOLDEN;
        bad_bytes[5] = bad_mask;
        let dec_err =
            decode_stroke_points_inks(&bad_bytes).expect_err("reserved bits must fail decode");
        assert_eq!(dec_err, CodecError::InvalidChannelMask(bad_mask));
    }
}

/// Spec 05 §5 Test 6: `f32::NAN`, `f32::INFINITY`, `f32::NEG_INFINITY`, and out-of-range values
/// are cleanly sanitized without panic or infinite loop, plus 0-point and 1-point edge cases.
#[test]
fn test_nan_and_inf_sanitization() {
    let hostile_points = vec![
        StrokePoint {
            x: f32::NAN,
            y: f32::INFINITY,
            width: f32::NEG_INFINITY,
            force: f32::NAN,
            tilt_packed: u32::MAX,
            dt_micros: 0,
        },
        StrokePoint {
            x: f32::NEG_INFINITY,
            y: f32::NAN,
            width: f32::NAN,
            force: f32::INFINITY,
            tilt_packed: 0,
            dt_micros: 4_167,
        },
        StrokePoint {
            x: 1.0e30,
            y: -1.0e30,
            width: 9_999.0,
            force: -5.0,
            tilt_packed: pack_tilt_bits(1023, 2047, 2047),
            dt_micros: u32::MAX,
        },
        StrokePoint {
            x: -1.0e30,
            y: 1.0e30,
            width: -12.0,
            force: 42.0,
            tilt_packed: pack_tilt_bits(0, 0, 0),
            dt_micros: 1,
        },
    ];

    let full_mask = ChannelMask::for_brush(BrushKind::Pencil);
    let encoded = encode_stroke_points_inks(&hostile_points, full_mask, Some(&[0, 128, 255, 64]))
        .expect("hostile NaN/Inf encode must sanitize cleanly");
    let (dec_mask, dec_points, dec_ops) =
        decode_stroke_points_inks(&encoded).expect("sanitized stream must decode cleanly");

    assert_eq!(dec_mask, full_mask);
    assert_eq!(dec_ops, Some(vec![0, 128, 255, 64]));
    assert_eq!(dec_points.len(), hostile_points.len());

    for pt in &dec_points {
        assert!(pt.x.is_finite());
        assert!(pt.y.is_finite());
        assert!(pt.width.is_finite());
        assert!(pt.force.is_finite());
        assert!((-1_000_000.0..=1_000_000.0).contains(&pt.x));
        assert!((-1_000_000.0..=1_000_000.0).contains(&pt.y));
        assert!((0.0..=512.0).contains(&pt.width));
        assert!((0.0..=1.0).contains(&pt.force));
    }

    // Verify exact sanitization targets for NaN/Inf and extreme clamps:
    assert_eq!(dec_points[0].x.to_bits(), 0.0_f32.to_bits());
    assert_eq!(dec_points[0].y.to_bits(), 0.0_f32.to_bits());
    assert_eq!(dec_points[0].width.to_bits(), 0.0_f32.to_bits());
    assert_eq!(dec_points[0].force.to_bits(), 0.0_f32.to_bits());
    assert_eq!(dec_points[2].x, 1_000_000.0);
    assert_eq!(dec_points[2].y, -1_000_000.0);
    assert_eq!(dec_points[2].width, 512.0);
    assert_eq!(dec_points[2].force.to_bits(), 0.0_f32.to_bits());
    assert_eq!(dec_points[2].dt_micros, u32::MAX);
    assert_eq!(dec_points[3].x, -1_000_000.0);
    assert_eq!(dec_points[3].y, 1_000_000.0);
    assert_eq!(dec_points[3].width.to_bits(), 0.0_f32.to_bits());
    assert_eq!(dec_points[3].force, 1.0);

    // 0-point and 1-point stroke edge cases (both INKS and INKB+Zstd, plus empty batch).
    assert_zero_and_one_point_edge_cases();
}

fn assert_zero_and_one_point_edge_cases() {
    let empty_batch = encode_strokes_zstd(&[], DEFAULT_ZSTD_LEVEL).expect("encode empty batch");
    assert_eq!(
        decode_strokes_zstd(&empty_batch).expect("decode empty batch"),
        Vec::new()
    );

    let edge_records = vec![
        StrokeRecord {
            id: [0x01; 16],
            brush: BrushKind::Fountain,
            color_rgba8: 0xFF00_0000,
            base_width_pt: 0.0,
            created_at_ms: -1_000,
            author_replica: 0,
            shape_flags: 0,
            brush_blob: Some(make_brush_blob(BrushKind::Fountain, 0xFF00_0000, 0.0, 0)),
            points: Vec::new(),
            point_opacities: None,
        },
        StrokeRecord {
            id: [0x02; 16],
            brush: BrushKind::Pencil,
            color_rgba8: 0xFFFF_FFFF,
            base_width_pt: 512.0,
            created_at_ms: 0,
            author_replica: u64::MAX,
            shape_flags: 0x07,
            brush_blob: Some(make_brush_blob(BrushKind::Pencil, 0xFFFF_FFFF, 512.0, 1)),
            points: Vec::new(),
            point_opacities: Some(Vec::new()),
        },
        StrokeRecord {
            id: [0x03; 16],
            brush: BrushKind::Watercolor,
            color_rgba8: 0x8011_2233,
            base_width_pt: 8.0,
            created_at_ms: 1_765_000_000_000,
            author_replica: 123,
            shape_flags: 0,
            brush_blob: Some(make_brush_blob(BrushKind::Watercolor, 0x8011_2233, 8.0, 2)),
            points: vec![StrokePoint {
                x: 42.25,
                y: -17.75,
                width: 8.0,
                force: 0.75,
                tilt_packed: 0,
                dt_micros: 0,
            }],
            point_opacities: Some(vec![200]),
        },
    ];

    let edge_zst =
        encode_strokes_zstd(&edge_records, DEFAULT_ZSTD_LEVEL).expect("encode edge batch");
    let decoded_edge = decode_strokes_zstd(&edge_zst).expect("decode edge batch");
    assert_eq!(decoded_edge.len(), 3);
    assert_eq!(decoded_edge[0].points, Vec::new());
    assert_eq!(decoded_edge[0].base_width_pt.to_bits(), 0.0_f32.to_bits());
    assert_eq!(decoded_edge[0].created_at_ms, -1_000);
    assert_eq!(decoded_edge[1].points, Vec::new());
    assert_eq!(decoded_edge[1].base_width_pt.to_bits(), 512.0_f32.to_bits());
    assert_eq!(decoded_edge[1].point_opacities, Some(Vec::new()));
    assert_eq!(decoded_edge[1].author_replica, u64::MAX);
    assert_eq!(decoded_edge[2].points.len(), 1);
    assert_eq!(decoded_edge[2].point_opacities, Some(vec![200]));
    assert!((decoded_edge[2].points[0].x - 42.25).abs() <= 0.005);
    assert!((decoded_edge[2].points[0].y - (-17.75)).abs() <= 0.005);
}

#[test]
fn test_inkb_v2_roundtrip_all_nine_persistent_brushes_preserves_exact_brush_config() {
    let mut records = Vec::with_capacity(ALL_PERSISTENT_BRUSHES.len());
    for (idx, &brush) in ALL_PERSISTENT_BRUSHES.iter().enumerate() {
        let color = 0xFF10_0000 | ((idx as u32) << 8) | (0x33 + idx as u32);
        // Sub-0.01pt f32 width to verify v2 preserves exact f32 from brush_blob.
        let width = 1.234_567 + (idx as f32) * 0.777_7;
        let blob = make_brush_blob(brush, color, width, idx as u8);
        let mask = ChannelMask::for_brush(brush);
        records.push(StrokeRecord {
            id: [idx as u8; 16],
            brush,
            color_rgba8: color,
            base_width_pt: width,
            created_at_ms: 1_765_000_000_000 + i64::from(idx as u32),
            author_replica: 100 + idx as u64,
            shape_flags: (idx % 4) as u8,
            brush_blob: Some(blob),
            points: vec![StrokePoint {
                x: 10.0 + idx as f32,
                y: 20.0 + idx as f32,
                width,
                force: 0.5,
                tilt_packed: pack_tilt_bits(400, 900, 1200),
                dt_micros: 4_167,
            }],
            point_opacities: mask.has(ChannelMask::OPACITY).then(|| vec![210]),
        });
    }

    let raw_v2 = encode_strokes_inkb(&records).expect("encode raw INKB v2");
    assert_eq!(&raw_v2[0..4], b"INKB");
    assert_eq!(raw_v2[4], INKB_BATCH_VERSION_V2);
    assert_eq!(raw_v2[5], 0x00);

    let decoded_raw = decode_strokes_inkb(&raw_v2).expect("decode raw INKB v2");
    let zstd_v2 = encode_strokes_zstd(&records, DEFAULT_ZSTD_LEVEL).expect("encode zstd v2");
    let decoded_zstd = decode_strokes_zstd(&zstd_v2).expect("decode zstd v2");
    assert_eq!(decoded_raw, decoded_zstd);
    assert_eq!(decoded_raw.len(), ALL_PERSISTENT_BRUSHES.len());

    for (orig, dec) in records.iter().zip(decoded_raw.iter()) {
        assert_eq!(dec.id, orig.id);
        assert_eq!(dec.brush, orig.brush);
        assert_eq!(dec.color_rgba8, orig.color_rgba8);
        assert_eq!(dec.base_width_pt.to_bits(), orig.base_width_pt.to_bits());
        assert_eq!(dec.brush_blob, orig.brush_blob);
        let orig_cfg = decode_brush_blob(&orig.brush_blob.unwrap()).expect("orig cfg");
        let dec_cfg = decode_brush_blob(&dec.brush_blob.unwrap()).expect("dec cfg");
        assert_eq!(dec_cfg, orig_cfg);
    }

    // Every strict prefix truncation of raw INKB v2 must return Err without panicking.
    for cut in 0..raw_v2.len() {
        assert!(
            decode_strokes_inkb(&raw_v2[..cut]).is_err(),
            "truncated raw INKB v2 at len {cut} must fail"
        );
    }
}

#[test]
fn test_inkb_v1_golden_vector_decodes_with_none_brush_blob() {
    const GOLDEN_INKS: [u8; 13] = [
        0x49, 0x4E, 0x4B, 0x53, 0x01, 0x21, 0x01, 0xC8, 0x01, 0x90, 0x03, 0x64, 0x00,
    ];
    let mut raw_v1 = Vec::new();
    InkbBatchHeader::new_v1(1)
        .expect("v1 header")
        .encode(&mut raw_v1);
    assert_eq!(raw_v1[4], INKB_BATCH_VERSION_V1);
    raw_v1.extend_from_slice(&[0xAB; 16]); // id
    raw_v1.push(BrushKind::Fountain as u8);
    raw_v1.push(0x02); // shape_flags
    raw_v1.extend_from_slice(&0xFF33_4455_u32.to_le_bytes());
    write_varint_u32(&mut raw_v1, quantize_width(2.75) as u32);
    write_zigzag_i64(&mut raw_v1, 1_765_000_000_123);
    write_varint_u64(&mut raw_v1, 77);
    write_varint_u32(&mut raw_v1, GOLDEN_INKS.len() as u32);
    raw_v1.extend_from_slice(&GOLDEN_INKS);

    let decoded_raw = decode_strokes_inkb(&raw_v1).expect("decode raw v1");
    let decoded_zst = decode_strokes_zstd(&zstd_wrap(&raw_v1)).expect("decode zstd v1");
    assert_eq!(decoded_raw, decoded_zst);
    assert_eq!(decoded_raw.len(), 1);
    let rec = &decoded_raw[0];
    assert_eq!(rec.id, [0xAB; 16]);
    assert_eq!(rec.brush, BrushKind::Fountain);
    assert_eq!(rec.shape_flags, 0x02);
    assert_eq!(rec.color_rgba8, 0xFF33_4455);
    assert_eq!(rec.base_width_pt.to_bits(), dequantize_width(275).to_bits());
    assert_eq!(rec.brush_blob, None);
    assert_eq!(rec.points.len(), 1);
}

fn build_v2_with_tampered_second(
    base: &StrokeRecord,
    valid_blob: [u8; BRUSH_BLOB_V1_LEN],
    brush_byte: u8,
    color: u32,
    width_c01: u32,
    blob: [u8; BRUSH_BLOB_V1_LEN],
) -> Vec<u8> {
    let mut raw = Vec::new();
    InkbBatchHeader::new_v2(2).expect("v2").encode(&mut raw);
    let inks = encode_stroke_points_inks(
        &base.points,
        ChannelMask::for_brush(BrushKind::Calligraphy),
        None,
    )
    .expect("inks");
    for (id, b, sf, c, w_c01, bl) in [
        (
            base.id,
            base.brush as u8,
            base.shape_flags,
            base.color_rgba8,
            quantize_width(base.base_width_pt) as u32,
            valid_blob,
        ),
        ([0x22; 16], brush_byte, 0, color, width_c01, blob),
    ] {
        raw.extend_from_slice(&id);
        raw.push(b);
        raw.push(sf);
        raw.extend_from_slice(&c.to_le_bytes());
        write_varint_u32(&mut raw, w_c01);
        write_zigzag_i64(&mut raw, base.created_at_ms);
        write_varint_u64(&mut raw, base.author_replica);
        raw.extend_from_slice(&bl);
        write_varint_u32(&mut raw, inks.len() as u32);
        raw.extend_from_slice(&inks);
    }
    raw
}

fn sample_v2_calligraphy_record() -> (BrushConfigC, [u8; BRUSH_BLOB_V1_LEN], StrokeRecord) {
    let cfg = make_brush_config(BrushKind::Calligraphy, 0xFFAA_BBCC, 3.25, 1);
    let blob = encode_brush_blob(&cfg);
    let record = StrokeRecord {
        id: [0x11; 16],
        brush: BrushKind::Calligraphy,
        color_rgba8: cfg.rgba_packed,
        base_width_pt: cfg.base_width,
        created_at_ms: 1_765_000_000_000,
        author_replica: 9,
        shape_flags: 0,
        brush_blob: Some(blob),
        points: vec![StrokePoint {
            x: 1.0,
            y: 2.0,
            width: 3.25,
            force: 0.0,
            tilt_packed: 0,
            dt_micros: 0,
        }],
        point_opacities: None,
    };
    (cfg, blob, record)
}

#[test]
fn test_inkb_v2_rejects_missing_and_corrupt_brush_blob() {
    let (valid_cfg, valid_blob, base_record) = sample_v2_calligraphy_record();

    let mut missing = base_record.clone();
    missing.brush_blob = None;
    let err = encode_strokes_inkb(std::slice::from_ref(&missing)).expect_err("None must fail");
    assert_eq!(err, CodecError::MissingBrushBlob);
    assert!(matches!(
        InkCoreError::from(err),
        InkCoreError::InvalidArgument { .. }
    ));

    for bad_w in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.01, 512.01] {
        let mut bad = base_record.clone();
        bad.base_width_pt = bad_w;
        let err = encode_strokes_inkb(std::slice::from_ref(&bad)).expect_err("bad stroke width");
        assert!(matches!(err, CodecError::InvalidBrushInput(_)));
        assert!(matches!(
            InkCoreError::from(err),
            InkCoreError::InvalidArgument { .. }
        ));
    }

    let mut bad_version_blob = valid_blob;
    bad_version_blob[0] = 0x02;
    let mut bad_reserved_blob = valid_blob;
    bad_reserved_blob[45] = 0x01;
    let mutate_cfg = |f: fn(&mut BrushConfigC)| -> [u8; BRUSH_BLOB_V1_LEN] {
        let mut c = valid_cfg;
        f(&mut c);
        encode_brush_blob(&c)
    };
    let corrupt_blobs = [
        (bad_version_blob, "bad blob version"),
        (bad_reserved_blob, "non-zero reserved"),
        (mutate_cfg(|c| c.base_width = f32::NAN), "base_width NaN"),
        (
            mutate_cfg(|c| c.base_width = f32::INFINITY),
            "base_width Inf",
        ),
        (mutate_cfg(|c| c.base_width = -0.1), "base_width < 0"),
        (mutate_cfg(|c| c.base_width = 512.01), "base_width > 512"),
        (
            mutate_cfg(|c| c.min_width_mul = f32::NAN),
            "min_width_mul NaN",
        ),
        (mutate_cfg(|c| c.min_width_mul = -0.1), "min_width_mul < 0"),
        (mutate_cfg(|c| c.max_width_mul = 0.1), "max_width_mul < min"),
        (
            mutate_cfg(|c| c.nib_angle_rad = f32::NEG_INFINITY),
            "nib_angle Inf",
        ),
        (mutate_cfg(|c| c.nib_thin = 1.01), "nib_thin > 1"),
        (mutate_cfg(|c| c.streamline = -0.01), "streamline < 0"),
        (mutate_cfg(|c| c.opacity = f32::NAN), "opacity NaN"),
        (mutate_cfg(|c| c.opacity = 1.5), "opacity > 1"),
        (mutate_cfg(|c| c.stamp_spacing = -0.5), "stamp_spacing < 0"),
        (mutate_cfg(|c| c.brush_kind = 8), "laser brush_kind=8"),
        (mutate_cfg(|c| c.brush_kind = 42), "unknown brush_kind"),
        (mutate_cfg(|c| c.width_source = 5), "width_source > 4"),
        (mutate_cfg(|c| c.nib_rule = 3), "nib_rule > 2"),
        (mutate_cfg(|c| c.rotation_mode = 5), "rotation_mode > 4"),
    ];

    for (blob, label) in corrupt_blobs {
        let mut write_rec = base_record.clone();
        write_rec.brush_blob = Some(blob);
        let write_err = encode_strokes_inkb(std::slice::from_ref(&write_rec)).expect_err(label);
        assert!(matches!(write_err, CodecError::InvalidBrushInput(_)));
        assert!(matches!(
            InkCoreError::from(write_err),
            InkCoreError::InvalidArgument { .. }
        ));

        let raw = build_v2_with_tampered_second(
            &base_record,
            valid_blob,
            base_record.brush as u8,
            base_record.color_rgba8,
            quantize_width(base_record.base_width_pt) as u32,
            blob,
        );
        let read_err = decode_strokes_inkb(&raw).expect_err(label);
        assert!(matches!(read_err, CodecError::InvalidBrushBlob(_)));
        assert!(matches!(
            InkCoreError::from(read_err),
            InkCoreError::CorruptPackage { .. }
        ));
    }
}

#[test]
fn test_inkb_v2_rejects_mismatched_header_vs_brush_blob() {
    let (valid_cfg, valid_blob, base_record) = sample_v2_calligraphy_record();

    let mut mismatch_brush = base_record.clone();
    mismatch_brush.brush = BrushKind::Fountain;
    let mut mismatch_color = base_record.clone();
    mismatch_color.color_rgba8 = 0xFF00_0001;
    let mut mismatch_width = base_record.clone();
    mismatch_width.base_width_pt = 4.00;
    for (rec, label) in [
        (&mismatch_brush, "brush mismatch"),
        (&mismatch_color, "color mismatch"),
        (&mismatch_width, "width mismatch"),
    ] {
        let err = encode_strokes_inkb(std::slice::from_ref(rec)).expect_err(label);
        assert!(matches!(err, CodecError::InvalidBrushInput(_)));
        assert!(matches!(
            InkCoreError::from(err),
            InkCoreError::InvalidArgument { .. }
        ));
    }

    for (brush_b, color, width_c01, label) in [
        (
            BrushKind::Fountain as u8,
            valid_cfg.rgba_packed,
            quantize_width(valid_cfg.base_width) as u32,
            "read brush mismatch",
        ),
        (
            valid_cfg.brush_kind,
            0xFF00_0001,
            quantize_width(valid_cfg.base_width) as u32,
            "read color mismatch",
        ),
        (
            valid_cfg.brush_kind,
            valid_cfg.rgba_packed,
            quantize_width(4.00) as u32,
            "read width_c01 mismatch",
        ),
    ] {
        let raw = build_v2_with_tampered_second(
            &base_record,
            valid_blob,
            brush_b,
            color,
            width_c01,
            valid_blob,
        );
        let err = decode_strokes_inkb(&raw).expect_err(label);
        assert!(matches!(err, CodecError::InvalidBrushBlob(_)));
        assert!(matches!(
            InkCoreError::from(err),
            InkCoreError::CorruptPackage { .. }
        ));
    }
}

#[test]
fn test_inkb_v2_brush_flags_accepts_bits_0_to_12_and_rejects_reserved_bits_13_to_31() {
    let (valid_cfg, valid_blob, base_record) = sample_v2_calligraphy_record();

    // All assigned bits 0..=12 (individually and all combined = 0x1FFF) MUST be accepted.
    for bit in 0..=12u32 {
        let mut cfg = valid_cfg;
        cfg.flags = 1u32 << bit;
        let blob = encode_brush_blob(&cfg);
        let mut rec = base_record.clone();
        rec.brush_blob = Some(blob);
        let encoded = encode_strokes_inkb(std::slice::from_ref(&rec))
            .unwrap_or_else(|e| panic!("flag bit {bit} should be accepted: {e}"));
        let decoded = decode_strokes_inkb(&encoded)
            .unwrap_or_else(|e| panic!("flag bit {bit} should decode: {e}"));
        assert_eq!(decoded[0].brush_blob, Some(blob));
    }
    {
        let mut cfg = valid_cfg;
        cfg.flags = 0x1FFF;
        let blob = encode_brush_blob(&cfg);
        let mut rec = base_record.clone();
        rec.brush_blob = Some(blob);
        let encoded = encode_strokes_inkb(std::slice::from_ref(&rec))
            .expect("all assigned bits 0..=12 (0x1FFF) must be accepted");
        let decoded = decode_strokes_inkb(&encoded).expect("decode 0x1FFF");
        assert_eq!(decoded[0].brush_blob, Some(blob));
    }

    // Every reserved bit 13..=31 MUST be rejected on both write (InvalidArgument)
    // and read (CorruptPackage).
    for bit in 13..=31u32 {
        let mut cfg = valid_cfg;
        cfg.flags = (1u32 << bit) | 0x0005;
        let bad_blob = encode_brush_blob(&cfg);

        let mut write_rec = base_record.clone();
        write_rec.brush_blob = Some(bad_blob);
        let write_err = encode_strokes_inkb(std::slice::from_ref(&write_rec))
            .expect_err(&format!("reserved flag bit {bit} must fail write"));
        assert!(
            matches!(write_err, CodecError::InvalidBrushInput(_)),
            "bit {bit} write expected InvalidBrushInput, got {write_err:?}"
        );
        assert!(matches!(
            InkCoreError::from(write_err),
            InkCoreError::InvalidArgument { .. }
        ));

        let raw = build_v2_with_tampered_second(
            &base_record,
            valid_blob,
            base_record.brush as u8,
            base_record.color_rgba8,
            quantize_width(base_record.base_width_pt) as u32,
            bad_blob,
        );
        let read_err = decode_strokes_inkb(&raw)
            .expect_err(&format!("reserved flag bit {bit} must fail read"));
        assert!(
            matches!(read_err, CodecError::InvalidBrushBlob(_)),
            "bit {bit} read expected InvalidBrushBlob, got {read_err:?}"
        );
        assert!(matches!(
            InkCoreError::from(read_err),
            InkCoreError::CorruptPackage { .. }
        ));
    }
}

#[test]
fn raw_batch_limit_precedes_parsing() {
    use ink_doc::codec::header::MAX_DECOMPRESSED_BLOB_BYTES as LIMIT;
    let bytes = vec![0; LIMIT + 1];
    for len in [LIMIT - 1, LIMIT] {
        assert!(matches!(
            decode_strokes_inkb(&bytes[..len]),
            Err(CodecError::InvalidMagic)
        ));
    }
    assert!(matches!(
        decode_strokes_inkb(&bytes),
        Err(CodecError::LimitExceeded(_))
    ));
}

#[test]
fn raw_batch_rejects_invalid_coordinates() {
    use ink_doc::codec::quantize::MAX_ABS_COORD_PT as MAX;
    let (_, _, mut stroke) = sample_v2_calligraphy_record();
    stroke.points[0].x = MAX;
    stroke.points[0].y = -MAX;
    encode_strokes_inkb(std::slice::from_ref(&stroke)).unwrap();
    for v in [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        MAX + 1.,
        -MAX - 1.,
    ] {
        for (x, y) in [(v, 0.), (0., v)] {
            stroke.points[0].x = x;
            stroke.points[0].y = y;
            assert!(matches!(
                encode_strokes_inkb(std::slice::from_ref(&stroke)),
                Err(CodecError::InvalidInput(_))
            ));
        }
    }
}

#[test]
fn raw_batch_accepts_historical_v1_masks_and_rejects_swapped_channels() {
    for brush in ALL_PERSISTENT_BRUSHES {
        // Frozen masks emitted by the v1 writer, independent of the current mapping.
        let mask = match brush {
            BrushKind::Pencil => 0x3f,
            BrushKind::Calligraphy => 0x2d,
            BrushKind::Watercolor => 0x33,
            _ => 0x21,
        };
        assert_eq!(ChannelMask::for_brush(brush), ChannelMask(mask));
        let mut raw = Vec::new();
        InkbBatchHeader::new_v1(1).unwrap().encode(&mut raw);
        raw.extend_from_slice(&[0; 16]);
        raw.push(brush as u8);
        raw.extend_from_slice(&[0; 8]);
        let inks = encode_stroke_points_inks(
            &sample_v2_calligraphy_record().2.points,
            ChannelMask(mask),
            None,
        )
        .unwrap();
        write_varint_u32(&mut raw, inks.len() as u32);
        raw.extend_from_slice(&inks);
        assert_eq!(decode_strokes_inkb(&raw).unwrap()[0].brush, brush);
    }
    let (_, _, mut stroke) = sample_v2_calligraphy_record();
    stroke.brush = BrushKind::Ballpoint;
    stroke.brush_blob = Some(make_brush_blob(
        stroke.brush,
        stroke.color_rgba8,
        stroke.base_width_pt,
        1,
    ));
    let mut raw = encode_strokes_inkb(&[stroke]).unwrap();
    let start = raw.windows(4).position(|w| w == b"INKS").unwrap();
    raw[start + 5] = 0x03;
    for version in [2, 1] {
        if version == 1 {
            raw[4] = 1;
            raw.drain(start - 1 - BRUSH_BLOB_V1_LEN..start - 1);
        }
        assert!(matches!(
            decode_strokes_inkb(&raw),
            Err(CodecError::InvalidChannelMask(3))
        ));
    }
}
