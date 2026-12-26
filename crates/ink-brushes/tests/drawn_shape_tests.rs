//! Comprehensive integration, contract, property, and latency tests for `T-009`
//! Pure Geometric Automatic Shape Recognition (`DrawnShape` — 0 ML weights).
//!
//! Verifies every acceptance criterion in `docs/specs/02_brushes_geometry_and_sandbox.md`
//! (`T-009`, lines 430–571) and `.agents/rules/architecture.md` (`< 0.5 ms` release latency,
//! zero panics, zero `NaN` emissions, Undo-ready `ReplaceStrokeWithShape` payload).

use core::f64::consts::{PI, TAU};
use core::hint::black_box;
use std::time::Instant;

use ink_brushes::{
    rebuild_shape_from_anchor, recognize_shape, shape_from_drag, AnchorKind, HoldDetectorConfig,
    HoldStillDetector, RecognizedShape, ReplaceStrokeWithShape, ShapeKind, ShapeRecognizerOptions,
};
use ink_contracts::StrokePoint;
use proptest::prelude::*;

/// Constructs a synthetic [`StrokePoint`] with deterministic timing and default pressure.
fn make_pt(x: f64, y: f64, width: f32) -> StrokePoint {
    StrokePoint {
        x: x as f32,
        y: y as f32,
        width,
        force: 0.55,
        tilt_packed: 0,
        dt_micros: 4_167,
    }
}

/// Deterministic `±1.0` hand-tremor waveform (seeded LCG + smooth harmonic blend) for
/// reproducible `±3%` noisy stroke generation without external RNG dependencies.
fn hand_jitter(seed: u64, idx: usize, amp: f64) -> (f64, f64) {
    let state_x = seed
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add((idx as u64).wrapping_mul(1_442_695_040_888_963_407))
        .wrapping_add(1);
    let state_y = state_x
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    let ux = ((state_x >> 33) as f64 / f64::from(u32::MAX)) * 2.0 - 1.0;
    let uy = ((state_y >> 33) as f64 / f64::from(u32::MAX)) * 2.0 - 1.0;
    let phase = idx as f64 * 0.43;
    let dx = (0.65 * ux + 0.35 * phase.sin()) * amp;
    let dy = (0.65 * uy + 0.35 * (phase * 1.37).cos()) * amp;
    (dx, dy)
}

/// Resamples a polyline with `samples_per_seg` points per edge and deterministic hand jitter.
fn sample_noisy_polyline(
    verts: &[(f64, f64)],
    samples_per_seg: usize,
    jitter_amp: f64,
    width: f32,
    seed: u64,
) -> Vec<StrokePoint> {
    let mut out = Vec::new();
    let mut counter = 0usize;
    for pair in verts.windows(2) {
        let (x0, y0) = pair[0];
        let (x1, y1) = pair[1];
        for step in 0..samples_per_seg {
            let frac = step as f64 / samples_per_seg as f64;
            let (jx, jy) = hand_jitter(seed, counter, jitter_amp);
            out.push(make_pt(
                x0 + (x1 - x0) * frac + jx,
                y0 + (y1 - y0) * frac + jy,
                width,
            ));
            counter += 1;
        }
    }
    if let Some(&(lx, ly)) = verts.last() {
        let (jx, jy) = hand_jitter(seed, counter, jitter_amp * 0.5);
        out.push(make_pt(lx + jx, ly + jy, width));
    }
    out
}

/// Verifies common geometric validity invariants on any [`RecognizedShape`].
fn assert_valid_shape(shape: &RecognizedShape, expected_kind: ShapeKind, expected_closed: bool) {
    assert_eq!(
        shape.kind, expected_kind,
        "expected {expected_kind:?}, got {:?} (confidence={})",
        shape.kind, shape.confidence
    );
    assert_eq!(
        shape.is_closed, expected_closed,
        "is_closed mismatch for {expected_kind:?}"
    );
    assert!(
        shape.confidence.is_finite() && (0.72..=1.0).contains(&shape.confidence),
        "confidence out of [0.72, 1.0] for {expected_kind:?}: {}",
        shape.confidence
    );
    assert!(
        shape.snapped_points.len() >= 2,
        "snapped_points too short for {expected_kind:?}"
    );
    assert!(
        !shape.anchors.is_empty(),
        "anchors must be populated for {expected_kind:?}"
    );
    for (idx, pt) in shape.snapped_points.iter().enumerate() {
        assert!(
            pt.x.is_finite() && pt.y.is_finite() && pt.width.is_finite() && pt.width > 0.0,
            "non-finite or non-positive snapped_point[{idx}] for {expected_kind:?}: {pt:?}"
        );
    }
    for anchor in &shape.anchors {
        assert!(
            anchor.pos[0].is_finite() && anchor.pos[1].is_finite(),
            "non-finite anchor for {expected_kind:?}: {anchor:?}"
        );
    }
    if expected_closed {
        let fill = shape
            .fill_polygon
            .as_ref()
            .expect("closed shape must provide fill_polygon");
        assert!(
            fill.len() >= 3,
            "fill_polygon must have >= 3 vertices for {expected_kind:?}"
        );
        for v in fill {
            assert!(
                v[0].is_finite() && v[1].is_finite(),
                "non-finite fill_polygon vertex for {expected_kind:?}: {v:?}"
            );
        }
    } else {
        assert!(
            shape.fill_polygon.is_none(),
            "open shape {expected_kind:?} must not emit fill_polygon"
        );
    }
}

fn build_noisy_line(angle_deg: f64, len: f64, jitter_amp: f64, seed: u64) -> Vec<StrokePoint> {
    let rad = angle_deg.to_radians();
    sample_noisy_polyline(
        &[
            (40.0, 50.0),
            (40.0 + len * rad.cos(), 50.0 + len * rad.sin()),
        ],
        48,
        jitter_amp,
        3.25,
        seed,
    )
}

