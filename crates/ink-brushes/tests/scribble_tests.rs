//! Comprehensive TDD, false-positive, bounding-envelope, latency, and property regression tests
//! for `T-010` 0-ms Pure Geometric Scribble-to-Erase (`ScribbleToErase` — 0 ML weights).
//!
//! Verifies every acceptance criterion in `docs/specs/02_brushes_geometry_and_sandbox.md`
//! (`T-010`, lines 574–678) and `.agents/rules/architecture.md` (`< 200 µs` release latency,
//! 0% false positives on cursive `m`/`w`/`e`/`u`/`8`, zero panics, zero `NaN` emissions).

use core::f64::consts::{PI, TAU};
use core::hint::black_box;
use std::time::Instant;

use ink_brushes::{
    evaluate_scribble, BrushCapabilities, BrushDescriptor, BrushKind, InkHitQuery,
    PolylineInkScene, ScribbleConfig, ScribbleDecision, ScribbleDetector, ScribbleMetrics,
    DEFAULT_MAX_PROGRESSION_RATIO, DEFAULT_MAX_STROKE_DURATION_S, DEFAULT_MIN_BBOX_OVERLAP_RATIO,
    DEFAULT_MIN_INK_PASS_RATIO, DEFAULT_MIN_REVERSAL_ANGLE_DEG, DEFAULT_MIN_TURNS,
    DEFAULT_MIN_TURN_REACH_PT,
};
use ink_contracts::StrokePoint;
use proptest::prelude::*;

/// Constructs a synthetic [`StrokePoint`] with deterministic timing and default pressure.
fn make_pt(x: f64, y: f64, width: f32, dt_micros: u32) -> StrokePoint {
    StrokePoint {
        x: x as f32,
        y: y as f32,
        width,
        force: 0.55,
        tilt_packed: 0,
        dt_micros,
    }
}

/// Deterministic `±1.0` hand-tremor offset for reproducible synthetic handwriting and scribbles.
fn hand_jitter(seed: u64, idx: usize, amp: f64) -> (f64, f64) {
    if amp == 0.0 {
        return (0.0, 0.0);
    }
    let sx = seed
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add((idx as u64).wrapping_mul(1_442_695_040_888_963_407))
        .wrapping_add(1);
    let sy = sx
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    let ux = ((sx >> 33) as f64 / f64::from(u32::MAX)) * 2.0 - 1.0;
    let uy = ((sy >> 33) as f64 / f64::from(u32::MAX)) * 2.0 - 1.0;
    (ux * amp, uy * amp)
}

/// Generates a polyline stroke along `(x0, y0) -> (x1, y1)` with `segments + 1` points.
fn make_line_stroke(
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    segments: usize,
    width: f32,
) -> Vec<StrokePoint> {
    let segs = segments.max(1);
    (0..=segs)
        .map(|i| {
            let t = i as f64 / segs as f64;
            make_pt(
                x0 + (x1 - x0) * t,
                y0 + (y1 - y0) * t,
                width,
                if i == 0 { 0 } else { 4_167 },
            )
        })
        .collect()
}

/// Generates a realistic synthetic word stroke spanning `x0..=x1` centered at `y_mid` with
/// slight handwritten vertical modulation.
fn make_word_stroke(x0: f64, x1: f64, y_mid: f64, height: f64, width: f32) -> Vec<StrokePoint> {
    let samples = 48usize;
    (0..=samples)
        .map(|i| {
            let t = i as f64 / samples as f64;
            let x = x0 + (x1 - x0) * t;
            let y = y_mid + 0.45 * height * (t * 6.0 * PI).sin();
            make_pt(x, y, width, if i == 0 { 0 } else { 4_167 })
        })
        .collect()
}

/// Generates a back-and-forth zigzag scribble rotated by `angle_deg`, centered at `(cx, cy)`.
///
/// Produces `passes` oscillation legs (yielding `passes - 1` direction reversals) with total
/// sample count `passes * samples_per_pass + 1`.
#[allow(clippy::too_many_arguments)]
fn make_rotated_scribble(
    cx: f64,
    cy: f64,
    span_len: f64,
    perp_span: f64,
    passes: usize,
    samples_per_pass: usize,
    angle_deg: f64,
    jitter_amp: f64,
    dt_micros: u32,
    seed: u64,
) -> Vec<StrokePoint> {
    let rad = angle_deg.to_radians();
    let (ca, sa) = (rad.cos(), rad.sin());
    let half_u = 0.5 * span_len;
    let half_v = 0.5 * perp_span;
    let total_steps = passes * samples_per_pass;
    let mut out = Vec::with_capacity(total_steps + 1);

    for step in 0..=total_steps {
        let pass_idx = (step / samples_per_pass).min(passes.saturating_sub(1));
        let local_step = step - pass_idx * samples_per_pass;
        let local_t = local_step as f64 / samples_per_pass as f64;
        let global_t = step as f64 / total_steps.max(1) as f64;

        let u = if pass_idx.is_multiple_of(2) {
            -half_u + span_len * local_t
        } else {
            half_u - span_len * local_t
        };
        let v = -half_v + perp_span * global_t;
        let (jx, jy) = hand_jitter(seed, step, jitter_amp);
        let x = cx + u * ca - v * sa + jx;
        let y = cy + u * sa + v * ca + jy;
        out.push(make_pt(x, y, 2.5, if step == 0 { 0 } else { dt_micros }));
    }
    out
}

/// Asserts universal mathematical invariants on every [`ScribbleMetrics`] and [`ScribbleDecision`].
fn assert_decision_invariants(decision: &ScribbleDecision) {
    let m: &ScribbleMetrics = &decision.metrics;
    assert!(m.ink_hit_ratio.is_finite());
    assert!(m.along_one_line_ratio.is_finite());
    assert!(m.progression_ratio.is_finite());
    assert!(m.bounding_envelope_overlap_ratio.is_finite());
    assert!(
        (0.0..=1.0).contains(&m.ink_hit_ratio),
        "ink_hit_ratio out of [0, 1]: {}",
        m.ink_hit_ratio
    );
    assert!(
        (0.0..=1.0).contains(&m.along_one_line_ratio),
        "along_one_line_ratio out of [0, 1]: {}",
        m.along_one_line_ratio
    );
    assert!(
        (0.0..=1.0).contains(&m.progression_ratio),
        "progression_ratio out of [0, 1]: {}",
        m.progression_ratio
    );
    assert!(
        (0.0..=1.0).contains(&m.bounding_envelope_overlap_ratio),
        "bounding_envelope_overlap_ratio out of [0, 1]: {}",
        m.bounding_envelope_overlap_ratio
    );
    assert!(
        m.passes_hitting_ink <= m.total_passes,
        "passes_hitting_ink ({}) > total_passes ({})",
        m.passes_hitting_ink,
        m.total_passes
    );
    assert_eq!(
        decision.is_scribble,
        !decision.target_stroke_ids.is_empty(),
        "is_scribble must match !target_stroke_ids.is_empty()"
    );
    for pair in decision.target_stroke_ids.windows(2) {
        assert!(
            pair[0] < pair[1],
            "target_stroke_ids must be strictly sorted and deduplicated: {:?}",
            decision.target_stroke_ids
        );
    }
}

