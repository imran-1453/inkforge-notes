//! Comprehensive property-based, golden-vector, compression/speed, fuzz, and edge-case tests
//! for the `T-025` compact binary stroke codec (`INKS` v1 & `INKB` v1 + `Zstd`).

use std::io::Write;
use std::time::Instant;

use ink_doc::codec::header::{
    InkbBatchHeader, InksStrokeHeader, MAX_POINTS_PER_STROKE, MAX_STROKES_PER_BLOB,
};
use ink_doc::codec::quantize::{pack_tilt_bits, unpack_tilt_bits};
use ink_doc::codec::varint::{write_varint_u32, write_zigzag_i32};
use ink_doc::codec::{
    decode_stroke_points_inks, decode_strokes_zstd, encode_stroke_points_inks, encode_strokes_zstd,
    BrushKind, ChannelMask, CodecError, StrokePoint, StrokeRecord, DEFAULT_ZSTD_LEVEL,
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
            let record = StrokeRecord {
                id: [(seed & 0xFF) as u8; 16],
                brush,
                color_rgba8: 0xFF11_2233,
                base_width_pt: 2.25,
                created_at_ms: 1_765_000_000_000_i64.wrapping_add((seed % 10_000).cast_signed()),
                author_replica: seed,
                shape_flags: 0x01,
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
            prop_assert!(within_quant_bound(dec_rec.base_width_pt, record.base_width_pt));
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
            let record = StrokeRecord {
                id: [(seed.wrapping_shr(8) & 0xFF) as u8; 16],
                brush,
                color_rgba8: 0xCC44_5566,
                base_width_pt: 4.5,
                created_at_ms: 1_765_123_456_789,
                author_replica: 99,
                shape_flags: 0,
                points,
                point_opacities: input_opacities,
            };
            let compressed = encode_strokes_zstd(std::slice::from_ref(&record), DEFAULT_ZSTD_LEVEL)
                .expect("encode zstd batch");
            let decoded_batch = decode_strokes_zstd(&compressed).expect("decode zstd batch");
            prop_assert_eq!(decoded_batch.len(), 1);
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
    InkbBatchHeader::new(1)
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
            base_width_pt: f32::NAN,
            created_at_ms: -1_000,
            author_replica: 0,
            shape_flags: 0,
            points: Vec::new(),
            point_opacities: None,
        },
        StrokeRecord {
            id: [0x02; 16],
            brush: BrushKind::Pencil,
            color_rgba8: 0xFFFF_FFFF,
            base_width_pt: f32::INFINITY,
            created_at_ms: 0,
            author_replica: u64::MAX,
            shape_flags: 0x07,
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
    assert_eq!(decoded_edge[1].point_opacities, Some(Vec::new()));
    assert_eq!(decoded_edge[1].author_replica, u64::MAX);
    assert_eq!(decoded_edge[2].points.len(), 1);
    assert_eq!(decoded_edge[2].point_opacities, Some(vec![200]));
    assert!((decoded_edge[2].points[0].x - 42.25).abs() <= 0.005);
    assert!((decoded_edge[2].points[0].y - (-17.75)).abs() <= 0.005);
}