fn build_noisy_arrow(jitter_amp: f64, seed: u64) -> Vec<StrokePoint> {
    let tail = (20.0, 120.0);
    let tip = (220.0, 120.0);
    let head_len = 40.0;
    let wing_up = (180.0 - 30.0_f64).to_radians();
    let wing_dn = (180.0 + 30.0_f64).to_radians();
    let w1 = (
        tip.0 + head_len * wing_up.cos(),
        tip.1 + head_len * wing_up.sin(),
    );
    let w2 = (
        tip.0 + head_len * wing_dn.cos(),
        tip.1 + head_len * wing_dn.sin(),
    );
    sample_noisy_polyline(&[tail, tip, w1, tip, w2], 14, jitter_amp, 3.0, seed)
}

fn build_noisy_arc(radius: f64, sweep_deg: f64, jitter_amp: f64, seed: u64) -> Vec<StrokePoint> {
    let steps = 56usize;
    (0..=steps)
        .map(|i| {
            let theta = (i as f64 / steps as f64) * sweep_deg.to_radians();
            let (jx, jy) = hand_jitter(seed, i, jitter_amp);
            make_pt(
                150.0 + radius * theta.cos() + jx,
                150.0 + radius * theta.sin() + jy,
                2.75,
            )
        })
        .collect()
}

fn build_noisy_circle(radius: f64, samples: usize, jitter_amp: f64, seed: u64) -> Vec<StrokePoint> {
    (0..=samples)
        .map(|i| {
            let theta = TAU * (i as f64 / samples as f64);
            let (jx, jy) = hand_jitter(seed, i, jitter_amp);
            make_pt(
                180.0 + radius * theta.cos() + jx,
                180.0 + radius * theta.sin() + jy,
                3.5,
            )
        })
        .collect()
}

fn build_noisy_ellipse(
    rx: f64,
    ry: f64,
    rot_deg: f64,
    jitter_amp: f64,
    seed: u64,
) -> Vec<StrokePoint> {
    let rot = rot_deg.to_radians();
    let steps = 72usize;
    (0..=steps)
        .map(|i| {
            let theta = TAU * (i as f64 / steps as f64);
            let lx = rx * theta.cos();
            let ly = ry * theta.sin();
            let (jx, jy) = hand_jitter(seed, i, jitter_amp);
            make_pt(
                200.0 + lx * rot.cos() - ly * rot.sin() + jx,
                160.0 + lx * rot.sin() + ly * rot.cos() + jy,
                3.0,
            )
        })
        .collect()
}

fn build_noisy_regular_polygon(
    sides: usize,
    radius: f64,
    jitter_amp: f64,
    seed: u64,
) -> Vec<StrokePoint> {
    let mut verts = Vec::with_capacity(sides + 1);
    for idx in 0..=sides {
        let theta = -PI * 0.5 + TAU * (idx as f64 / sides as f64);
        verts.push((160.0 + radius * theta.cos(), 160.0 + radius * theta.sin()));
    }
    sample_noisy_polyline(&verts, 14, jitter_amp, 2.8, seed)
}

fn build_noisy_star_outline(outer_r: f64, jitter_amp: f64, seed: u64) -> Vec<StrokePoint> {
    let inner_r = outer_r * 0.42;
    let mut verts = Vec::with_capacity(11);
    for idx in 0_u32..=10 {
        let theta = -PI * 0.5 + TAU * (f64::from(idx) / 10.0);
        let rad = if idx % 2 == 0 { outer_r } else { inner_r };
        verts.push((200.0 + rad * theta.cos(), 200.0 + rad * theta.sin()));
    }
    sample_noisy_polyline(&verts, 10, jitter_amp, 3.0, seed)
}

fn build_noisy_pentagram(radius: f64, jitter_amp: f64, seed: u64) -> Vec<StrokePoint> {
    let mut verts = Vec::with_capacity(6);
    for step in 0_u32..=5 {
        let idx = (step * 2) % 5;
        let theta = -PI * 0.5 + TAU * (f64::from(idx) / 5.0);
        verts.push((200.0 + radius * theta.cos(), 200.0 + radius * theta.sin()));
    }
    sample_noisy_polyline(&verts, 14, jitter_amp, 3.0, seed)
}

fn build_noisy_heart(samples: usize, scale: f64, jitter_amp: f64, seed: u64) -> Vec<StrokePoint> {
    (0..=samples)
        .map(|i| {
            let t = TAU * (i as f64 / samples as f64);
            let x = scale * (16.0 * t.sin().powi(3));
            let y = scale
                * (13.0 * t.cos()
                    - 5.0 * (2.0 * t).cos()
                    - 2.0 * (3.0 * t).cos()
                    - (4.0 * t).cos());
            let (jx, jy) = hand_jitter(seed, i, jitter_amp);
            make_pt(240.0 + x + jx, 220.0 + y + jy, 3.2)
        })
        .collect()
}

fn angle_deg_between(p0: StrokePoint, p1: StrokePoint) -> f64 {
    f64::from(p1.y - p0.y)
        .atan2(f64::from(p1.x - p0.x))
        .to_degrees()
}

fn dist_f32(a: [f32; 2], b: [f32; 2]) -> f64 {
    let dx = f64::from(a[0]) - f64::from(b[0]);
    let dy = f64::from(a[1]) - f64::from(b[1]);
    dx.hypot(dy)
}

fn dist_point_to_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f64 {
    let abx = f64::from(b[0]) - f64::from(a[0]);
    let aby = f64::from(b[1]) - f64::from(a[1]);
    let len_sq = abx * abx + aby * aby;
    if len_sq <= 1e-12 {
        return dist_f32(p, a);
    }
    let apx = f64::from(p[0]) - f64::from(a[0]);
    let apy = f64::from(p[1]) - f64::from(a[1]);
    let t = ((apx * abx + apy * aby) / len_sq).clamp(0.0, 1.0);
    let cx = f64::from(a[0]) + t * abx;
    let cy = f64::from(a[1]) + t * aby;
    (f64::from(p[0]) - cx).hypot(f64::from(p[1]) - cy)
}

fn assert_recognized_case(
    points: &[StrokePoint],
    opts: ShapeRecognizerOptions,
    expected_kind: ShapeKind,
    expected_closed: bool,
) {
    let rec = recognize_shape(points, opts)
        .unwrap_or_else(|| panic!("expected noisy {expected_kind:?} to be recognized"));
    assert_valid_shape(&rec, expected_kind, expected_closed);
}