/// Generates realistic cursive `"m"` / `"mmm"` humps advancing left-to-right with optional slant.
fn make_cursive_m(
    x0: f64,
    y_base: f64,
    humps: usize,
    scale: f64,
    slant: f64,
    seed: u64,
) -> Vec<StrokePoint> {
    let hump_w = 13.0 * scale;
    let hump_h = 18.0 * scale;
    let samples_per_hump = 16usize;
    let mut out = Vec::with_capacity(humps * samples_per_hump + 1);
    let mut idx = 0usize;

    for h in 0..humps {
        let hx = x0 + (h as f64) * hump_w;
        for s in 0..samples_per_hump {
            let t = s as f64 / samples_per_hump as f64;
            let arch = (PI * t).sin();
            let (jx, jy) = hand_jitter(seed, idx, 0.35 * scale);
            let x = hx + hump_w * t + slant * hump_h * arch + jx;
            let y = y_base - hump_h * arch + jy;
            out.push(make_pt(x, y, 2.2, if idx == 0 { 0 } else { 4_167 }));
            idx += 1;
        }
    }
    let end_x = x0 + (humps as f64) * hump_w;
    out.push(make_pt(end_x, y_base, 2.2, 4_167));
    out
}

/// Generates realistic cursive `"w"` / `"www"` / `"u"` / `"uuu"` troughs advancing left-to-right.
fn make_cursive_troughs(
    x0: f64,
    y_base: f64,
    troughs: usize,
    scale: f64,
    width_factor: f64,
    slant: f64,
    seed: u64,
) -> Vec<StrokePoint> {
    let trough_w = 13.5 * scale * width_factor;
    let trough_h = 18.0 * scale;
    let samples_per_trough = 16usize;
    let mut out = Vec::with_capacity(troughs * samples_per_trough + 1);
    let mut idx = 0usize;

    for k in 0..troughs {
        let kx = x0 + (k as f64) * trough_w;
        for s in 0..samples_per_trough {
            let t = s as f64 / samples_per_trough as f64;
            let depth = (PI * t).sin();
            let (jx, jy) = hand_jitter(seed, idx, 0.35 * scale);
            let x = kx + trough_w * t - slant * trough_h * depth + jx;
            let y = (y_base - trough_h) + trough_h * depth + jy;
            out.push(make_pt(x, y, 2.2, if idx == 0 { 0 } else { 4_167 }));
            idx += 1;
        }
    }
    let end_x = x0 + (troughs as f64) * trough_w;
    out.push(make_pt(end_x, y_base - trough_h, 2.2, 4_167));
    out
}

/// Generates realistic cursive `"e"` / `"eee"` slanted loops with slight backward loop curl.
fn make_cursive_e(
    x0: f64,
    y_base: f64,
    loops: usize,
    scale: f64,
    slant: f64,
    seed: u64,
) -> Vec<StrokePoint> {
    let advance_per_loop = 15.0 * scale;
    let rx = 5.5 * scale;
    let ry = 9.0 * scale;
    let samples_per_loop = 24usize;
    let total = loops * samples_per_loop;
    let mut out = Vec::with_capacity(total + 1);

    for i in 0..=total {
        let phase = (i as f64 / samples_per_loop as f64) * TAU;
        let progress = i as f64 / samples_per_loop as f64;
        let (jx, jy) = hand_jitter(seed, i, 0.30 * scale);
        let y_rel = -ry + ry * phase.cos();
        let x = x0 + advance_per_loop * progress - rx * phase.sin() - slant * y_rel + jx;
        let y = y_base + y_rel + jy;
        out.push(make_pt(x, y, 2.2, if i == 0 { 0 } else { 4_167 }));
    }
    out
}

/// Generates realistic cursive `"minimum"` (continuous `m-i-n-i-m-u-m` sequence of arches & stems).
fn make_cursive_minimum(
    x0: f64,
    y_base: f64,
    scale: f64,
    slant: f64,
    seed: u64,
) -> Vec<StrokePoint> {
    // 15 alternating cursive strokes mimicking "m(3) i(1) n(2) i(1) m(3) u(2) m(3)".
    let pattern: [(bool, f64); 15] = [
        (true, 1.0),
        (true, 0.95),
        (true, 0.95),  // m
        (false, 0.85), // i
        (true, 1.0),
        (true, 0.95),  // n
        (false, 0.85), // i
        (true, 1.0),
        (true, 0.95),
        (true, 0.95), // m
        (false, 0.95),
        (false, 0.95), // u
        (true, 1.0),
        (true, 0.95),
        (true, 0.95), // m
    ];
    let step_w = 11.5 * scale;
    let base_h = 17.0 * scale;
    let samples_per_unit = 12usize;
    let mut out = Vec::with_capacity(pattern.len() * samples_per_unit + 1);
    let mut idx = 0usize;

    for (u_idx, &(is_arch, h_mul)) in pattern.iter().enumerate() {
        let ux = x0 + (u_idx as f64) * step_w;
        let h = base_h * h_mul;
        for s in 0..samples_per_unit {
            let t = s as f64 / samples_per_unit as f64;
            let wave = (PI * t).sin();
            let (jx, jy) = hand_jitter(seed, idx, 0.30 * scale);
            let y_off = if is_arch {
                -h * wave
            } else {
                -h * (1.0 - wave)
            };
            let x = ux + step_w * t - slant * y_off + jx;
            let y = y_base + y_off + jy;
            out.push(make_pt(x, y, 2.1, if idx == 0 { 0 } else { 4_167 }));
            idx += 1;
        }
    }
    let end_x = x0 + (pattern.len() as f64) * step_w;
    out.push(make_pt(end_x, y_base, 2.1, 4_167));
    out
}