fn build_noisy_quad_and_triangle_cases() -> [(ShapeKind, Vec<StrokePoint>); 4] {
    let triangle = sample_noisy_polyline(
        &[(20.0, 20.0), (180.0, 20.0), (100.0, 158.0), (20.0, 20.0)],
        16,
        3.5,
        3.0,
        106,
    );
    let square = sample_noisy_polyline(
        &[
            (30.0, 30.0),
            (170.0, 30.0),
            (170.0, 170.0),
            (30.0, 170.0),
            (30.0, 30.0),
        ],
        16,
        3.5,
        3.0,
        107,
    );
    let rectangle = sample_noisy_polyline(
        &[
            (20.0, 40.0),
            (220.0, 40.0),
            (220.0, 130.0),
            (20.0, 130.0),
            (20.0, 40.0),
        ],
        16,
        3.0,
        3.0,
        108,
    );
    let quadrilateral = sample_noisy_polyline(
        &[
            (20.0, 20.0),
            (210.0, 20.0),
            (165.0, 135.0),
            (55.0, 135.0),
            (20.0, 20.0),
        ],
        16,
        3.0,
        3.0,
        109,
    );
    [
        (ShapeKind::Triangle, triangle),
        (ShapeKind::Square, square),
        (ShapeKind::Rectangle, rectangle),
        (ShapeKind::Quadrilateral, quadrilateral),
    ]
}

fn verify_rect_and_circle_anchor_drags(opts: ShapeRecognizerOptions) {
    // 1. Rectangle vertex drag (anchor 1) keeps opposite vertex anchored and updates geometry.
    let rect_raw = sample_noisy_polyline(
        &[
            (20.0, 20.0),
            (180.0, 20.0),
            (180.0, 100.0),
            (20.0, 100.0),
            (20.0, 20.0),
        ],
        14,
        0.8,
        3.0,
        401,
    );
    let rect = recognize_shape(&rect_raw, opts).expect("rectangle recognized");
    assert_eq!(rect.kind, ShapeKind::Rectangle);
    assert_eq!(rect.anchors.len(), 4);
    assert_eq!(rect.anchors[1].kind, AnchorKind::Vertex);
    let opp_before = rect.anchors[3].pos;
    let dragged_rect = rebuild_shape_from_anchor(&rect, 1, [240.0, -10.0]);
    assert_eq!(dragged_rect.kind, ShapeKind::Rectangle);
    assert!(dist_f32(dragged_rect.anchors[1].pos, [240.0, -10.0]) < 1e-2);
    assert!(
        dist_f32(dragged_rect.anchors[3].pos, opp_before) < 1e-2,
        "opposite corner of rectangle must stay fixed during vertex drag"
    );
    let v0 = dragged_rect.anchors[0].pos;
    let v1 = dragged_rect.anchors[1].pos;
    let v2 = dragged_rect.anchors[2].pos;
    let dot = (f64::from(v0[0]) - f64::from(v1[0])) * (f64::from(v2[0]) - f64::from(v1[0]))
        + (f64::from(v0[1]) - f64::from(v1[1])) * (f64::from(v2[1]) - f64::from(v1[1]));
    assert!(
        dot.abs() < 1e-1,
        "dragged rectangle must remain right-angled (dot={dot})"
    );

    // 2. Circle radius handle drag (anchor 1) and center drag (anchor 0).
    let circle_raw = build_noisy_circle(70.0, 64, 1.0, 402);
    let circle = recognize_shape(&circle_raw, opts).expect("circle recognized");
    assert_eq!(circle.kind, ShapeKind::Circle);
    assert_eq!(circle.anchors[0].kind, AnchorKind::Center);
    assert_eq!(circle.anchors[1].kind, AnchorKind::RadiusHandle);
    let center = circle.anchors[0].pos;
    let new_handle = [center[0] + 120.0, center[1]];
    let resized_circle = rebuild_shape_from_anchor(&circle, 1, new_handle);
    assert_eq!(resized_circle.kind, ShapeKind::Circle);
    assert!(dist_f32(resized_circle.anchors[0].pos, center) < 1e-2);
    assert!(dist_f32(resized_circle.anchors[1].pos, new_handle) < 1e-2);
    for pt in &resized_circle.snapped_points {
        let r = dist_f32([pt.x, pt.y], center);
        assert!(
            (r - 120.0).abs() < 0.5,
            "resized circle contour point radius expected 120.0, got {r}"
        );
    }

    // Unknown anchor ID and non-finite drag target safely return unchanged clone.
    assert_eq!(rebuild_shape_from_anchor(&rect, 99, [0.0, 0.0]), rect);
    assert_eq!(rebuild_shape_from_anchor(&rect, 1, [f32::NAN, 10.0]), rect);
    assert_eq!(
        rebuild_shape_from_anchor(&circle, 1, [f32::INFINITY, 0.0]),
        circle
    );
}

fn verify_open_shape_anchor_drags(opts: ShapeRecognizerOptions) {
    // 3. Line endpoint drag (anchor 1).
    let line_raw = build_noisy_line(0.0, 160.0, 0.6, 403);
    let line = recognize_shape(&line_raw, opts).expect("line recognized");
    assert_eq!(line.kind, ShapeKind::Line);
    let dragged_line = rebuild_shape_from_anchor(&line, 1, [310.0, 145.0]);
    assert_eq!(dragged_line.kind, ShapeKind::Line);
    assert!(dist_f32(dragged_line.anchors[1].pos, [310.0, 145.0]) < 1e-2);
    let last_pt = *dragged_line.snapped_points.last().expect("line last");
    assert!(dist_f32([last_pt.x, last_pt.y], [310.0, 145.0]) < 1e-2);

    // 4. Arrow tip drag (anchor 1) moves tip and updates arrowhead geometry.
    let arrow_raw = build_noisy_arrow(1.0, 404);
    let arrow = recognize_shape(&arrow_raw, opts).expect("arrow recognized");
    assert_eq!(arrow.kind, ShapeKind::Arrow);
    assert_eq!(arrow.anchors[1].kind, AnchorKind::ArrowTip);
    let dragged_arrow = rebuild_shape_from_anchor(&arrow, 1, [280.0, 210.0]);
    assert_eq!(dragged_arrow.kind, ShapeKind::Arrow);
    assert!(dist_f32(dragged_arrow.anchors[1].pos, [280.0, 210.0]) < 1e-2);
    assert!(dist_f32(dragged_arrow.anchors[0].pos, arrow.anchors[0].pos) < 1e-2);

    // 5. Arc mid-control drag (anchor 1) bends arc through new mid point while keeping endpoints.
    let arc_raw = build_noisy_arc(90.0, 150.0, 1.0, 405);
    let arc = recognize_shape(&arc_raw, opts).expect("arc recognized");
    assert_eq!(arc.kind, ShapeKind::Arc);
    assert_eq!(arc.anchors[1].kind, AnchorKind::ArcControl);
    let start_before = arc.anchors[0].pos;
    let end_before = arc.anchors[2].pos;
    let chord_mid = [
        f32::midpoint(start_before[0], end_before[0]),
        f32::midpoint(start_before[1], end_before[1]),
    ];
    let dir_x = f64::from(arc.anchors[1].pos[0] - chord_mid[0]);
    let dir_y = f64::from(arc.anchors[1].pos[1] - chord_mid[1]);
    let dir_len = dir_x.hypot(dir_y).max(1.0);
    // Drag outward along the chord's perpendicular bisector so `new_mid` is the exact new arc midpoint.
    let new_mid = [
        (f64::from(arc.anchors[1].pos[0]) + 35.0 * (dir_x / dir_len)) as f32,
        (f64::from(arc.anchors[1].pos[1]) + 35.0 * (dir_y / dir_len)) as f32,
    ];
    let bent_arc = rebuild_shape_from_anchor(&arc, 1, new_mid);
    assert_eq!(bent_arc.kind, ShapeKind::Arc);
    assert!(dist_f32(bent_arc.anchors[0].pos, start_before) < 1e-2);
    assert!(dist_f32(bent_arc.anchors[2].pos, end_before) < 1e-2);
    assert!(dist_f32(bent_arc.anchors[1].pos, new_mid) < 1e-1);
    let min_dist_to_new_mid = bent_arc
        .snapped_points
        .windows(2)
        .map(|w| dist_point_to_segment(new_mid, [w[0].x, w[0].y], [w[1].x, w[1].y]))
        .fold(f64::INFINITY, f64::min);
    assert!(
        min_dist_to_new_mid < 0.5,
        "bent arc polyline must pass through dragged mid-control (min_dist={min_dist_to_new_mid})"
    );
}

mod drawn_shape {
    use super::*;

    #[test]
    fn recognize_all_core_shapes_noisy() {
        let opts = ShapeRecognizerOptions::default();

        // Open shapes (±3% jitter relative to characteristic size)
        let open_cases = [
            (ShapeKind::Line, build_noisy_line(22.0, 200.0, 3.0, 101)),
            (ShapeKind::Arrow, build_noisy_arrow(2.5, 102)),
            (ShapeKind::Arc, build_noisy_arc(100.0, 145.0, 3.0, 103)),
        ];
        for (kind, stroke) in &open_cases {
            assert_recognized_case(stroke, opts, *kind, false);
        }

        // Closed curved shapes & polygons (±3% of radius/side)
        let star_outline = build_noisy_star_outline(110.0, 2.2, 112);
        let heart = build_noisy_heart(80, 6.5, 2.8, 114);
        let closed_cases = [
            (ShapeKind::Circle, build_noisy_circle(100.0, 72, 3.0, 104)),
            (
                ShapeKind::Ellipse,
                build_noisy_ellipse(130.0, 58.0, 25.0, 3.0, 105),
            ),
            (
                ShapeKind::Pentagon,
                build_noisy_regular_polygon(5, 100.0, 2.5, 110),
            ),
            (
                ShapeKind::Hexagon,
                build_noisy_regular_polygon(6, 105.0, 2.5, 111),
            ),
            (ShapeKind::Star, star_outline.clone()),
            (ShapeKind::Star, build_noisy_pentagram(110.0, 2.5, 113)),
            (ShapeKind::Heart, heart.clone()),
        ];
        for (kind, stroke) in &closed_cases {
            assert_recognized_case(stroke, opts, *kind, true);
        }
        for (kind, stroke) in &build_noisy_quad_and_triangle_cases() {
            assert_recognized_case(stroke, opts, *kind, true);
        }

        // Respect `allow_heart_and_star = false`
        let no_special = ShapeRecognizerOptions {
            allow_heart_and_star: false,
            ..opts
        };
        assert_ne!(
            recognize_shape(&star_outline, no_special).map(|s| s.kind),
            Some(ShapeKind::Star),
            "Star must not be emitted when allow_heart_and_star is false"
        );
        assert_ne!(
            recognize_shape(&heart, no_special).map(|s| s.kind),
            Some(ShapeKind::Heart),
            "Heart must not be emitted when allow_heart_and_star is false"
        );
    }