/// Generates continuous cursive `"888"` (chained Lissajous figure-eights advancing left-to-right).
fn make_cursive_888(
    x0: f64,
    y_mid: f64,
    digits: usize,
    scale: f64,
    slant: f64,
    seed: u64,
) -> Vec<StrokePoint> {
    let digit_step = 20.0 * scale;
    let rx = 7.5 * scale;
    let ry = 12.0 * scale;
    let samples_per_digit = 32usize;
    let mut out = Vec::with_capacity(digits * samples_per_digit + 1);
    let mut idx = 0usize;

    for d in 0..digits {
        let cx = x0 + (d as f64) * digit_step;
        for s in 0..samples_per_digit {
            let t = s as f64 / samples_per_digit as f64;
            let theta = TAU * t;
            let (jx, jy) = hand_jitter(seed, idx, 0.25 * scale);
            let y_rel = ry * theta.sin();
            let x = cx + digit_step * 0.25 * t + rx * (2.0 * theta).sin() - slant * y_rel + jx;
            let y = y_mid + y_rel + jy;
            out.push(make_pt(x, y, 2.2, if idx == 0 { 0 } else { 4_167 }));
            idx += 1;
        }
    }
    let end_x = x0 + (digits as f64) * digit_step;
    out.push(make_pt(end_x, y_mid, 2.2, 4_167));
    out
}

/// Custom [`InkHitQuery`] wrapper whose [`InkHitQuery::stroke_bounding_box`] always returns `None`
/// to exercise the hit-pass bounding-envelope fallback path.
struct NoBboxScene<'a> {
    inner: &'a PolylineInkScene,
}

impl InkHitQuery for NoBboxScene<'_> {
    fn query_segment_hits(
        &self,
        p0: [f32; 2],
        p1: [f32; 2],
        radius_pt: f32,
        out_ids: &mut Vec<u64>,
    ) {
        self.inner.query_segment_hits(p0, p1, radius_pt, out_ids);
    }
}

/// Custom [`InkHitQuery`] returning a non-finite bounding box to verify non-finite fallback safety.
struct NanBboxScene<'a> {
    inner: &'a PolylineInkScene,
}

impl InkHitQuery for NanBboxScene<'_> {
    fn query_segment_hits(
        &self,
        p0: [f32; 2],
        p1: [f32; 2],
        radius_pt: f32,
        out_ids: &mut Vec<u64>,
    ) {
        self.inner.query_segment_hits(p0, p1, radius_pt, out_ids);
    }

    fn stroke_bounding_box(&self, _stroke_id: u64) -> Option<([f32; 2], [f32; 2])> {
        Some(([f32::NAN, 0.0], [f32::INFINITY, 100.0]))
    }
}

mod scribble {
    use super::*;

    /// Verifies multi-stroke / multi-word target sorting, deduplication, and brush eligibility.
    fn verify_multi_stroke_and_eligible_brushes(detector: &ScribbleDetector) {
        let fountain = BrushDescriptor::preset(BrushKind::Fountain);
        let ballpoint = BrushDescriptor::preset(BrushKind::Ballpoint);
        let pencil = BrushDescriptor::preset(BrushKind::GraphitePencil);

        let mut multi_scene = PolylineInkScene::new();
        // Intentionally insert IDs out of ascending order.
        multi_scene.add_stroke_for_brush(
            42,
            &fountain,
            &make_word_stroke(100.0, 155.0, 96.0, 12.0, 2.5),
        );
        multi_scene.add_stroke_for_brush(
            7,
            &ballpoint,
            &make_word_stroke(145.0, 210.0, 104.0, 12.0, 2.5),
        );
        multi_scene.add_stroke_for_brush(
            19,
            &pencil,
            &make_word_stroke(115.0, 195.0, 100.0, 16.0, 2.5),
        );
        // Distant stroke must not be hit.
        multi_scene.add_stroke_for_brush(
            88,
            &fountain,
            &make_word_stroke(320.0, 400.0, 220.0, 14.0, 2.5),
        );

        let multi_scribble =
            make_rotated_scribble(155.0, 100.0, 120.0, 20.0, 8, 12, 18.0, 0.3, 4_167, 9);
        let eligible_brushes = [
            BrushKind::Fountain,
            BrushKind::Flow,
            BrushKind::Ballpoint,
            BrushKind::ItalicCalligraphy,
            BrushKind::GraphitePencil,
        ];
        for kind in eligible_brushes {
            let desc = BrushDescriptor::preset(kind);
            assert!(ScribbleDetector::is_brush_eligible(&desc));
            let decision = detector.evaluate_for_brush(&multi_scribble, &desc, &multi_scene);
            assert_decision_invariants(&decision);
            assert!(
                decision.is_scribble,
                "eligible writing brush {kind:?} must trigger scribble-to-erase"
            );
            assert_eq!(
                decision.target_stroke_ids,
                vec![7, 19, 42],
                "multi-stroke target IDs must be sorted and deduplicated for {kind:?}"
            );
        }
    }