    #[test]
    fn angle_snapping_0_15_45_90_and_grid() {
        let opts = ShapeRecognizerOptions::default();

        // Lines tilted by +3° and -3° from 0°, 15°, 45°, 90° snap cleanly to exact target angles.
        for (idx, &target_deg) in [0.0_f64, 15.0, 45.0, 90.0].iter().enumerate() {
            for (sign_idx, delta_deg) in [3.0_f64, -3.0].iter().enumerate() {
                let line = build_noisy_line(
                    target_deg + delta_deg,
                    200.0,
                    1.5,
                    200 + (idx * 2 + sign_idx) as u64,
                );
                let rec = recognize_shape(&line, opts).expect("tilted line must snap");
                assert_eq!(rec.kind, ShapeKind::Line);
                let p0 = rec.snapped_points[0];
                let p1 = *rec.snapped_points.last().expect("line endpoint");
                let actual_deg = angle_deg_between(p0, p1);
                assert!(
                    (actual_deg - target_deg).abs() < 0.25,
                    "input {}° expected snap to {target_deg}°, got {actual_deg}°",
                    target_deg + delta_deg
                );
            }
        }

        // Disabling angle snap (`snap_angles_deg = 0.0`) preserves the ~3° tilt.
        let unsnapped_opts = ShapeRecognizerOptions {
            snap_angles_deg: 0.0,
            ..opts
        };
        let tilted = build_noisy_line(3.5, 200.0, 0.5, 250);
        let rec_free = recognize_shape(&tilted, unsnapped_opts).expect("free-angle line");
        let free_deg = angle_deg_between(
            rec_free.snapped_points[0],
            *rec_free.snapped_points.last().expect("free line end"),
        );
        assert!(
            (free_deg - 3.5).abs() < 1.0,
            "free-angle line should preserve ~3.5°, got {free_deg}°"
        );

        // Grid snapping aligns both Line endpoints and Rectangle vertices cleanly to multiples of 20 pt.
        let grid_spacing = 20.0_f64;
        let grid_opts = ShapeRecognizerOptions {
            grid_spacing_pt: Some(grid_spacing),
            ..opts
        };
        let line_for_grid =
            sample_noisy_polyline(&[(23.0, 37.0), (196.0, 41.0)], 32, 0.5, 3.0, 260);
        let grid_line = recognize_shape(&line_for_grid, grid_opts).expect("grid line");
        assert_eq!(grid_line.kind, ShapeKind::Line);
        for anchor in &grid_line.anchors {
            let rx = (f64::from(anchor.pos[0]) / grid_spacing).round() * grid_spacing;
            let ry = (f64::from(anchor.pos[1]) / grid_spacing).round() * grid_spacing;
            assert!(
                (f64::from(anchor.pos[0]) - rx).abs() < 1e-3
                    && (f64::from(anchor.pos[1]) - ry).abs() < 1e-3,
                "line anchor {:?} not snapped to {grid_spacing} pt grid",
                anchor.pos
            );
        }

        let rect_for_grid = sample_noisy_polyline(
            &[
                (23.0, 38.0),
                (184.0, 38.0),
                (184.0, 117.0),
                (23.0, 117.0),
                (23.0, 38.0),
            ],
            14,
            1.0,
            3.0,
            261,
        );
        let grid_rect = recognize_shape(&rect_for_grid, grid_opts).expect("grid rectangle");
        assert_eq!(grid_rect.kind, ShapeKind::Rectangle);
        for anchor in &grid_rect.anchors {
            let rx = (f64::from(anchor.pos[0]) / grid_spacing).round() * grid_spacing;
            let ry = (f64::from(anchor.pos[1]) / grid_spacing).round() * grid_spacing;
            assert!(
                (f64::from(anchor.pos[0]) - rx).abs() < 1e-3
                    && (f64::from(anchor.pos[1]) - ry).abs() < 1e-3,
                "rectangle anchor {:?} not snapped to {grid_spacing} pt grid",
                anchor.pos
            );
        }
    }

    #[test]
    fn hold_still_detector_450ms_and_cancel_on_move() {
        let default_cfg = HoldDetectorConfig::default();
        assert!((default_cfg.hold_duration_s - 0.450).abs() < 1e-9);
        assert!((default_cfg.max_drift_screen_pt - 4.0).abs() < 1e-9);
        assert!((default_cfg.max_speed_screen_pts - 18.0).abs() < 1e-9);
        assert!((default_cfg.min_stroke_length_pt - 16.0).abs() < 1e-9);

        let mut det = HoldStillDetector::new(default_cfg);

        // 1. Default 450 ms hold: 440 ms -> false, 455 ms -> true.
        assert!(!det.update([120.0, 200.0], 3.0, 10.000, 80.0));
        assert!(!det.update([121.5, 201.0], 2.0, 10.440, 80.0));
        assert!(!det.is_triggered());
        assert!(det.update([121.5, 201.0], 1.0, 10.455, 80.0));
        assert!(det.is_triggered());

        // 2. 6 pt move at 300 ms cancels and resets the timer cleanly.
        det.reset();
        assert!(!det.is_triggered());
        assert!(!det.update([120.0, 200.0], 1.5, 20.000, 80.0));
        assert!(!det.update([120.5, 200.5], 1.5, 20.250, 80.0));
        // 6.0 pt drift >= 4.0 pt threshold resets anchor to [126.0, 200.0] at t=20.300.
        assert!(!det.update([126.0, 200.0], 2.0, 20.300, 80.0));
        // 460 ms after original start (only 160 ms after move) must NOT trigger!
        assert!(!det.update([126.2, 200.1], 1.0, 20.460, 80.0));
        // 440 ms after move (20.740) -> still false.
        assert!(!det.update([126.2, 200.1], 1.0, 20.740, 80.0));
        // 455 ms after move (20.755) -> triggers!
        assert!(det.update([126.2, 200.1], 1.0, 20.755, 80.0));

        // 3. Speed spike (>= 18.0 pt/s) resets hold timer even at same coordinates.
        det.reset();
        assert!(!det.update([50.0, 50.0], 2.0, 30.000, 80.0));
        assert!(!det.update([50.0, 50.0], 22.0, 30.350, 80.0));
        assert!(!det.update([50.0, 50.0], 1.0, 30.500, 80.0));
        assert!(det.update([50.0, 50.0], 1.0, 30.960, 80.0));

        // 4. Short dot/comma (L < 16 pt) must NEVER trigger regardless of hold duration.
        det.reset();
        assert!(!det.update([80.0, 80.0], 0.0, 40.000, 6.0));
        assert!(!det.update([80.0, 80.0], 0.0, 42.500, 15.9));
        assert!(!det.is_triggered());

        // 5. Non-finite / NaN / Inf inputs and backward timestamps never panic and return false.
        det.reset();
        assert!(!det.update([f64::NAN, 80.0], 0.0, 50.0, 100.0));
        assert!(!det.update([80.0, f64::INFINITY], 0.0, 51.0, 100.0));
        assert!(!det.update([80.0, 80.0], f64::NAN, 52.0, 100.0));
        assert!(!det.update([80.0, 80.0], 0.0, f64::NEG_INFINITY, 100.0));
        assert!(!det.update([80.0, 80.0], 0.0, 53.0, f64::NAN));
        // Non-monotonic timestamp resets safely.
        assert!(!det.update([80.0, 80.0], 0.0, 60.0, 100.0));
        assert!(!det.update([80.0, 80.0], 0.0, 59.0, 100.0));
        assert!(!det.is_triggered());

        // 6. Configurable hold presets (300 ms and 1000 ms).
        let mut fast = HoldStillDetector::new(HoldDetectorConfig {
            hold_duration_s: 0.300,
            ..default_cfg
        });
        assert!(!fast.update([10.0, 10.0], 0.0, 0.0, 40.0));
        assert!(!fast.update([10.0, 10.0], 0.0, 0.290, 40.0));
        assert!(fast.update([10.0, 10.0], 0.0, 0.305, 40.0));

        let mut slow = HoldStillDetector::new(HoldDetectorConfig {
            hold_duration_s: 1.000,
            ..default_cfg
        });
        assert!(!slow.update([10.0, 10.0], 0.0, 0.0, 40.0));
        assert!(!slow.update([10.0, 10.0], 0.0, 0.990, 40.0));
        assert!(slow.update([10.0, 10.0], 0.0, 1.005, 40.0));
    }

    fn build_cursive_hello() -> Vec<StrokePoint> {
        (0..220)
            .map(|i| {
                let t = f64::from(i) / 219.0;
                let amp = if t < 0.2 || (0.42..0.78).contains(&t) {
                    65.0
                } else {
                    32.0
                };
                let x = 20.0 + t * 280.0 + 16.0 * (t * 10.0 * PI).cos();
                let y = 140.0 - amp * (t * 10.0 * PI).sin();
                make_pt(x, y, 2.2)
            })
            .collect()
    }

    fn build_cursive_arches(count: usize, waves: f64, width: f64) -> Vec<StrokePoint> {
        (0..count)
            .map(|i| {
                let t = i as f64 / (count - 1) as f64;
                let x = 20.0 + t * width;
                let y = 120.0 - 42.0 * (t * waves * PI).sin().abs();
                make_pt(x, y, 2.0)
            })
            .collect()
    }

    #[test]
    fn cursive_word_and_punctuation_never_snap() {
        let opts = ShapeRecognizerOptions::default();

        let cursive_w = sample_noisy_polyline(
            &[
                (20.0, 40.0),
                (45.0, 115.0),
                (70.0, 58.0),
                (95.0, 115.0),
                (120.0, 40.0),
            ],
            14,
            1.2,
            2.0,
            301,
        );
        let cursive_e: Vec<StrokePoint> = (0..72)
            .map(|i| {
                let t = f64::from(i) / 71.0;
                let theta = -0.35 * PI + t * 2.15 * PI;
                let x = 40.0 + 55.0 * t + 26.0 * theta.cos();
                let y = 80.0 - 24.0 * theta.sin();
                make_pt(x, y, 2.0)
            })
            .collect();
        let period = sample_noisy_polyline(
            &[(50.0, 50.0), (52.0, 51.0), (51.0, 53.0)],
            4,
            0.1,
            2.0,
            302,
        );
        let comma = sample_noisy_polyline(
            &[(50.0, 50.0), (54.0, 55.0), (51.0, 61.0)],
            4,
            0.1,
            2.0,
            303,
        );
        let hyphen = sample_noisy_polyline(&[(50.0, 50.0), (62.0, 50.5)], 8, 0.1, 2.0, 304);

        let rejected: [(&str, Vec<StrokePoint>); 8] = [
            ("hello", build_cursive_hello()),
            ("minimum", build_cursive_arches(240, 14.0, 320.0)),
            ("m", build_cursive_arches(108, 3.0, 150.0)),
            ("w", cursive_w),
            ("e", cursive_e),
            ("period '.'", period),
            ("comma ','", comma),
            ("hyphen '-'", hyphen),
        ];

        for (label, stroke) in &rejected {
            assert_eq!(
                recognize_shape(stroke, opts),
                None,
                "{label} must never snap to a geometric shape"
            );
        }
    }

    #[test]
    fn degenerate_and_adversarial_inputs_never_panic() {
        let opts = ShapeRecognizerOptions::default();

        // 0, 1, 2, 3 points
        assert_eq!(recognize_shape(&[], opts), None);
        assert_eq!(recognize_shape(&[make_pt(10.0, 20.0, 2.0)], opts), None);
        assert_eq!(
            recognize_shape(&[make_pt(0.0, 0.0, 2.0), make_pt(100.0, 0.0, 2.0)], opts),
            None
        );
        assert_eq!(
            recognize_shape(
                &[
                    make_pt(0.0, 0.0, 2.0),
                    make_pt(50.0, 0.0, 2.0),
                    make_pt(100.0, 0.0, 2.0),
                ],
                opts
            ),
            None
        );

        // Coincident / zero-length points
        let coincident = vec![make_pt(42.0, 84.0, 3.0); 64];
        assert_eq!(recognize_shape(&coincident, opts), None);

        // NaN and ±Inf coordinates & widths
        let non_finite_cases: [Vec<StrokePoint>; 4] = [
            vec![
                make_pt(0.0, 0.0, 2.0),
                make_pt(f64::NAN, 10.0, 2.0),
                make_pt(60.0, 20.0, 2.0),
                make_pt(120.0, 30.0, 2.0),
            ],
            vec![
                make_pt(0.0, 0.0, 2.0),
                make_pt(40.0, f64::INFINITY, 2.0),
                make_pt(80.0, 0.0, 2.0),
                make_pt(120.0, 0.0, 2.0),
            ],
            vec![
                make_pt(f64::NEG_INFINITY, 0.0, 2.0),
                make_pt(40.0, 0.0, 2.0),
                make_pt(80.0, 0.0, 2.0),
                make_pt(120.0, 0.0, 2.0),
            ],
            vec![
                make_pt(0.0, 0.0, f32::NAN),
                make_pt(40.0, 0.0, f32::INFINITY),
                make_pt(80.0, 0.0, -5.0),
                make_pt(120.0, 0.0, 0.0),
            ],
        ];
        for case in &non_finite_cases {
            if let Some(rec) = recognize_shape(case, opts) {
                assert!(rec.confidence.is_finite());
                assert!(rec.snapped_points.iter().all(|p| p.x.is_finite()
                    && p.y.is_finite()
                    && p.width.is_finite()
                    && p.width > 0.0));
            }
        }

        // Extreme finite coordinates must not panic or produce NaN
        let huge = vec![
            make_pt(0.0, 0.0, 2.0),
            make_pt(1.0e20, 0.0, 2.0),
            make_pt(1.0e20, 1.0e20, 2.0),
            make_pt(0.0, 1.0e20, 2.0),
        ];
        if let Some(rec) = recognize_shape(&huge, opts) {
            assert!(rec
                .snapped_points
                .iter()
                .all(|p| p.x.is_finite() && p.y.is_finite()));
        }
    }