    #[test]
    fn true_positive_horizontal_and_diagonal_scribble_over_ink() {
        let detector = ScribbleDetector::with_defaults();
        let cfg = ScribbleConfig::default();

        // Verify canonical default constants match Spec 02 T-010.
        assert_eq!(cfg.min_turns, DEFAULT_MIN_TURNS);
        assert!((cfg.min_turn_reach_pt - DEFAULT_MIN_TURN_REACH_PT).abs() < 1e-12);
        assert!((cfg.min_ink_pass_ratio - DEFAULT_MIN_INK_PASS_RATIO).abs() < 1e-12);
        assert!((cfg.min_reversal_angle_deg - DEFAULT_MIN_REVERSAL_ANGLE_DEG).abs() < 1e-12);
        assert!((cfg.max_progression_ratio - DEFAULT_MAX_PROGRESSION_RATIO).abs() < 1e-12);
        assert!((cfg.max_stroke_duration_s - DEFAULT_MAX_STROKE_DURATION_S).abs() < 1e-12);
        assert!((cfg.min_bbox_overlap_ratio - DEFAULT_MIN_BBOX_OVERLAP_RATIO).abs() < 1e-12);

        // Build a realistic word stroke at x in [100, 220], y ~ 100, plus a distant bystander stroke.
        let mut scene = PolylineInkScene::new();
        let fountain = BrushDescriptor::preset(BrushKind::Fountain);
        scene.add_stroke_for_brush(
            101,
            &fountain,
            &make_word_stroke(100.0, 220.0, 100.0, 18.0, 2.5),
        );
        scene.add_stroke_for_brush(
            999,
            &fountain,
            &make_word_stroke(400.0, 520.0, 300.0, 18.0, 2.5),
        );

        // 1) Horizontal (0°), vertical (90°), 35° diagonal, and -35° diagonal 7-pass (6 turns) scribbles.
        let cases: [(&str, f64, f64, f64); 4] = [
            ("horizontal_0deg", 0.0, 110.0, 16.0),
            ("diagonal_35deg", 35.0, 105.0, 16.0),
            ("diagonal_neg35deg", -35.0, 105.0, 16.0),
            ("vertical_90deg", 90.0, 95.0, 18.0),
        ];

        for (label, angle_deg, span_len, perp_span) in cases {
            // For vertical scribble, place a vertical handwritten column/stroke (90° analog of a
            // word stroke) so vertical back-and-forth passes genuinely cross the ink.
            let mut local_scene = scene.clone();
            if (angle_deg - 90.0).abs() < 1e-6 {
                local_scene.clear();
                let vertical_ink: Vec<StrokePoint> = (0..=48)
                    .map(|i| {
                        let t = f64::from(i) / 48.0;
                        let y = 55.0 + 90.0 * t;
                        let x = 160.0 + 10.0 * (t * 6.0 * PI).sin();
                        make_pt(x, y, 2.5, if i == 0 { 0 } else { 4_167 })
                    })
                    .collect();
                local_scene.add_stroke_for_brush(101, &fountain, &vertical_ink);
            }

            let scribble = make_rotated_scribble(
                160.0, 100.0, span_len, perp_span, 7, 12, angle_deg, 0.4, 4_167, 77,
            );
            let decision = evaluate_scribble(&scribble, true, &local_scene, cfg);
            assert_decision_invariants(&decision);
            assert!(
                decision.is_scribble,
                "{label}: expected true positive, got metrics={:?}",
                decision.metrics
            );
            assert_eq!(
                decision.target_stroke_ids,
                vec![101],
                "{label}: expected only target stroke [101], got {:?}",
                decision.target_stroke_ids
            );
            assert!(decision.metrics.turns >= 5);
            assert!(decision.metrics.ink_hit_ratio >= 0.75);
            assert!(decision.metrics.progression_ratio <= 0.42);
        }

        // 2) Multi-stroke / multi-word target selection + all eligible writing brushes.
        verify_multi_stroke_and_eligible_brushes(&detector);
    }

    #[test]
    fn blank_paper_scribble_never_triggers() {
        let empty_scene = PolylineInkScene::new();
        assert!(empty_scene.is_empty());

        let scribble_8_passes =
            make_rotated_scribble(180.0, 140.0, 110.0, 18.0, 8, 12, 0.0, 0.35, 4_167, 11);
        let decision = evaluate_scribble(
            &scribble_8_passes,
            true,
            &empty_scene,
            ScribbleConfig::default(),
        );
        assert_decision_invariants(&decision);
        assert!(
            !decision.is_scribble,
            "scribble on blank paper must never trigger"
        );
        assert_eq!(decision.target_stroke_ids, Vec::<u64>::new());
        assert_eq!(decision.metrics.passes_hitting_ink, 0);
        assert_eq!(decision.metrics.ink_hit_ratio, 0.0);
        assert!(decision.metrics.turns >= 5);

        // Same scribble on a populated page, but drawn in an empty margin away from existing ink.
        let mut populated_scene = PolylineInkScene::new();
        populated_scene.add_stroke(1, true, &make_word_stroke(500.0, 620.0, 420.0, 18.0, 2.5));
        let off_ink = evaluate_scribble(
            &scribble_8_passes,
            true,
            &populated_scene,
            ScribbleConfig::default(),
        );
        assert_decision_invariants(&off_ink);
        assert!(!off_ink.is_scribble);
        assert_eq!(off_ink.target_stroke_ids, Vec::<u64>::new());
        assert_eq!(off_ink.metrics.passes_hitting_ink, 0);
    }

    #[test]
    fn zero_false_positives_cursive_m_w_e_u_8() {
        let cfg = ScribbleConfig::default();

        // Scene 1: Existing text sitting immediately above/nearby (typical line-below handwriting).
        let mut near_scene = PolylineInkScene::new();
        near_scene.add_stroke(10, true, &make_word_stroke(40.0, 420.0, 74.0, 16.0, 2.5));
        near_scene.add_stroke(11, true, &make_word_stroke(40.0, 420.0, 134.0, 16.0, 2.5));

        // Scene 2: Adversarial dense ink directly underneath the cursive baseline so nearly every
        // cursive segment would collide with existing ink if geometry failed to exclude cursive.
        let mut over_ink_scene = PolylineInkScene::new();
        for row in 0..5 {
            let y = 84.0 + f64::from(row) * 7.5;
            over_ink_scene.add_stroke(
                100 + row as u64,
                true,
                &make_line_stroke(30.0, y, 520.0, y, 32, 2.5),
            );
        }

        let scales = [0.6_f64, 1.0, 1.6, 2.4];
        let slants = [0.0_f64, 0.20];

        let mut total_cases_checked = 0usize;

        for &scale in &scales {
            for &slant in &slants {
                let candidates: [(&str, Vec<StrokePoint>); 10] = [
                    ("m", make_cursive_m(50.0, 108.0, 3, scale, slant, 1)),
                    ("mmm", make_cursive_m(50.0, 108.0, 9, scale, slant, 2)),
                    (
                        "w",
                        make_cursive_troughs(50.0, 108.0, 2, scale, 1.0, slant, 3),
                    ),
                    (
                        "www",
                        make_cursive_troughs(50.0, 108.0, 7, scale, 1.0, slant, 4),
                    ),
                    ("e", make_cursive_e(50.0, 108.0, 1, scale, slant, 5)),
                    ("eee", make_cursive_e(50.0, 108.0, 6, scale, slant, 6)),
                    (
                        "u",
                        make_cursive_troughs(50.0, 108.0, 2, scale, 0.85, slant, 7),
                    ),
                    (
                        "uuu",
                        make_cursive_troughs(50.0, 108.0, 6, scale, 0.85, slant, 8),
                    ),
                    (
                        "minimum",
                        make_cursive_minimum(50.0, 108.0, scale, slant, 9),
                    ),
                    ("888", make_cursive_888(50.0, 100.0, 3, scale, slant, 10)),
                ];

                for (name, stroke) in &candidates {
                    for (scene_label, scene) in
                        [("near_ink", &near_scene), ("over_ink", &over_ink_scene)]
                    {
                        let decision = evaluate_scribble(stroke, true, scene, cfg);
                        assert_decision_invariants(&decision);
                        assert!(
                        !decision.is_scribble,
                        "FALSE POSITIVE on cursive '{name}' ({scene_label}, scale={scale}, slant={slant}): metrics={:?}, targets={:?}",
                        decision.metrics,
                        decision.target_stroke_ids
                    );
                        total_cases_checked += 1;
                    }
                }
            }
        }

        assert_eq!(total_cases_checked, 160);
    }