    fn adversarial_f32_strategy() -> impl Strategy<Value = f32> {
        prop_oneof![
            8 => -5_000.0_f32..5_000.0_f32,
            1 => Just(f32::NAN),
            1 => Just(f32::INFINITY),
            1 => Just(f32::NEG_INFINITY),
            1 => Just(0.0_f32),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(96))]

        #[test]
        fn proptest_random_finite_and_nonfinite_streams_never_panic_or_emit_nan(
            raw in prop::collection::vec(
                (adversarial_f32_strategy(), adversarial_f32_strategy(), adversarial_f32_strategy()),
                0..96
            ),
            drag_id in 0_u8..16_u8,
            drag_x in adversarial_f32_strategy(),
            drag_y in adversarial_f32_strategy(),
        ) {
            let points: Vec<StrokePoint> = raw
                .into_iter()
                .map(|(x, y, width)| StrokePoint {
                    x,
                    y,
                    width,
                    force: 0.5,
                    tilt_packed: 0,
                    dt_micros: 4_167,
                })
                .collect();

            let opts = ShapeRecognizerOptions::default();
            if let Some(shape) = recognize_shape(&points, opts) {
                prop_assert!(shape.confidence.is_finite());
                prop_assert!(shape.confidence >= 0.72 && shape.confidence <= 1.0);
                for pt in &shape.snapped_points {
                    prop_assert!(pt.x.is_finite() && pt.y.is_finite());
                    prop_assert!(pt.width.is_finite() && pt.width > 0.0);
                }
                for anchor in &shape.anchors {
                    prop_assert!(anchor.pos[0].is_finite() && anchor.pos[1].is_finite());
                }
                if let Some(fill) = &shape.fill_polygon {
                    for v in fill {
                        prop_assert!(v[0].is_finite() && v[1].is_finite());
                    }
                }

                let rebuilt = rebuild_shape_from_anchor(&shape, drag_id, [drag_x, drag_y]);
                for pt in &rebuilt.snapped_points {
                    prop_assert!(pt.x.is_finite() && pt.y.is_finite());
                    prop_assert!(pt.width.is_finite() && pt.width > 0.0);
                }
                for anchor in &rebuilt.anchors {
                    prop_assert!(anchor.pos[0].is_finite() && anchor.pos[1].is_finite());
                }
            }
        }
    }

    #[test]
    fn anchor_drag_updates_geometry() {
        let opts = ShapeRecognizerOptions::default();
        verify_rect_and_circle_anchor_drags(opts);
        verify_open_shape_anchor_drags(opts);
    }

    #[test]
    fn replace_stroke_with_shape_undo_payload_integrity() {
        let opts = ShapeRecognizerOptions::default();

        // Create a noisy circle with varied stroke widths so median width preservation is verified.
        let mut raw_points = build_noisy_circle(85.0, 64, 1.8, 501);
        for (idx, pt) in raw_points.iter_mut().enumerate() {
            pt.width = match idx % 5 {
                0 => 1.5,
                1 => 3.0,
                2 => 4.25, // median of {1.5, 3.0, 4.25, 5.5, 8.0}
                3 => 5.5,
                _ => 8.0,
            };
        }

        let recognized = recognize_shape(&raw_points, opts).expect("circle recognized for Undo");
        assert_eq!(recognized.kind, ShapeKind::Circle);

        let orig_id = [0x11_u8; 16];
        let repl_id = [0x22_u8; 16];
        let payload =
            ReplaceStrokeWithShape::new(orig_id, repl_id, raw_points.clone(), recognized.clone());

        assert_eq!(payload.original_stroke_id, orig_id);
        assert_eq!(payload.replacement_stroke_id, repl_id);
        assert_eq!(
            payload.original_points, raw_points,
            "original raw StrokePoints must be preserved bit-for-bit for Undo"
        );
        assert_eq!(
            payload.replacement_points(),
            recognized.snapped_points.as_slice()
        );
        assert_ne!(payload.replacement_points(), []);

        // Median width preservation check (expected 4.25 pt).
        for pt in payload.replacement_points() {
            assert!(
                (pt.width - 4.25).abs() < 0.05,
                "replacement snapped_point width must preserve median 4.25, got {}",
                pt.width
            );
        }

        // Dirty bounds must be finite and enclose every original + replacement point ± half-width.
        let bounds = payload
            .dirty_bounds_pt()
            .expect("payload dirty bounds must be Some");
        assert!(bounds.iter().all(|v| v.is_finite()));
        assert!(bounds[0] < bounds[2] && bounds[1] < bounds[3]);

        for pt in payload
            .original_points
            .iter()
            .chain(payload.replacement_points().iter())
        {
            let half_w = 0.5 * pt.width;
            assert!(pt.x - half_w >= bounds[0] - 1e-3);
            assert!(pt.y - half_w >= bounds[1] - 1e-3);
            assert!(pt.x + half_w <= bounds[2] + 1e-3);
            assert!(pt.y + half_w <= bounds[3] + 1e-3);
        }

        // Simulated 1-step atomic Undo/Redo toggle between raw stroke and snapped shape.
        let mut active_id = payload.original_stroke_id;
        let mut active_points = payload.original_points.clone();
        assert_eq!(active_id, orig_id);
        assert_eq!(active_points, raw_points);
        // Apply (Do / Redo)
        active_id = payload.replacement_stroke_id;
        active_points = payload.replacement_points().to_vec();
        assert_eq!(active_id, repl_id);
        assert_eq!(active_points, recognized.snapped_points);
        // Revert (Undo)
        active_id = payload.original_stroke_id;
        active_points = payload.original_points.clone();
        assert_eq!(active_id, orig_id);
        assert_eq!(active_points, raw_points);

        // Degenerate empty payload produces None bounds without panicking.
        let empty_shape = RecognizedShape {
            kind: ShapeKind::Line,
            confidence: 1.0,
            is_closed: false,
            snapped_points: Vec::new(),
            anchors: Vec::new(),
            fill_polygon: None,
        };
        let empty_payload = ReplaceStrokeWithShape::new([0; 16], [1; 16], Vec::new(), empty_shape);
        assert_eq!(empty_payload.dirty_bounds_pt(), None);
    }

    #[test]
    fn latency_under_500us() {
        let opts = ShapeRecognizerOptions::default();
        // 256-point noisy closed complex shape (Heart requires resampling, closure check,
        // circle/ellipse fit, RDP corner/dent clustering, symmetry analysis, and contour synthesis).
        let heart_256 = build_noisy_heart(255, 6.5, 2.4, 601);
        assert_eq!(heart_256.len(), 256);

        // Sanity check before timing.
        let sanity = recognize_shape(&heart_256, opts).expect("256-pt heart must recognize");
        assert_eq!(sanity.kind, ShapeKind::Heart);

        // Warmup iterations.
        for _ in 0..10 {
            let res = recognize_shape(black_box(&heart_256), black_box(opts));
            black_box(res);
        }

        // Measure 51 runs and take the median latency in microseconds.
        let mut samples_us = Vec::with_capacity(51);
        for _ in 0..51 {
            let start = Instant::now();
            let res = recognize_shape(black_box(&heart_256), black_box(opts));
            let elapsed_us = start.elapsed().as_secs_f64() * 1_000_000.0;
            black_box(res);
            samples_us.push(elapsed_us);
        }
        samples_us.sort_by(f64::total_cmp);
        let median_us = samples_us[samples_us.len() / 2];

        #[cfg(not(debug_assertions))]
        let budget_us = 500.0_f64;
        #[cfg(debug_assertions)]
        let budget_us = 5_000.0_f64;

        eprintln!(
        "[T-009 latency] 256-point noisy Heart median={median_us:.2} us (budget < {budget_us:.0} us)"
    );
        assert!(
            median_us < budget_us,
            "recognize_shape median latency {median_us:.2} us exceeded budget {budget_us:.0} us"
        );
    }
}