    #[test]
    fn underline_and_wave_near_ink_never_triggers() {
        let cfg = ScribbleConfig::default();

        // Construct a word stroke with an L-shaped tall descender on the far left (x=80, y=90..135)
        // and main horizontal text at (x=80..240, y=90..94). Its AABB is [78..242] x [88..137].
        let mut word_with_descender = make_line_stroke(80.0, 135.0, 80.0, 92.0, 12, 2.5);
        word_with_descender.extend(make_line_stroke(82.0, 92.0, 240.0, 92.0, 28, 2.5));

        let mut scene = PolylineInkScene::new();
        scene.add_stroke(55, true, &word_with_descender);

        // 1) Straight underline drawn inside the word's AABB (x=105..235, y=118) without touching ink.
        let straight_underline = make_line_stroke(105.0, 118.0, 235.0, 118.0, 32, 2.5);
        let d_straight = evaluate_scribble(&straight_underline, true, &scene, cfg);
        assert_decision_invariants(&d_straight);
        assert!(!d_straight.is_scribble);

        // 2) Wavy underline drawn right under the text (x=105..235, y=116 ± 6), strictly inside
        //    the word's AABB [78..242] x [88..137] yet never touching the stroke segments at y=92.
        let wavy_underline: Vec<StrokePoint> = (0..=80)
            .map(|i| {
                let t = f64::from(i) / 80.0;
                let x = 105.0 + 130.0 * t;
                let y = 116.0 + 6.0 * (t * 8.0 * PI).sin();
                make_pt(x, y, 2.5, if i == 0 { 0 } else { 4_167 })
            })
            .collect();
        let d_wave = evaluate_scribble(&wavy_underline, true, &scene, cfg);
        assert_decision_invariants(&d_wave);
        assert!(!d_wave.is_scribble);
        assert_eq!(d_wave.metrics.passes_hitting_ink, 0);

        // 3) Even an 8-pass back-and-forth scribble-shaped underline drawn inside the word's AABB
        //    (x=105..235, y=114..126) where passes miss the actual ink segments at y=92 must NOT erase!
        let back_and_forth_under =
            make_rotated_scribble(170.0, 120.0, 120.0, 12.0, 8, 12, 0.0, 0.2, 4_167, 33);
        let d_bf = evaluate_scribble(&back_and_forth_under, true, &scene, cfg);
        assert_decision_invariants(&d_bf);
        assert!(
            !d_bf.is_scribble,
            "AABB-overlapping underline whose passes miss actual ink must never trigger"
        );
        assert_eq!(d_bf.metrics.passes_hitting_ink, 0);
        assert_eq!(d_bf.target_stroke_ids, Vec::<u64>::new());

        // 4) Single-pass graze: a scribble positioned so only 1 edge pass grazes the ink while the
        //    other 7 passes sit in blank margin -> ink_hit_ratio < 0.75 & pass_count < 2 => false.
        let mut simple_scene = PolylineInkScene::new();
        simple_scene.add_stroke(
            66,
            true,
            &make_line_stroke(100.0, 90.0, 220.0, 90.0, 24, 2.5),
        );
        let single_graze =
            make_rotated_scribble(160.0, 108.0, 110.0, 32.0, 8, 12, 0.0, 0.0, 4_167, 44);
        let d_graze = evaluate_scribble(&single_graze, true, &simple_scene, cfg);
        assert_decision_invariants(&d_graze);
        assert!(
            !d_graze.is_scribble,
            "scribble below ink that only grazes ink on 1 pass must not trigger: {:?}",
            d_graze.metrics
        );
    }

    #[test]
    fn highlighter_tape_and_laser_never_trigger_or_erased() {
        let detector = ScribbleDetector::with_defaults();
        let cfg = ScribbleConfig::default();

        let scribble = make_rotated_scribble(160.0, 100.0, 110.0, 18.0, 8, 12, 0.0, 0.3, 4_167, 51);
        let word = make_word_stroke(100.0, 220.0, 100.0, 18.0, 2.5);

        // 1) Explicit `brush_is_eligible = false` always returns false even over erasable ink.
        let mut erasable_scene = PolylineInkScene::new();
        erasable_scene.add_stroke(1, true, &word);
        let ineligible_direct = evaluate_scribble(&scribble, false, &erasable_scene, cfg);
        assert_decision_invariants(&ineligible_direct);
        assert!(!ineligible_direct.is_scribble);
        assert_eq!(ineligible_direct.target_stroke_ids, Vec::<u64>::new());

        // 2) Ineligible brush presets never trigger `evaluate_for_brush`, even if capabilities are tampered.
        let ineligible_kinds = [
            BrushKind::Highlighter,
            BrushKind::MaskingTape,
            BrushKind::LaserPointer,
            BrushKind::TechnicalUnderline,
            BrushKind::Watercolor,
            BrushKind::SoftBrush,
            BrushKind::DashedPen,
            BrushKind::DottedPen,
        ];
        for kind in ineligible_kinds {
            let mut desc = BrushDescriptor::preset(kind);
            assert!(
                !ScribbleDetector::is_brush_eligible(&desc),
                "{kind:?} must not be scribble-eligible"
            );
            let d1 = detector.evaluate_for_brush(&scribble, &desc, &erasable_scene);
            assert_decision_invariants(&d1);
            assert!(!d1.is_scribble, "{kind:?} must never trigger scribble");

            // Even with forced SCRIBBLE_ELIGIBLE bit, non-writing brush kinds remain ineligible.
            desc.capabilities
                .insert(BrushCapabilities::SCRIBBLE_ELIGIBLE);
            assert!(
                !ScribbleDetector::is_brush_eligible(&desc),
                "{kind:?} with forced SCRIBBLE_ELIGIBLE bit must still be rejected"
            );
            let d2 = detector.evaluate_for_brush(&scribble, &desc, &erasable_scene);
            assert!(!d2.is_scribble);
        }

        // Removing SCRIBBLE_ELIGIBLE from a Fountain pen disables scribble triggering.
        let mut fountain_disabled = BrushDescriptor::preset(BrushKind::Fountain);
        fountain_disabled
            .capabilities
            .remove(BrushCapabilities::SCRIBBLE_ELIGIBLE);
        assert!(!ScribbleDetector::is_brush_eligible(&fountain_disabled));
        assert!(
            !detector
                .evaluate_for_brush(&scribble, &fountain_disabled, &erasable_scene)
                .is_scribble
        );

        // 3) Scene containing ONLY Highlighter and MaskingTape strokes is completely protected.
        let fountain = BrushDescriptor::preset(BrushKind::Fountain);
        let highlighter = BrushDescriptor::preset(BrushKind::Highlighter);
        let tape = BrushDescriptor::preset(BrushKind::MaskingTape);

        let mut protected_only_scene = PolylineInkScene::new();
        protected_only_scene.add_stroke_for_brush(201, &highlighter, &word);
        protected_only_scene.add_stroke_for_brush(202, &tape, &word);
        assert_eq!(protected_only_scene.len(), 2);

        let d_protected = detector.evaluate_for_brush(&scribble, &fountain, &protected_only_scene);
        assert_decision_invariants(&d_protected);
        assert!(
            !d_protected.is_scribble,
            "Highlighter and MaskingTape strokes must never be erased by scribble"
        );
        assert_eq!(d_protected.target_stroke_ids, Vec::<u64>::new());

        // 4) Mixed scene: Fountain + GraphitePencil erased, Highlighter + MaskingTape preserved.
        let pencil = BrushDescriptor::preset(BrushKind::GraphitePencil);
        let mut mixed_scene = PolylineInkScene::new();
        mixed_scene.add_stroke_for_brush(301, &highlighter, &word);
        mixed_scene.add_stroke_for_brush(302, &fountain, &word);
        mixed_scene.add_stroke_for_brush(303, &tape, &word);
        mixed_scene.add_stroke_for_brush(
            304,
            &pencil,
            &make_word_stroke(105.0, 215.0, 102.0, 14.0, 2.5),
        );

        let d_mixed = detector.evaluate_for_brush(&scribble, &fountain, &mixed_scene);
        assert_decision_invariants(&d_mixed);
        assert!(d_mixed.is_scribble);
        assert_eq!(d_mixed.target_stroke_ids, vec![302, 304]);
    }

    #[test]
    fn duration_length_and_degenerate_nan_guards() {
        let cfg = ScribbleConfig::default();
        let mut scene = PolylineInkScene::new();
        scene.add_stroke(1, true, &make_word_stroke(100.0, 220.0, 100.0, 18.0, 2.5));

        // 1) Duration > 3.5 s rejected (8 passes * 12 samples = 96 steps; 40_000 us/step = 3.84 s).
        let slow_scribble =
            make_rotated_scribble(160.0, 100.0, 110.0, 16.0, 8, 12, 0.0, 0.2, 40_000, 61);
        let d_slow = evaluate_scribble(&slow_scribble, true, &scene, cfg);
        assert_decision_invariants(&d_slow);
        assert!(!d_slow.is_scribble, "stroke > 3.5 s must be rejected");

        // Duration just under 3.5 s (96 steps * 35_000 us = 3.36 s) still passes.
        let fast_enough =
            make_rotated_scribble(160.0, 100.0, 110.0, 16.0, 8, 12, 0.0, 0.2, 35_000, 61);
        let d_fast = evaluate_scribble(&fast_enough, true, &scene, cfg);
        assert_decision_invariants(&d_fast);
        assert!(d_fast.is_scribble, "stroke at 3.36 s (< 3.5 s) should pass");

        // Overflowing dt_micros saturation check (must not wrap to small duration).
        let mut overflow_dt = fast_enough.clone();
        for pt in &mut overflow_dt {
            pt.dt_micros = u32::MAX;
        }
        let d_overflow = evaluate_scribble(&overflow_dt, true, &scene, cfg);
        assert_decision_invariants(&d_overflow);
        assert!(!d_overflow.is_scribble);

        // 2) Short arc length < 45 pt rejected (7 passes * 4.5 pt = ~32 pt total).
        let tiny_scribble =
            make_rotated_scribble(160.0, 100.0, 4.5, 2.0, 7, 4, 0.0, 0.0, 4_167, 62);
        let d_tiny = evaluate_scribble(&tiny_scribble, true, &scene, cfg);
        assert_decision_invariants(&d_tiny);
        assert!(!d_tiny.is_scribble, "stroke < 45 pt must be rejected");

        // 3) Fewer than 10 finite points (empty, 1 point, 9 points, and 15 points with 6 NaNs).
        for len in [0usize, 1, 5, 9] {
            let pts: Vec<StrokePoint> = (0..len)
                .map(|i| make_pt(100.0 + (i as f64) * 15.0, 100.0, 2.5, 4_167))
                .collect();
            let d = evaluate_scribble(&pts, true, &scene, cfg);
            assert_decision_invariants(&d);
            assert!(!d.is_scribble);
        }

        let mut mostly_nan = Vec::new();
        for i in 0..9 {
            mostly_nan.push(make_pt(100.0 + f64::from(i) * 15.0, 100.0, 2.5, 4_167));
        }
        for _ in 0..6 {
            mostly_nan.push(StrokePoint {
                x: f32::NAN,
                y: f32::INFINITY,
                width: f32::NAN,
                force: f32::NAN,
                tilt_packed: 0,
                dt_micros: 4_167,
            });
        }
        let d_mostly_nan = evaluate_scribble(&mostly_nan, true, &scene, cfg);
        assert_decision_invariants(&d_mostly_nan);
        assert!(!d_mostly_nan.is_scribble);

        // 4) All NaN / +Inf / -Inf coordinates & zero-length coincident points never panic or emit NaN.
        let degenerate_sets: [Vec<StrokePoint>; 3] = [
            vec![
                StrokePoint {
                    x: f32::NAN,
                    y: f32::NEG_INFINITY,
                    width: f32::INFINITY,
                    force: f32::NAN,
                    tilt_packed: 0,
                    dt_micros: 4_167,
                };
                32
            ],
            vec![make_pt(160.0, 100.0, 2.5, 4_167); 40],
            vec![
                StrokePoint {
                    x: f32::MAX,
                    y: f32::MIN,
                    width: -5.0,
                    force: 0.0,
                    tilt_packed: 0,
                    dt_micros: 0,
                };
                24
            ],
        ];
        for pts in &degenerate_sets {
            let d = evaluate_scribble(pts, true, &scene, cfg);
            assert_decision_invariants(&d);
            assert!(!d.is_scribble);
        }

        // 5) Corrupted/non-finite ScribbleConfig sanitizes to safe defaults without panics or NaN.
        let bad_cfg = ScribbleConfig {
            min_turns: 0,
            min_turn_reach_pt: f64::NAN,
            min_ink_pass_ratio: f64::INFINITY,
            min_reversal_angle_deg: f64::NEG_INFINITY,
            max_progression_ratio: f64::NAN,
            max_stroke_duration_s: -10.0,
            min_bbox_overlap_ratio: f64::NAN,
        };
        let sanitized = bad_cfg.sanitized();
        assert_eq!(sanitized.min_turns, 1);
        assert!((sanitized.min_turn_reach_pt - DEFAULT_MIN_TURN_REACH_PT).abs() < 1e-12);
        assert!((sanitized.min_ink_pass_ratio - DEFAULT_MIN_INK_PASS_RATIO).abs() < 1e-12);
        assert!((sanitized.min_reversal_angle_deg - DEFAULT_MIN_REVERSAL_ANGLE_DEG).abs() < 1e-12);
        assert!((sanitized.max_progression_ratio - DEFAULT_MAX_PROGRESSION_RATIO).abs() < 1e-12);
        assert!((sanitized.max_stroke_duration_s - DEFAULT_MAX_STROKE_DURATION_S).abs() < 1e-12);
        assert!((sanitized.min_bbox_overlap_ratio - DEFAULT_MIN_BBOX_OVERLAP_RATIO).abs() < 1e-12);

        let d_bad_cfg = evaluate_scribble(&fast_enough, true, &scene, bad_cfg);
        assert_decision_invariants(&d_bad_cfg);
        assert!(d_bad_cfg.is_scribble);
    }