/// Hand-drawn closed shapes rarely meet exactly: the end stops short, overshoots or crosses.
#[test]
fn open_and_overshooting_seams_still_close() {
    let square = [(0.0, 0.0), (120.0, 0.0), (120.0, 120.0), (0.0, 120.0)];
    let triangle = [(60.0, 0.0), (120.0, 110.0), (0.0, 110.0)];
    let ends = [
        (9.0, 7.0),
        (-9.0, 6.0),
        (8.0, -10.0),
        (-7.0, -9.0),
        (0.0, -14.0),
    ];
    for (verts, expected) in [
        (&square[..], ShapeKind::Square),
        (&triangle[..], ShapeKind::Triangle),
    ] {
        for (seed, (dx, dy)) in ends.into_iter().enumerate() {
            let mut path = verts.to_vec();
            path.push((verts[0].0 + dx, verts[0].1 + dy));
            let points = sample_noisy_polyline(&path, 24, 1.0, 2.5, seed as u64 + 1);
            let shape = recognize_shape(&points, ShapeRecognizerOptions::default());
            assert_eq!(
                shape.map(|s| s.kind),
                Some(expected),
                "end offset ({dx}, {dy})"
            );
        }
    }
}

#[test]
fn drag_builds_each_supported_shape() {
    let drag = |kind, end, constrain| shape_from_drag(kind, [100.0, 100.0], end, 2.0, constrain);
    for (kind, constrained, closed) in [
        (ShapeKind::Line, ShapeKind::Line, false),
        (ShapeKind::Arrow, ShapeKind::Arrow, false),
        (ShapeKind::Rectangle, ShapeKind::Square, true),
        (ShapeKind::Ellipse, ShapeKind::Circle, true),
        (ShapeKind::Triangle, ShapeKind::Triangle, true),
        (ShapeKind::Pentagon, ShapeKind::Pentagon, true),
        (ShapeKind::Hexagon, ShapeKind::Hexagon, true),
        (ShapeKind::Star, ShapeKind::Star, true),
    ] {
        // Drags work in every direction.
        for end in [[180.0, 150.0], [20.0, 150.0], [180.0, 50.0], [20.0, 50.0]] {
            assert_valid_shape(&drag(kind, end, false).unwrap(), kind, closed);
            assert_valid_shape(&drag(kind, end, true).unwrap(), constrained, closed);
        }
        assert!(drag(kind, [101.0, 101.0], false).is_none(), "tap");
        assert!(drag(kind, [f32::NAN, 5.0], false).is_none());
    }
    assert!(drag(ShapeKind::Heart, [180.0, 150.0], false).is_none());

    let flat = drag(ShapeKind::Line, [200.0, 104.0], true).unwrap();
    assert!((flat.snapped_points[1].y - 100.0).abs() < 1e-3);
}

#[test]
fn render_points_keep_vertices_and_guard_corners() {
    let square = shape_from_drag(ShapeKind::Square, [0.0, 0.0], [50.0, 50.0], 2.0, false).unwrap();
    let points = square.render_points();
    assert_eq!(points.len(), 13);
    for corner in &square.snapped_points {
        assert!(points.contains(corner));
    }
    // Every point stays on the ideal outline.
    for p in &points {
        let on_x = p.x.abs() < 1e-4 || (p.x - 50.0).abs() < 1e-4;
        let on_y = p.y.abs() < 1e-4 || (p.y - 50.0).abs() < 1e-4;
        assert!(on_x || on_y);
    }
    let circle = shape_from_drag(ShapeKind::Circle, [0.0, 0.0], [50.0, 50.0], 2.0, false).unwrap();
    assert_eq!(circle.render_points(), circle.snapped_points);
}