    #[test]
    fn bounding_envelope_overlap_and_custom_config() {
        // 1) Bounding-envelope overlap guard:
        //    Target stroke forms a rectangle border x in [20..124], y in [82..118] (width 104, height 36).
        //    Candidate scribble spans x in [114..244], y in [82..118] (width 130, height 36).
        //    Every horizontal pass crosses the right vertical stroke edge at x=124 (100% pass hit ratio),
        //    yet the narrowed bounding envelope overlaps only a thin sliver (~4%) of the target AABB.
        let mut edge_box_stroke = make_line_stroke(20.0, 82.0, 124.0, 82.0, 16, 2.5);
        edge_box_stroke.extend(make_line_stroke(124.0, 82.0, 124.0, 118.0, 16, 2.5));
        edge_box_stroke.extend(make_line_stroke(124.0, 118.0, 20.0, 118.0, 16, 2.5));

        let mut edge_scene = PolylineInkScene::new();
        edge_scene.add_stroke(500, true, &edge_box_stroke);

        let edge_scribble =
            make_rotated_scribble(179.0, 100.0, 130.0, 32.0, 8, 12, 0.0, 0.0, 4_167, 71);

        let d_default =
            evaluate_scribble(&edge_scribble, true, &edge_scene, ScribbleConfig::default());
        assert_decision_invariants(&d_default);
        assert!(
            d_default.metrics.ink_hit_ratio >= 0.75,
            "passes should hit the right edge of the target stroke: {:?}",
            d_default.metrics
        );
        assert!(
            d_default.metrics.bounding_envelope_overlap_ratio < DEFAULT_MIN_BBOX_OVERLAP_RATIO,
            "envelope overlap should be below default 0.35: {}",
            d_default.metrics.bounding_envelope_overlap_ratio
        );
        assert!(
            !d_default.is_scribble,
            "low bounding-envelope overlap must prevent erasing target stroke"
        );

        // Lowering `min_bbox_overlap_ratio` below the measured overlap accepts the same scribble.
        let relaxed_overlap_cfg = ScribbleConfig {
            min_bbox_overlap_ratio: 0.01,
            ..ScribbleConfig::default()
        };
        let d_relaxed_overlap =
            evaluate_scribble(&edge_scribble, true, &edge_scene, relaxed_overlap_cfg);
        assert_decision_invariants(&d_relaxed_overlap);
        assert!(d_relaxed_overlap.is_scribble);
        assert_eq!(d_relaxed_overlap.target_stroke_ids, vec![500]);

        // 2) Fallback bounding-envelope path when `InkHitQuery::stroke_bounding_box` returns `None`
        //    or non-finite bounds.
        let mut word_scene = PolylineInkScene::new();
        word_scene.add_stroke(77, true, &make_word_stroke(100.0, 220.0, 100.0, 18.0, 2.5));
        let word_scribble =
            make_rotated_scribble(160.0, 100.0, 110.0, 18.0, 7, 12, 0.0, 0.25, 4_167, 72);

        let no_bbox = NoBboxScene { inner: &word_scene };
        let d_no_bbox =
            evaluate_scribble(&word_scribble, true, &no_bbox, ScribbleConfig::default());
        assert_decision_invariants(&d_no_bbox);
        assert!(d_no_bbox.is_scribble);
        assert_eq!(d_no_bbox.target_stroke_ids, vec![77]);

        let nan_bbox = NanBboxScene { inner: &word_scene };
        let d_nan_bbox =
            evaluate_scribble(&word_scribble, true, &nan_bbox, ScribbleConfig::default());
        assert_decision_invariants(&d_nan_bbox);
        assert!(d_nan_bbox.is_scribble);
        assert_eq!(d_nan_bbox.target_stroke_ids, vec![77]);

        // 3) Custom ScribbleConfig thresholds (min_turns, min_turn_reach_pt, max_stroke_duration_s,
        //    min_reversal_angle_deg, max_progression_ratio).
        let strict_turns = ScribbleConfig {
            min_turns: 10,
            ..ScribbleConfig::default()
        };
        assert!(!evaluate_scribble(&word_scribble, true, &word_scene, strict_turns).is_scribble);

        let strict_reach = ScribbleConfig {
            min_turn_reach_pt: 150.0,
            ..ScribbleConfig::default()
        };
        assert!(!evaluate_scribble(&word_scribble, true, &word_scene, strict_reach).is_scribble);

        let strict_duration = ScribbleConfig {
            max_stroke_duration_s: 0.05,
            ..ScribbleConfig::default()
        };
        assert!(!evaluate_scribble(&word_scribble, true, &word_scene, strict_duration).is_scribble);

        let strict_angle = ScribbleConfig {
            min_reversal_angle_deg: 179.9,
            ..ScribbleConfig::default()
        };
        assert!(!evaluate_scribble(&word_scribble, true, &word_scene, strict_angle).is_scribble);

        let strict_prog = ScribbleConfig {
            max_progression_ratio: 0.001,
            ..ScribbleConfig::default()
        };
        assert!(!evaluate_scribble(&word_scribble, true, &word_scene, strict_prog).is_scribble);

        // Detector config accessor round-trip.
        let custom_detector = ScribbleDetector::new(relaxed_overlap_cfg);
        assert_eq!(custom_detector.config(), relaxed_overlap_cfg);
    }

    #[test]
    fn zero_ms_latency_sla() {
        let detector = ScribbleDetector::with_defaults();

        // Populate a realistic page with 20 strokes (target word + 19 surrounding notes).
        let mut scene = PolylineInkScene::new();
        scene.add_stroke(1, true, &make_word_stroke(100.0, 220.0, 100.0, 18.0, 2.5));
        for i in 1..20u64 {
            let y = 160.0 + (i as f64) * 32.0;
            scene.add_stroke(i + 1, true, &make_word_stroke(80.0, 280.0, y, 16.0, 2.2));
        }

        // Build an exact 150-point scribble candidate (10 passes * 15 samples - trim last -> 150 pts).
        let mut candidate =
            make_rotated_scribble(160.0, 100.0, 112.0, 18.0, 10, 15, 22.0, 0.35, 4_167, 81);
        candidate.truncate(150);
        assert_eq!(candidate.len(), 150);

        // Sanity check before timing.
        let sanity = detector.evaluate(&candidate, true, &scene);
        assert_decision_invariants(&sanity);
        assert!(sanity.is_scribble);
        assert_eq!(sanity.target_stroke_ids, vec![1]);

        // Warmup runs.
        for _ in 0..25 {
            let res = detector.evaluate(black_box(&candidate), black_box(true), black_box(&scene));
            black_box(res);
        }

        // Measure 101 runs and compute median and mean latency in microseconds.
        let runs = 101usize;
        let mut samples_us = Vec::with_capacity(runs);
        let mut sum_us = 0.0_f64;
        for _ in 0..runs {
            let start = Instant::now();
            let res = detector.evaluate(black_box(&candidate), black_box(true), black_box(&scene));
            let elapsed_us = start.elapsed().as_secs_f64() * 1_000_000.0;
            black_box(res);
            samples_us.push(elapsed_us);
            sum_us += elapsed_us;
        }
        samples_us.sort_by(f64::total_cmp);
        let median_us = samples_us[samples_us.len() / 2];
        let mean_us = sum_us / (runs as f64);

        // Strict < 200 µs SLA in release builds; generous safe ceiling in unoptimized debug builds.
        #[cfg(not(debug_assertions))]
        let budget_us = 200.0_f64;
        #[cfg(debug_assertions)]
        let budget_us = 2_000.0_f64;

        eprintln!(
        "[T-010 latency] 150-point scribble (20-stroke scene) median={median_us:.2} us, mean={mean_us:.2} us (budget < {budget_us:.0} us)"
    );
        assert!(
            median_us < budget_us,
            "ScribbleDetector median latency {median_us:.2} us exceeded budget {budget_us:.0} us"
        );
    }

    fn arb_coord() -> impl Strategy<Value = f32> {
        prop_oneof![
            8 => -500.0_f32..500.0_f32,
            1 => prop_oneof![Just(f32::NAN), Just(f32::INFINITY), Just(f32::NEG_INFINITY)],
            1 => prop_oneof![Just(0.0_f32), Just(1.0e-6_f32), Just(1.0e6_f32)],
        ]
    }

    fn arb_stroke_point() -> impl Strategy<Value = StrokePoint> {
        (
        arb_coord(),
        arb_coord(),
        prop_oneof![
            4 => 0.1_f32..30.0_f32,
            1 => prop_oneof![Just(0.0_f32), Just(-3.0_f32), Just(f32::NAN), Just(f32::INFINITY)],
        ],
        0.0_f32..1.0_f32,
        prop_oneof![
            6 => 0_u32..50_000_u32,
            1 => prop_oneof![Just(0_u32), Just(u32::MAX)],
        ],
    )
        .prop_map(|(x, y, width, force, dt_micros)| StrokePoint {
            x,
            y,
            width,
            force,
            tilt_packed: 0,
            dt_micros,
        })
    }

    fn arb_cfg_f64() -> impl Strategy<Value = f64> {
        prop_oneof![
            6 => -10.0_f64..300.0_f64,
            1 => prop_oneof![Just(f64::NAN), Just(f64::INFINITY), Just(f64::NEG_INFINITY)],
        ]
    }

    fn arb_config() -> impl Strategy<Value = ScribbleConfig> {
        (
            0_u32..20_u32,
            arb_cfg_f64(),
            arb_cfg_f64(),
            arb_cfg_f64(),
            arb_cfg_f64(),
            arb_cfg_f64(),
            arb_cfg_f64(),
        )
            .prop_map(
                |(
                    min_turns,
                    min_turn_reach_pt,
                    min_ink_pass_ratio,
                    min_reversal_angle_deg,
                    max_progression_ratio,
                    max_stroke_duration_s,
                    min_bbox_overlap_ratio,
                )| ScribbleConfig {
                    min_turns,
                    min_turn_reach_pt,
                    min_ink_pass_ratio,
                    min_reversal_angle_deg,
                    max_progression_ratio,
                    max_stroke_duration_s,
                    min_bbox_overlap_ratio,
                },
            )
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 128,
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        #[test]
        fn proptest_random_strokes_never_panic_or_emit_nan(
            candidate in prop::collection::vec(arb_stroke_point(), 0..160),
            scene_stroke in prop::collection::vec(arb_stroke_point(), 0..48),
            brush_is_eligible in any::<bool>(),
            cfg in arb_config(),
        ) {
            let mut scene = PolylineInkScene::new();
            scene.add_stroke(1, true, &scene_stroke);
            scene.add_stroke(2, false, &scene_stroke);

            let decision = evaluate_scribble(&candidate, brush_is_eligible, &scene, cfg);
            let m = &decision.metrics;

            prop_assert!(m.ink_hit_ratio.is_finite());
            prop_assert!(m.along_one_line_ratio.is_finite());
            prop_assert!(m.progression_ratio.is_finite());
            prop_assert!(m.bounding_envelope_overlap_ratio.is_finite());
            prop_assert!((0.0..=1.0).contains(&m.ink_hit_ratio));
            prop_assert!((0.0..=1.0).contains(&m.along_one_line_ratio));
            prop_assert!((0.0..=1.0).contains(&m.progression_ratio));
            prop_assert!((0.0..=1.0).contains(&m.bounding_envelope_overlap_ratio));
            prop_assert!(m.passes_hitting_ink <= m.total_passes);
            prop_assert_eq!(decision.is_scribble, !decision.target_stroke_ids.is_empty());

            if !brush_is_eligible {
                prop_assert!(!decision.is_scribble);
                prop_assert!(decision.target_stroke_ids.is_empty());
            }

            // Protected stroke ID 2 must never be returned as an erasable target.
            prop_assert!(!decision.target_stroke_ids.contains(&2));
            for pair in decision.target_stroke_ids.windows(2) {
                prop_assert!(pair[0] < pair[1]);
            }
        }
    }
}
