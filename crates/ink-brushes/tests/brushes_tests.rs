//! Comprehensive integration, regression, and property tests for `ink-brushes` (`T-007`).
//!
//! Covers all 8 mandatory specification tests (§5 of `docs/specs/02_brushes_geometry_and_sandbox.md`),
//! cross-brush bit-exact determinism, `proptest` invariants, and Round-2 audit regressions.

use core::f32::consts::{FRAC_PI_2, PI, TAU};

use ink_brushes::descriptor::{resolve_stamp_spacing, MAX_STAMP_SPACING_RATIO};
use ink_brushes::laser::{
    EphemeralLaserState, LASER_MAX_DURATION_MS, LASER_MIN_DURATION_MS, LASER_RING_CAPACITY,
};
use ink_brushes::stamp_brushes::lerp_angle;
use ink_brushes::{
    c_flags, decode_c_flags, deterministic_lcg_scatter, deterministic_lcg_scatter_2d,
    encode_c_flags, map_tip_sharpness, slider_to_width_pt, BrushCapabilities, BrushDescriptor,
    BrushEngine, BrushFeelPreset, BrushKind, BrushRenderError, BrushRenderOutput, DecodedCFlags,
    HighlighterBlendMode, PredictedStrokeContinuation, RandomAnglePool, StampRotationMode,
    UnderlinePattern,
};
use ink_contracts::{
    decode_brush_blob, encode_brush_blob, unpack_premul_rgba8, InkRibbonVertex, RawTouchSample,
    StampInstance, StrokePoint,
};
use ink_math::options::PositionSmoothing;
use ink_math::width::{pack_tilt, NibRule, WidthSource};
use ink_math::{CleanStage, TouchInputKind, TouchPhase};
use proptest::prelude::*;

/// Helper constructing a `StrokePoint` with packed tilt angles.
fn make_point(
    x: f32,
    y: f32,
    width: f32,
    force: f32,
    altitude: f32,
    dt_micros: u32,
) -> StrokePoint {
    StrokePoint {
        x,
        y,
        width,
        force,
        tilt_packed: pack_tilt(altitude, 0.0, 0.0),
        dt_micros,
    }
}

/// Shortest signed angular difference in `[0, PI]`.
fn angular_diff(a: f32, b: f32) -> f32 {
    let mut d = (a - b).rem_euclid(TAU);
    if d > PI {
        d -= TAU;
    }
    d.abs()
}

/// 2D signed parallelogram area (`2 * triangle_area`) in `f64`.
fn tri_cross_f64(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f64 {
    let [ax, ay] = a;
    let [bx, by] = b;
    let [cx, cy] = c;
    (f64::from(bx) - f64::from(ax)) * (f64::from(cy) - f64::from(ay))
        - (f64::from(by) - f64::from(ay)) * (f64::from(cx) - f64::from(ax))
}

/// Asserts that a ribbon vertex/index buffer contains valid, finite geometry.
fn assert_valid_ribbon(vertices: &[InkRibbonVertex], indices: &[u32]) {
    assert!(!vertices.is_empty(), "ribbon vertices must not be empty");
    assert!(!indices.is_empty(), "ribbon indices must not be empty");
    assert_eq!(
        indices.len() % 3,
        0,
        "triangle index count must be a multiple of 3"
    );
    for (idx, v) in vertices.iter().enumerate() {
        assert!(
            v.pos[0].is_finite() && v.pos[1].is_finite(),
            "vertex {idx} has non-finite position: {:?}",
            v.pos
        );
        assert!(
            v.edge_dist.is_finite(),
            "vertex {idx} has non-finite edge_dist"
        );
        assert!(
            v.arc_length.is_finite(),
            "vertex {idx} has non-finite arc_length"
        );
    }
    for &i in indices {
        assert!(
            (i as usize) < vertices.len(),
            "triangle index {i} out of bounds for {} vertices",
            vertices.len()
        );
    }
}

/// Asserts that all emitted stamp instances have finite fields and valid ranges.
fn assert_valid_stamps(instances: &[StampInstance]) {
    assert!(!instances.is_empty(), "stamp instances must not be empty");
    for (idx, s) in instances.iter().enumerate() {
        assert!(
            s.center[0].is_finite() && s.center[1].is_finite(),
            "stamp {idx} has non-finite center: {:?}",
            s.center
        );
        assert!(
            s.size[0].is_finite() && s.size[1].is_finite() && s.size[0] > 0.0 && s.size[1] > 0.0,
            "stamp {idx} has invalid size: {:?}",
            s.size
        );
        assert!(
            s.rotation_rad.is_finite(),
            "stamp {idx} has non-finite rotation_rad"
        );
        assert!(
            s.opacity.is_finite() && (0.0..=1.0).contains(&s.opacity),
            "stamp {idx} has out-of-range opacity: {}",
            s.opacity
        );
    }
}

/// Counts connected vertex components referenced by a triangle index list.
fn count_connected_components(vertex_count: usize, indices: &[u32]) -> Vec<Vec<usize>> {
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); vertex_count];
    let mut used = vec![false; vertex_count];
    let (tris, rem) = indices.as_chunks::<3>();
    assert_eq!(rem, []);
    for tri in tris {
        let a = tri[0] as usize;
        let b = tri[1] as usize;
        let c = tri[2] as usize;
        used[a] = true;
        used[b] = true;
        used[c] = true;
        adj[a].push(b);
        adj[a].push(c);
        adj[b].push(a);
        adj[b].push(c);
        adj[c].push(a);
        adj[c].push(b);
    }

    let mut visited = vec![false; vertex_count];
    let mut components = Vec::new();
    for start in 0..vertex_count {
        if !used[start] || visited[start] {
            continue;
        }
        let mut stack = vec![start];
        let mut comp = Vec::new();
        visited[start] = true;
        while let Some(node) = stack.pop() {
            comp.push(node);
            for &next in &adj[node] {
                if !visited[next] {
                    visited[next] = true;
                    stack.push(next);
                }
            }
        }
        components.push(comp);
    }
    components
}

/// Bit-exact comparison helper for `InkRibbonVertex`.
fn ribbon_vertex_bits(v: &InkRibbonVertex) -> ([u32; 2], u32, u32, u32, u32) {
    (
        [v.pos[0].to_bits(), v.pos[1].to_bits()],
        v.rgba_packed,
        v.edge_dist.to_bits(),
        v.arc_length.to_bits(),
        v.flags,
    )
}

/// Bit-exact comparison helper for `StampInstance`.
fn stamp_bits(s: &StampInstance) -> ([u32; 2], [u32; 2], u32, u32, u32, u32) {
    (
        [s.center[0].to_bits(), s.center[1].to_bits()],
        [s.size[0].to_bits(), s.size[1].to_bits()],
        s.rotation_rad.to_bits(),
        s.opacity.to_bits(),
        s.rgba_packed,
        s.texture_slot_and_seed,
    )
}

// ============================================================================
// Test 1: Deterministic 3-round LCG scatter bounds & repeatability
// ============================================================================

#[test]
fn lcg_scatter_exact_determinism_and_bounds() {
    let mut first_pass = Vec::with_capacity(10_000);
    let mut min_val = f32::INFINITY;
    let mut max_val = f32::NEG_INFINITY;

    for i in 0..10_000_u32 {
        let seed = f64::from(i) * 0.371_9 + 0.01;
        let val = deterministic_lcg_scatter(seed);
        assert!(val.is_finite(), "scatter must be finite for seed {seed}");
        assert!(
            (-1.0..=1.0).contains(&val),
            "scatter {val} outside [-1.0, 1.0] for seed {seed}"
        );
        min_val = min_val.min(val);
        max_val = max_val.max(val);
        first_pass.push(val.to_bits());

        let pair = deterministic_lcg_scatter_2d(seed);
        assert!(pair[0].is_finite() && pair[1].is_finite());
        assert!((-1.0..=1.0).contains(&pair[0]));
        assert!((-1.0..=1.0).contains(&pair[1]));
    }

    assert!(min_val < -0.9, "min_val {min_val} should approach -1.0");
    assert!(max_val > 0.9, "max_val {max_val} should approach +1.0");

    for (i, &expected_bits) in first_pass.iter().enumerate() {
        let seed = f64::from(i as u32) * 0.371_9 + 0.01;
        let val = deterministic_lcg_scatter(seed);
        assert_eq!(val.to_bits(), expected_bits, "LCG drifted at index {i}");
    }

    let expected_clamped = deterministic_lcg_scatter(0.1).to_bits();
    for bad_seed in [
        -1e-6_f64,
        -1.0,
        -42.5,
        -100_000.0,
        f64::NAN,
        f64::NEG_INFINITY,
        f64::INFINITY,
    ] {
        assert_eq!(
            deterministic_lcg_scatter(bad_seed).to_bits(),
            expected_clamped,
            "seed {bad_seed} should clamp to 0.1"
        );
    }

    let pool_a = RandomAnglePool::new();
    let pool_b = RandomAnglePool::new();
    for idx in 0..256 {
        let a = pool_a.get(0x1234, idx);
        let b = pool_b.get(0x1234, idx);
        assert_eq!(a.to_bits(), b.to_bits());
        assert!(a.is_finite() && (0.0..TAU).contains(&a));
    }
}

// ============================================================================
// Test 2: GraphitePencil tilt shading widens stamps & softens opacity
// ============================================================================

#[test]
fn graphite_tilt_increases_width_and_softens_opacity() {
    let mut desc = BrushDescriptor::preset(BrushKind::GraphitePencil);
    desc.base_width_pt = 4.0;
    desc.altitude_sensitivity = 0.85;
    desc.cell_opacity = 0.45;
    desc.opacity = 1.0;
    desc.stamp_spacing_ratio = 0.25;
    desc.texture_atlas_id = 7;

    let build_stroke = |altitude: f32| -> Vec<StrokePoint> {
        (0..25)
            .map(|i| make_point(i as f32 * 4.0, 50.0, 4.0, 0.65, altitude, 4_166))
            .collect()
    };

    let upright_pts = build_stroke(1.50);
    let tilted_pts = build_stroke(0.25);

    let mut engine_upright = BrushEngine::new();
    let mut engine_tilted = BrushEngine::new();

    let upright_stamps: Vec<StampInstance> = match engine_upright
        .render_stroke(&desc, &upright_pts, 42)
        .expect("upright graphite stroke should render")
    {
        BrushRenderOutput::Stamps {
            instances,
            no_buildup,
            atlas_id,
        } => {
            assert!(!no_buildup, "GraphitePencil does not force NO_BUILDUP");
            assert_eq!(atlas_id, 7);
            assert_valid_stamps(instances);
            instances.to_vec()
        }
        other => panic!("expected Stamps for GraphitePencil, got {other:?}"),
    };

    let tilted_stamps: Vec<StampInstance> = match engine_tilted
        .render_stroke(&desc, &tilted_pts, 42)
        .expect("tilted graphite stroke should render")
    {
        BrushRenderOutput::Stamps {
            instances,
            atlas_id,
            ..
        } => {
            assert_eq!(atlas_id, 7);
            assert_valid_stamps(instances);
            instances.to_vec()
        }
        other => panic!("expected Stamps for GraphitePencil, got {other:?}"),
    };

    let avg_upright_size =
        upright_stamps.iter().map(|s| s.size[0]).sum::<f32>() / upright_stamps.len() as f32;
    let avg_tilted_size =
        tilted_stamps.iter().map(|s| s.size[0]).sum::<f32>() / tilted_stamps.len() as f32;

    let avg_upright_opacity =
        upright_stamps.iter().map(|s| s.opacity).sum::<f32>() / upright_stamps.len() as f32;
    let avg_tilted_opacity =
        tilted_stamps.iter().map(|s| s.opacity).sum::<f32>() / tilted_stamps.len() as f32;

    assert!(
        avg_tilted_size >= 2.0 * avg_upright_size,
        "tilted size ({avg_tilted_size}) must be >= 2.0x upright size ({avg_upright_size})"
    );
    assert!(
        avg_tilted_opacity < avg_upright_opacity,
        "tilted opacity ({avg_tilted_opacity}) must be softer than upright opacity ({avg_upright_opacity})"
    );
    assert!(
        tilted_stamps.len() > upright_stamps.len(),
        "tilted graphite should emit more scattered particles per step"
    );

    for s in &tilted_stamps {
        assert_eq!(s.texture_slot_and_seed & 0xFFFF, 7);
    }
}

// ============================================================================
// Test 3: Highlighter NO_BUILDUP, 4 blend modes & straight_line_snap
// ============================================================================

#[test]
fn highlighter_no_buildup_and_straight_snap() {
    let curved_points: Vec<StrokePoint> = (0..20)
        .map(|i| {
            let t = i as f32 / 19.0;
            let x = t * 190.0;
            let y = 100.0 + 28.0 * (t * PI).sin();
            make_point(x, y, 14.0, 0.5, FRAC_PI_2, 4_166)
        })
        .collect();

    let mut engine = BrushEngine::new();
    let blend_modes = [
        HighlighterBlendMode::Automatic,
        HighlighterBlendMode::Normal,
        HighlighterBlendMode::Multiply,
        HighlighterBlendMode::Screen,
    ];

    for blend in blend_modes {
        let mut desc = BrushDescriptor::preset(BrushKind::Highlighter);
        desc.base_width_pt = 12.0;
        desc.highlighter_blend = blend;
        desc.straight_line_snap = false;

        let freehand_max_dev = match engine
            .render_stroke(&desc, &curved_points, 7)
            .expect("freehand highlighter should render")
        {
            BrushRenderOutput::Ribbon {
                vertices,
                indices,
                no_buildup,
                blend: out_blend,
                ..
            } => {
                assert!(no_buildup, "Highlighter must always set no_buildup = true");
                assert_eq!(out_blend, blend);
                assert_valid_ribbon(vertices, indices);
                vertices
                    .iter()
                    .map(|v| (v.pos[1] - 100.0).abs())
                    .fold(0.0_f32, f32::max)
            }
            other => panic!("expected Ribbon for Highlighter, got {other:?}"),
        };
        assert!(freehand_max_dev > 20.0);

        desc.straight_line_snap = true;
        let snapped_max_dev = match engine
            .render_stroke(&desc, &curved_points, 7)
            .expect("snapped highlighter should render")
        {
            BrushRenderOutput::Ribbon {
                vertices,
                indices,
                no_buildup,
                blend: out_blend,
                ..
            } => {
                assert!(
                    no_buildup,
                    "snapped Highlighter must keep no_buildup = true"
                );
                assert_eq!(out_blend, blend);
                assert_valid_ribbon(vertices, indices);
                vertices
                    .iter()
                    .map(|v| (v.pos[1] - 100.0).abs())
                    .fold(0.0_f32, f32::max)
            }
            other => panic!("expected Ribbon for snapped Highlighter, got {other:?}"),
        };

        let half_w_bound = 0.5 * desc.base_width_pt + 0.75;
        assert!(
            snapped_max_dev <= half_w_bound,
            "straight_line_snap max dev ({snapped_max_dev}) exceeded bound ({half_w_bound})"
        );
    }
}

// ============================================================================
// Test 4: TechnicalUnderline all 5 patterns (Single/Dashed/Wave/ZigZag/Double)
// ============================================================================

#[test]
fn underline_all_5_patterns() {
    let line_points: Vec<StrokePoint> = (0..32)
        .map(|i| make_point(i as f32 * 6.0, 80.0, 3.0, 0.5, FRAC_PI_2, 4_166))
        .collect();

    let patterns = [
        UnderlinePattern::Single,
        UnderlinePattern::Dashed,
        UnderlinePattern::Wave,
        UnderlinePattern::ZigZag,
        UnderlinePattern::Double,
    ];

    let mut engine = BrushEngine::new();
    for pattern in patterns {
        let mut desc = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
        desc.base_width_pt = 3.0;
        desc.underline_pattern = pattern;
        desc.pattern_amplitude = 0.5;
        desc.pattern_spacing = 0.4;
        desc.horizontal_lock = false;

        match engine
            .render_stroke(&desc, &line_points, 99)
            .expect("underline pattern should render")
        {
            BrushRenderOutput::Ribbon {
                vertices, indices, ..
            } => {
                assert_valid_ribbon(vertices, indices);

                if matches!(pattern, UnderlinePattern::Wave | UnderlinePattern::ZigZag) {
                    let max_y_dev = vertices
                        .iter()
                        .map(|v| (v.pos[1] - 80.0).abs())
                        .fold(0.0_f32, f32::max);
                    assert!(
                        max_y_dev > desc.base_width_pt,
                        "{pattern:?} must oscillate visibly around baseline (max_y_dev = {max_y_dev})"
                    );
                }

                if pattern == UnderlinePattern::Double {
                    let components = count_connected_components(vertices.len(), indices);
                    assert_eq!(components.len(), 2);
                    let mean_y_0 = components[0]
                        .iter()
                        .map(|&idx| vertices[idx].pos[1])
                        .sum::<f32>()
                        / components[0].len() as f32;
                    let mean_y_1 = components[1]
                        .iter()
                        .map(|&idx| vertices[idx].pos[1])
                        .sum::<f32>()
                        / components[1].len() as f32;
                    assert!((mean_y_0 - 80.0) * (mean_y_1 - 80.0) < 0.0);
                }
            }
            other => panic!("expected Ribbon for TechnicalUnderline {pattern:?}, got {other:?}"),
        }
    }
}

// ============================================================================
// Test 5: Watercolor 5 rotation modes + NO_BUILDUP + opacity_from_force
// ============================================================================

fn assert_watercolor_random_and_period(engine: &mut BrushEngine, diag_points: &[StrokePoint]) {
    let mut desc = BrushDescriptor::preset(BrushKind::Watercolor);
    desc.base_width_pt = 10.0;
    desc.stamp_spacing_ratio = 0.25;
    desc.rotation_mode = StampRotationMode::Random;

    let pool = RandomAnglePool::new();
    let seed = 777_u64;
    let first_rots: Vec<u32> = match engine
        .render_stroke(&desc, diag_points, seed)
        .expect("watercolor random should render")
    {
        BrushRenderOutput::Stamps {
            instances,
            no_buildup,
            ..
        } => {
            assert!(no_buildup);
            assert_valid_stamps(instances);
            assert!(instances.len() >= 10);
            // Verify Spec §4.C exact indexing: angle_pool[(stroke_seed + k) & 255].
            for (k, s) in instances.iter().enumerate() {
                let expected = pool.get_wrapping_add(seed, k);
                assert_eq!(
                    s.rotation_rad.to_bits(),
                    expected.to_bits(),
                    "Watercolor Random step {k} must use (stroke_seed + k) & 255"
                );
            }
            instances.iter().map(|s| s.rotation_rad.to_bits()).collect()
        }
        other => panic!("expected Stamps for Watercolor Random, got {other:?}"),
    };

    if let BrushRenderOutput::Stamps { instances, .. } = engine
        .render_stroke(&desc, diag_points, seed)
        .expect("watercolor repeat should render")
    {
        let second_rots: Vec<u32> = instances.iter().map(|s| s.rotation_rad.to_bits()).collect();
        assert_eq!(first_rots, second_rots);
    }

    desc.rotation_mode = StampRotationMode::Period {
        period_steps: 4,
        step_rad: 0.4,
    };
    match engine
        .render_stroke(&desc, diag_points, 9)
        .expect("watercolor period should render")
    {
        BrushRenderOutput::Stamps {
            instances,
            no_buildup,
            ..
        } => {
            assert!(no_buildup);
            assert_valid_stamps(instances);
            assert!(instances.len() >= 8);
            for (k, s) in instances.iter().enumerate() {
                let expected = ((k % 4) as f32) * 0.4;
                assert!((s.rotation_rad - expected).abs() < 1e-5);
            }
        }
        other => panic!("expected Stamps for Watercolor Period, got {other:?}"),
    }
}

fn assert_watercolor_fluid_and_soft_force(engine: &mut BrushEngine) {
    let mut l_points = Vec::new();
    for i in 0..10 {
        l_points.push(make_point(i as f32 * 5.0, 0.0, 10.0, 0.6, FRAC_PI_2, 4_166));
    }
    for i in 1..=20 {
        l_points.push(make_point(
            45.0,
            i as f32 * 5.0,
            10.0,
            0.6,
            FRAC_PI_2,
            4_166,
        ));
    }

    let mut desc = BrushDescriptor::preset(BrushKind::Watercolor);
    desc.base_width_pt = 10.0;
    desc.stamp_spacing_ratio = 0.25;
    desc.rotation_mode = StampRotationMode::Fluid {
        angular_damping: 0.75,
    };

    match engine
        .render_stroke(&desc, &l_points, 11)
        .expect("watercolor fluid should render")
    {
        BrushRenderOutput::Stamps {
            instances,
            no_buildup,
            ..
        } => {
            assert!(no_buildup);
            assert_valid_stamps(instances);
            let first_angle = instances[0].rotation_rad;
            let last_angle = instances[instances.len() - 1].rotation_rad;
            assert!(angular_diff(first_angle, 0.0) < 1e-4);
            assert!(angular_diff(last_angle, FRAC_PI_2) < 0.05);
            let has_intermediate = instances
                .iter()
                .any(|s| s.rotation_rad > 0.15 && s.rotation_rad < FRAC_PI_2 - 0.15);
            assert!(has_intermediate);
        }
        other => panic!("expected Stamps for Watercolor Fluid, got {other:?}"),
    }

    let mut soft = BrushDescriptor::preset(BrushKind::SoftBrush);
    soft.base_width_pt = 8.0;
    soft.cell_opacity = 0.6;
    soft.opacity = 1.0;
    soft.opacity_from_force = true;

    let low_force = vec![
        make_point(0.0, 0.0, 8.0, 0.1, FRAC_PI_2, 4_166),
        make_point(20.0, 0.0, 8.0, 0.1, FRAC_PI_2, 4_166),
    ];
    let high_force = vec![
        make_point(0.0, 0.0, 8.0, 0.95, FRAC_PI_2, 4_166),
        make_point(20.0, 0.0, 8.0, 0.95, FRAC_PI_2, 4_166),
    ];

    let low_op = match engine
        .render_stroke(&soft, &low_force, 1)
        .expect("soft low force should render")
    {
        BrushRenderOutput::Stamps { instances, .. } => instances[0].opacity,
        other => panic!("expected Stamps, got {other:?}"),
    };
    let high_op = match engine
        .render_stroke(&soft, &high_force, 1)
        .expect("soft high force should render")
    {
        BrushRenderOutput::Stamps { instances, .. } => instances[0].opacity,
        other => panic!("expected Stamps, got {other:?}"),
    };
    assert!(high_op > low_op);
}

#[test]
fn watercolor_5_rotation_modes() {
    let mut engine = BrushEngine::new();
    let diag_angle = 3.0_f32.atan2(4.0);
    let diag_points: Vec<StrokePoint> = (0..25)
        .map(|i| {
            let s = i as f32 * 5.0;
            make_point(s * 0.8, s * 0.6, 12.0, 0.7, FRAC_PI_2, 4_166)
        })
        .collect();

    let mut desc = BrushDescriptor::preset(BrushKind::Watercolor);
    desc.base_width_pt = 10.0;
    desc.stamp_spacing_ratio = 0.25;
    desc.rotation_mode = StampRotationMode::Fixed { angle_rad: 1.15 };
    desc.capabilities.remove(BrushCapabilities::NO_BUILDUP);

    match engine
        .render_stroke(&desc, &diag_points, 123)
        .expect("watercolor fixed should render")
    {
        BrushRenderOutput::Stamps {
            instances,
            no_buildup,
            ..
        } => {
            assert!(no_buildup, "Watercolor must always force no_buildup = true");
            assert_valid_stamps(instances);
            for s in instances {
                assert!((s.rotation_rad - 1.15).abs() < 1e-6);
            }
        }
        other => panic!("expected Stamps for Watercolor Fixed, got {other:?}"),
    }

    assert_watercolor_random_and_period(&mut engine, &diag_points);

    desc.rotation_mode = StampRotationMode::Ahead;
    match engine
        .render_stroke(&desc, &diag_points, 5)
        .expect("watercolor ahead should render")
    {
        BrushRenderOutput::Stamps {
            instances,
            no_buildup,
            ..
        } => {
            assert!(no_buildup);
            assert_valid_stamps(instances);
            for s in instances {
                assert!(angular_diff(s.rotation_rad, diag_angle) < 1e-4);
            }
        }
        other => panic!("expected Stamps for Watercolor Ahead, got {other:?}"),
    }

    assert_watercolor_fluid_and_soft_force(&mut engine);
}

// ============================================================================
// Test 6: LaserPointer TTL decay (500..5000 ms), Tail/NoTail & non-persistent
// ============================================================================

fn assert_laser_duration_cycle(
    desc: &mut BrushDescriptor,
    requested_ms: u32,
    expected_effective_ms: u32,
) {
    desc.laser_duration_ms = requested_ms;
    desc.laser_has_tail = true;

    let mut engine = BrushEngine::new();
    let t0 = 100.0_f64;
    for i in 0..10 {
        let t = t0 + f64::from(i) * 0.02;
        engine.push_laser_sample(i as f32 * 10.0, 20.0 + i as f32 * 2.0, t);
    }
    engine.push_laser_sample(f32::NAN, 0.0, t0 + 0.19);
    engine.push_laser_sample(0.0, f32::INFINITY, t0 + 0.19);
    engine.push_laser_sample(5.0, 5.0, f64::NAN);
    assert_eq!(engine.laser_state().len(), 10);

    let t_last = t0 + 9.0 * 0.02;
    let t_active = t_last + 0.05;
    match engine.tick_and_render_laser(desc, t_active) {
        BrushRenderOutput::EphemeralLaser {
            trail_vertices,
            trail_indices,
            head_center,
            core_radius_pt,
            halo_radius_pt,
        } => {
            assert_valid_ribbon(trail_vertices, trail_indices);
            assert!((head_center[0] - 90.0).abs() < 1e-5);
            assert!((head_center[1] - 38.0).abs() < 1e-5);
            assert!((core_radius_pt - 0.45 * desc.base_width_pt).abs() < 1e-5);
            assert!((halo_radius_pt - 1.6 * desc.base_width_pt).abs() < 1e-5);
        }
        other => panic!("expected EphemeralLaser, got {other:?}"),
    }

    desc.laser_has_tail = false;
    match engine.tick_and_render_laser(desc, t_active) {
        BrushRenderOutput::EphemeralLaser {
            trail_vertices,
            trail_indices,
            head_center,
            core_radius_pt,
            halo_radius_pt,
        } => {
            assert_eq!(trail_vertices, []);
            assert_eq!(trail_indices, []);
            assert!((head_center[0] - 90.0).abs() < 1e-5);
            assert!((core_radius_pt - 0.45 * desc.base_width_pt).abs() < 1e-5);
            assert!((halo_radius_pt - 1.6 * desc.base_width_pt).abs() < 1e-5);
        }
        other => panic!("expected EphemeralLaser in NoTail mode, got {other:?}"),
    }

    desc.laser_has_tail = true;
    let t_expired = t_last + (f64::from(expected_effective_ms) + 100.0) * 1e-3;
    match engine.tick_and_render_laser(desc, t_expired) {
        BrushRenderOutput::EphemeralLaser {
            trail_vertices,
            trail_indices,
            core_radius_pt,
            halo_radius_pt,
            ..
        } => {
            assert_eq!(trail_vertices, []);
            assert_eq!(trail_indices, []);
            assert!(core_radius_pt.abs() < 1e-6);
            assert!(halo_radius_pt.abs() < 1e-6);
        }
        other => panic!("expected EphemeralLaser after expiry, got {other:?}"),
    }
    assert_eq!(engine.laser_state().len(), 0);
    assert!(engine.laser_state().is_empty());
}

#[test]
fn laser_ttl_decay_and_non_persistent() {
    let mut desc = BrushDescriptor::preset(BrushKind::LaserPointer);
    assert!(!BrushKind::LaserPointer.is_persistent());
    assert!(!desc.is_persistent());
    assert!(desc.capabilities.contains(BrushCapabilities::EPHEMERAL_TTL));

    desc.base_width_pt = 6.0;

    for &(requested_ms, expected_effective_ms) in &[
        (100_u32, LASER_MIN_DURATION_MS),
        (500, 500),
        (850, 850),
        (2_500, 2_500),
        (5_000, 5_000),
        (9_000, LASER_MAX_DURATION_MS),
    ] {
        assert_laser_duration_cycle(&mut desc, requested_ms, expected_effective_ms);
    }

    let mut ring_state = EphemeralLaserState::new();
    for i in 0..LASER_RING_CAPACITY {
        ring_state.push(i as f32, 0.0, 1.0 + i as f64 * 0.001);
    }
    assert_eq!(ring_state.len(), LASER_RING_CAPACITY);
    for i in LASER_RING_CAPACITY..(LASER_RING_CAPACITY + 100) {
        ring_state.push(i as f32, 0.0, 1.0 + i as f64 * 0.001);
    }
    assert!(ring_state.len() <= LASER_RING_CAPACITY);
    assert!(ring_state.len() > LASER_RING_CAPACITY / 2);
}

// ============================================================================
// Test 7: Bipolar tip_sharpness, c_flags bits 3..12 roundtrip, presets & preview
// ============================================================================

fn assert_feel_presets_and_slider() {
    let expected_table = [
        (BrushFeelPreset::CalligraphyClassic, 35_i8, 0.25_f32),
        (BrushFeelPreset::CalligraphyExpressive, 70_i8, 0.15_f32),
        (BrushFeelPreset::SoftRounded, -40_i8, 0.35_f32),
        (BrushFeelPreset::CreamyFlow, 0_i8, 0.50_f32),
        (BrushFeelPreset::FineNib, 55_i8, 0.20_f32),
    ];
    let mut engine = BrushEngine::new();
    for (preset, expected_sharpness, expected_streamline) in expected_table {
        let mut fountain = BrushDescriptor::preset(BrushKind::Fountain);
        fountain.apply_feel_preset(preset);
        assert_eq!(fountain.tip_sharpness, expected_sharpness);
        assert!((fountain.streamline - expected_streamline).abs() < 1e-6);
        let _clean = fountain.to_clean_options();
        let _width = fountain.to_width_options();
        match engine
            .render_preview_stroke(&fountain, 250.0, 66.0)
            .expect("preview stroke should render")
        {
            BrushRenderOutput::Ribbon {
                vertices, indices, ..
            } => assert_valid_ribbon(vertices, indices),
            other => panic!("expected Ribbon preview for {preset:?}, got {other:?}"),
        }
    }

    let width_low = slider_to_width_pt(10, 10, 3000);
    let width_center = slider_to_width_pt(500, 10, 3000);
    let width_high = slider_to_width_pt(3000, 10, 3000);
    assert!((width_low - 0.2).abs() < 1e-3);
    assert!((width_high - 60.0).abs() < 1e-2);
    assert!(width_low < width_center && width_center < width_high);
}

#[test]
fn bipolar_tip_sharpness_and_c_flags_roundtrip() {
    let neg = map_tip_sharpness(-100);
    let mid = map_tip_sharpness(0);
    let pos = map_tip_sharpness(100);

    assert!((neg.nib_thin_ratio - 0.95).abs() < 1e-5);
    assert!((neg.min_width_mul - 0.60).abs() < 1e-5);
    assert!((neg.max_width_mul - 1.64).abs() < 1e-5);

    assert!((mid.nib_thin_ratio - 0.60).abs() < 1e-5);
    assert!((mid.min_width_mul - 0.40).abs() < 1e-5);
    assert!((mid.max_width_mul - 2.02).abs() < 1e-5);

    assert!((pos.nib_thin_ratio - 0.25).abs() < 1e-5);
    assert!((pos.min_width_mul - 0.20).abs() < 1e-5);
    assert!((pos.max_width_mul - 2.40).abs() < 1e-5);

    let mut prev = map_tip_sharpness(-100);
    for s in -99_i8..=100_i8 {
        let cur = map_tip_sharpness(s);
        assert!((0.25..=0.95).contains(&cur.nib_thin_ratio));
        assert!((0.20..=0.60).contains(&cur.min_width_mul));
        assert!((1.64..=2.40).contains(&cur.max_width_mul));
        assert!(cur.nib_thin_ratio <= prev.nib_thin_ratio + 1e-6);
        assert!(cur.min_width_mul <= prev.min_width_mul + 1e-6);
        assert!(cur.max_width_mul >= prev.max_width_mul - 1e-6);
        prev = cur;
    }

    let blends = [
        HighlighterBlendMode::Automatic,
        HighlighterBlendMode::Normal,
        HighlighterBlendMode::Multiply,
        HighlighterBlendMode::Screen,
    ];
    let patterns = [
        UnderlinePattern::Single,
        UnderlinePattern::Dotted,
        UnderlinePattern::Dashed,
        UnderlinePattern::Wave,
        UnderlinePattern::ZigZag,
        UnderlinePattern::Double,
    ];

    for &blend in &blends {
        for &pattern in &patterns {
            for tape_mode in 0_u8..=2_u8 {
                for bits in 0_u8..64_u8 {
                    let original = DecodedCFlags {
                        straight_snap: (bits & 1) != 0,
                        non_buildup: (bits & 2) != 0,
                        pressure_cone_85_75: (bits & 4) != 0,
                        highlighter_blend: blend,
                        line_pattern: pattern,
                        tape_mode,
                        laser_tail: (bits & 8) != 0,
                        horizontal_lock: (bits & 16) != 0,
                        auto_deselect_hint: (bits & 32) != 0,
                    };
                    let encoded = encode_c_flags(original);
                    assert_eq!(encoded & !0x1FFF, 0);
                    assert_eq!(decode_c_flags(encoded), original);
                }
            }
        }
    }

    assert_eq!(c_flags::STRAIGHT_SNAP, 1 << 0);
    assert_eq!(c_flags::NON_BUILDUP, 1 << 1);
    assert_eq!(c_flags::PRESSURE_CONE_85_75, 1 << 2);
    assert_eq!(c_flags::HIGHLIGHTER_BLEND_MASK, 0b11 << 3);
    assert_eq!(c_flags::LINE_PATTERN_MASK, 0b111 << 5);
    assert_eq!(c_flags::TAPE_MODE_MASK, 0b11 << 8);
    assert_eq!(c_flags::LASER_TAIL, 1 << 10);
    assert_eq!(c_flags::HORIZONTAL_LOCK, 1 << 11);
    assert_eq!(c_flags::AUTO_DESELECT_HINT, 1 << 12);

    let mut tech = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
    tech.horizontal_lock = true;
    tech.underline_pattern = UnderlinePattern::ZigZag;
    tech.auto_deselect_hint = true;
    let cfg = tech.to_brush_config_c();
    assert_eq!(cfg.reserved, 0);
    let roundtripped = BrushDescriptor::from_brush_config_c(&cfg);
    assert!(roundtripped.horizontal_lock);
    assert_eq!(roundtripped.underline_pattern, UnderlinePattern::ZigZag);
    assert!(roundtripped.auto_deselect_hint);

    assert_feel_presets_and_slider();
}

// ============================================================================
// Test 8: Ballpoint Solid/Dotted/Dashed & TechnicalUnderline horizontal_lock
// ============================================================================

#[test]
fn ballpoint_patterns_and_horizontal_lock() {
    let mut engine = BrushEngine::new();

    let stroke_low_force: Vec<StrokePoint> = (0..24)
        .map(|i| make_point(i as f32 * 6.0, 30.0, 2.5, 0.1, FRAC_PI_2, 4_166))
        .collect();
    let stroke_high_force: Vec<StrokePoint> = (0..24)
        .map(|i| make_point(i as f32 * 6.0, 30.0, 8.0, 1.0, FRAC_PI_2, 4_166))
        .collect();

    for pattern in [
        UnderlinePattern::Single,
        UnderlinePattern::Dotted,
        UnderlinePattern::Dashed,
    ] {
        let mut desc = BrushDescriptor::preset(BrushKind::Ballpoint);
        desc.base_width_pt = 2.5;
        desc.underline_pattern = pattern;
        desc.pattern_spacing = 0.4;
        desc.pattern_amplitude = 0.4;

        let (low_extent, low_comps) = match engine
            .render_stroke(&desc, &stroke_low_force, 1)
            .expect("ballpoint low force should render")
        {
            BrushRenderOutput::Ribbon {
                vertices, indices, ..
            } => {
                assert_valid_ribbon(vertices, indices);
                let comps = count_connected_components(vertices.len(), indices).len();
                let ext = vertices
                    .iter()
                    .map(|v| (v.pos[1] - 30.0).abs())
                    .fold(0.0_f32, f32::max);
                (ext, comps)
            }
            other => panic!("expected Ribbon for Ballpoint {pattern:?}, got {other:?}"),
        };

        if matches!(pattern, UnderlinePattern::Dotted | UnderlinePattern::Dashed) {
            assert!(
                low_comps >= 3,
                "Ballpoint {pattern:?} must emit multiple disconnected components, got {low_comps}"
            );
        }

        let high_extent = match engine
            .render_stroke(&desc, &stroke_high_force, 1)
            .expect("ballpoint high force should render")
        {
            BrushRenderOutput::Ribbon {
                vertices, indices, ..
            } => {
                assert_valid_ribbon(vertices, indices);
                vertices
                    .iter()
                    .map(|v| (v.pos[1] - 30.0).abs())
                    .fold(0.0_f32, f32::max)
            }
            other => panic!("expected Ribbon for Ballpoint {pattern:?}, got {other:?}"),
        };

        assert!((low_extent - high_extent).abs() < 1e-3);
    }

    let y0 = 42.0_f32;
    let wavy_points: Vec<StrokePoint> = (0..25)
        .map(|i| {
            let x = i as f32 * 7.0;
            let y = if i == 0 {
                y0
            } else {
                y0 + 35.0 * (i as f32 * 0.4).sin() + i as f32 * 1.5
            };
            make_point(x, y, 3.0, 0.5, FRAC_PI_2, 4_166)
        })
        .collect();

    let mut tech = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
    tech.base_width_pt = 3.0;
    tech.underline_pattern = UnderlinePattern::Single;
    tech.horizontal_lock = true;

    match engine
        .render_stroke(&tech, &wavy_points, 55)
        .expect("horizontal lock should render")
    {
        BrushRenderOutput::Ribbon {
            vertices, indices, ..
        } => {
            assert_valid_ribbon(vertices, indices);
            let max_dev = vertices
                .iter()
                .map(|v| (v.pos[1] - y0).abs())
                .fold(0.0_f32, f32::max);
            assert!(max_dev <= 0.5 * tech.base_width_pt + 0.5);
        }
        other => panic!("expected Ribbon for TechnicalUnderline horizontal_lock, got {other:?}"),
    }
}

// ============================================================================
// Test 9: Same-seed bit-exact determinism across ALL 8+ brushes
// ============================================================================

fn assert_laser_bit_exact_determinism(points: &[StrokePoint]) {
    let laser_desc = BrushDescriptor::preset(BrushKind::LaserPointer);
    let mut laser_a = BrushEngine::new();
    let mut laser_b = BrushEngine::new();
    for (idx, pt) in points.iter().enumerate() {
        let t = 50.0 + idx as f64 * 0.01;
        laser_a.push_laser_sample(pt.x, pt.y, t);
        laser_b.push_laser_sample(pt.x, pt.y, t);
    }
    let out_a = laser_a.tick_and_render_laser(&laser_desc, 50.35);
    let out_b = laser_b.tick_and_render_laser(&laser_desc, 50.35);
    match (out_a, out_b) {
        (
            BrushRenderOutput::EphemeralLaser {
                trail_vertices: va,
                trail_indices: ia,
                head_center: ha,
                core_radius_pt: ca,
                halo_radius_pt: hla,
            },
            BrushRenderOutput::EphemeralLaser {
                trail_vertices: vb,
                trail_indices: ib,
                head_center: hb,
                core_radius_pt: cb,
                halo_radius_pt: hlb,
            },
        ) => {
            assert_eq!(ia, ib);
            assert_eq!(ha[0].to_bits(), hb[0].to_bits());
            assert_eq!(ha[1].to_bits(), hb[1].to_bits());
            assert_eq!(ca.to_bits(), cb.to_bits());
            assert_eq!(hla.to_bits(), hlb.to_bits());
            assert_eq!(va.len(), vb.len());
            for (a, b) in va.iter().zip(vb.iter()) {
                assert_eq!(ribbon_vertex_bits(a), ribbon_vertex_bits(b));
            }
        }
        other => panic!("expected EphemeralLaser pair, got {other:?}"),
    }
}

#[test]
fn same_seed_bit_exact_determinism_across_all_brushes() {
    let points: Vec<StrokePoint> = (0..28)
        .map(|i| {
            let t = i as f32 / 27.0;
            let x = 10.0 + t * 180.0;
            let y = 50.0 + 18.0 * (t * TAU).sin();
            let width = 3.5 + 1.5 * (t * PI).sin();
            let force = 0.25 + 0.7 * t;
            let alt = 0.35 + 1.1 * t;
            make_point(x, y, width, force, alt, 4_166)
        })
        .collect();

    let stroke_brushes = [
        BrushKind::Fountain,
        BrushKind::Flow,
        BrushKind::Ballpoint,
        BrushKind::TechnicalUnderline,
        BrushKind::ItalicCalligraphy,
        BrushKind::GraphitePencil,
        BrushKind::Highlighter,
        BrushKind::Watercolor,
        BrushKind::SoftBrush,
        BrushKind::DashedPen,
        BrushKind::DottedPen,
    ];

    let seed = 0x5EED_CAFE_1234_5678_u64;

    for kind in stroke_brushes {
        let desc = BrushDescriptor::preset(kind);
        let mut eng_a = BrushEngine::new();
        let mut eng_b = BrushEngine::new();

        match (
            eng_a
                .render_stroke(&desc, &points, seed)
                .expect("engine A render should succeed"),
            eng_b
                .render_stroke(&desc, &points, seed)
                .expect("engine B render should succeed"),
        ) {
            (
                BrushRenderOutput::Ribbon {
                    vertices: va,
                    indices: ia,
                    no_buildup: na,
                    blend: ba,
                    ..
                },
                BrushRenderOutput::Ribbon {
                    vertices: vb,
                    indices: ib,
                    no_buildup: nb,
                    blend: bb,
                    ..
                },
            ) => {
                assert_valid_ribbon(va, ia);
                assert_eq!(na, nb);
                assert_eq!(ba, bb);
                assert_eq!(ia, ib);
                assert_eq!(va.len(), vb.len());
                for (a, b) in va.iter().zip(vb.iter()) {
                    assert_eq!(ribbon_vertex_bits(a), ribbon_vertex_bits(b));
                }
            }
            (
                BrushRenderOutput::Stamps {
                    instances: sa,
                    no_buildup: na,
                    atlas_id: aa,
                },
                BrushRenderOutput::Stamps {
                    instances: sb,
                    no_buildup: nb,
                    atlas_id: ab,
                },
            ) => {
                assert_valid_stamps(sa);
                assert_eq!(na, nb);
                assert_eq!(aa, ab);
                assert_eq!(sa.len(), sb.len());
                for (a, b) in sa.iter().zip(sb.iter()) {
                    assert_eq!(stamp_bits(a), stamp_bits(b));
                }
            }
            (a, b) => panic!("{kind:?} returned mismatched variants: {a:?} vs {b:?}"),
        }
    }

    assert_laser_bit_exact_determinism(&points);
}

// ============================================================================
// Round-2 Audit Regressions (BLOCKER 1..5 & MAJOR 6..18)
// ============================================================================

#[test]
fn fixed_capacity_returns_buffer_too_small_across_ribbon_pattern_and_stamps() {
    let pts: Vec<StrokePoint> = (0..40)
        .map(|i| make_point(i as f32 * 5.0, 20.0, 3.0, 0.5, FRAC_PI_2, 4_166))
        .collect();

    // Ribbon overflow
    let mut tiny_ribbon = BrushEngine::with_capacities(16, 16, 16, 16);
    let fountain = BrushDescriptor::preset(BrushKind::Fountain);
    assert_eq!(
        tiny_ribbon.render_stroke(&fountain, &pts, 1).err(),
        Some(BrushRenderError::BufferTooSmall)
    );

    // Pattern overflow
    let mut wave = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
    wave.underline_pattern = UnderlinePattern::Wave;
    assert_eq!(
        tiny_ribbon.render_stroke(&wave, &pts, 1).err(),
        Some(BrushRenderError::BufferTooSmall)
    );

    // Stamp overflow
    let graphite = BrushDescriptor::preset(BrushKind::GraphitePencil);
    assert_eq!(
        tiny_ribbon.render_stroke(&graphite, &pts, 1).err(),
        Some(BrushRenderError::BufferTooSmall)
    );
}

#[test]
fn tiny_and_non_finite_preview_dimensions_never_panic() {
    let mut engine = BrushEngine::new();
    let fountain = BrushDescriptor::preset(BrushKind::Fountain);

    for &(w, h) in &[
        (0.0_f32, 0.0_f32),
        (1.5, 2.0),
        (4.0, 2.0),
        (10.0, 2.0),
        (-5.0, 10.0),
        (f32::NAN, 66.0),
        (250.0, f32::INFINITY),
    ] {
        let out = engine
            .render_preview_stroke(&fountain, w, h)
            .expect("tiny/non-finite preview should not panic or overflow");
        if let BrushRenderOutput::Ribbon {
            vertices, indices, ..
        } = out
        {
            for v in vertices {
                assert!(v.pos[0].is_finite() && v.pos[1].is_finite());
            }
            assert_eq!(indices.len() % 3, 0);
        }
    }
}

#[test]
fn graphite_opacity_overflow_clamp_and_f64_step_boundary() {
    let mut desc = BrushDescriptor::preset(BrushKind::GraphitePencil);
    desc.base_width_pt = 2.0;
    desc.stamp_spacing_ratio = 0.18; // max(0.36, 0.45) = 0.45 pt
    desc.cell_opacity = 0.8;
    desc.altitude_sensitivity = f32::MAX; // clamped to 1.0

    let pts = [
        make_point(0.0, 0.0, 2.0, 0.6, FRAC_PI_2, 0),
        make_point(45.0, 0.0, 2.0, 0.6, FRAC_PI_2, 4_166),
    ];

    let mut engine = BrushEngine::new();

    desc.opacity = 1.0;
    let (count_full, op_full) = match engine
        .render_stroke(&desc, &pts, 11)
        .expect("full opacity graphite should render")
    {
        BrushRenderOutput::Stamps { instances, .. } => {
            assert_valid_stamps(instances);
            (instances.len(), instances[0].opacity)
        }
        other => panic!("expected Stamps, got {other:?}"),
    };
    // Exact 45.0 / 0.45 = 100 intervals -> 101 steps including endpoint x = 45.0.
    assert_eq!(count_full, 101);

    desc.opacity = 0.5;
    let op_half = match engine
        .render_stroke(&desc, &pts, 11)
        .expect("half opacity graphite should render")
    {
        BrushRenderOutput::Stamps { instances, .. } => instances[0].opacity,
        other => panic!("expected Stamps, got {other:?}"),
    };
    assert!((op_half - 0.5 * op_full).abs() < 1e-5);

    desc.opacity = 0.0;
    let op_zero = match engine
        .render_stroke(&desc, &pts, 11)
        .expect("zero opacity graphite should render")
    {
        BrushRenderOutput::Stamps { instances, .. } => instances[0].opacity,
        other => panic!("expected Stamps, got {other:?}"),
    };
    assert!(op_zero.abs() < 1e-6);

    // Extreme base_width_pt = f32::MAX clamps safely to 60.0 without Inf/NaN.
    desc.base_width_pt = f32::MAX;
    desc.opacity = 1.0;
    if let BrushRenderOutput::Stamps { instances, .. } = engine
        .render_stroke(&desc, &pts, 11)
        .expect("clamped width should render")
    {
        assert_valid_stamps(instances);
    } else {
        panic!("expected Stamps");
    }
}

#[test]
fn persisted_baked_stroke_replay_matches_live_without_force_or_tilt() {
    let live_pts: Vec<StrokePoint> = (0..24)
        .map(|i| {
            let t = i as f32 / 23.0;
            let force = 0.2 + 0.8 * (t * PI).sin();
            make_point(
                i as f32 * 6.0,
                40.0 + 12.0 * (t * TAU).sin(),
                0.0,
                force,
                0.8,
                4_166,
            )
        })
        .collect();

    for kind in [
        BrushKind::Fountain,
        BrushKind::Flow,
        BrushKind::ItalicCalligraphy,
    ] {
        let desc = BrushDescriptor::preset(kind);
        let mut engine_live = BrushEngine::new();
        let mut engine_baked = BrushEngine::new();

        let mut baked = vec![StrokePoint::default(); live_pts.len()];
        let written = engine_live
            .bake_ribbon_widths(&desc, &live_pts, &mut baked)
            .expect("bake_ribbon_widths should succeed");
        assert_eq!(written, live_pts.len());

        // Strip force, tilt_packed, and dt_micros as the `.lnote` vector codec does.
        for pt in &mut baked {
            pt.force = 0.0;
            pt.tilt_packed = 0;
            pt.dt_micros = 0;
        }

        let live_out = engine_live
            .render_stroke(&desc, &live_pts, 5)
            .expect("live stroke should render");
        let persisted_out = engine_baked
            .render_persisted_stroke(&desc, &baked, 5)
            .expect("persisted stroke should render");

        match (live_out, persisted_out) {
            (
                BrushRenderOutput::Ribbon {
                    vertices: vl,
                    indices: il,
                    ..
                },
                BrushRenderOutput::Ribbon {
                    vertices: vp,
                    indices: ip,
                    ..
                },
            ) => {
                assert_valid_ribbon(vl, il);
                assert_eq!(il, ip, "{kind:?} baked replay index mismatch");
                assert_eq!(
                    vl.len(),
                    vp.len(),
                    "{kind:?} baked replay vertex len mismatch"
                );
                for (a, b) in vl.iter().zip(vp.iter()) {
                    assert_eq!(ribbon_vertex_bits(a), ribbon_vertex_bits(b));
                }
            }
            other => panic!("expected Ribbon pair for {kind:?}, got {other:?}"),
        }
    }
}

#[test]
fn dashed_exact_phase_boundary_and_small_width_wave_oscillation() {
    let mut engine = BrushEngine::new();

    // BLOCKER 5: W=2.0, amp=0.0 -> L_on=3.0, spacing=0.0 -> L_off=2.0.
    // x = [0, 3, 5, 8]: first dash ends at exact boundary s=3.0, second dash is [5.0, 8.0].
    let mut dashed = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
    dashed.base_width_pt = 2.0;
    dashed.underline_pattern = UnderlinePattern::Dashed;
    dashed.pattern_amplitude = 0.0;
    dashed.pattern_spacing = 0.0;
    let dash_pts = [
        make_point(0.0, 10.0, 2.0, 0.5, FRAC_PI_2, 0),
        make_point(3.0, 10.0, 2.0, 0.5, FRAC_PI_2, 4_166),
        make_point(5.0, 10.0, 2.0, 0.5, FRAC_PI_2, 4_166),
        make_point(8.0, 10.0, 2.0, 0.5, FRAC_PI_2, 4_166),
    ];
    match engine
        .render_stroke(&dashed, &dash_pts, 1)
        .expect("exact-boundary dashed should render")
    {
        BrushRenderOutput::Ribbon {
            vertices, indices, ..
        } => {
            assert_valid_ribbon(vertices, indices);
            let has_first_dash = vertices.iter().any(|v| v.pos[0] >= 0.0 && v.pos[0] <= 3.0);
            let has_second_dash = vertices.iter().any(|v| v.pos[0] >= 5.0 && v.pos[0] <= 8.0);
            let comps = count_connected_components(vertices.len(), indices);
            assert!(
                has_first_dash,
                "first dash [0..3] ending at exact boundary s=3.0 must NOT be dropped"
            );
            assert!(
                has_second_dash,
                "second dash [5..8] must be emitted after off-phase gap"
            );
            assert!(
                comps.len() >= 2,
                "two dashes must be disconnected across the off-phase gap"
            );
        }
        other => panic!("expected Ribbon, got {other:?}"),
    }

    // MAJOR 15: Small-W Wave (W=0.25, spacing=0.0 -> Q=0.25) must still visibly oscillate.
    let mut wave = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
    wave.base_width_pt = 0.25;
    wave.underline_pattern = UnderlinePattern::Wave;
    wave.pattern_amplitude = 1.0;
    wave.pattern_spacing = 0.0;
    let wave_pts = [
        make_point(0.0, 50.0, 0.25, 0.5, FRAC_PI_2, 0),
        make_point(10.0, 50.0, 0.25, 0.5, FRAC_PI_2, 4_166),
    ];
    match engine
        .render_stroke(&wave, &wave_pts, 1)
        .expect("small-W wave should render")
    {
        BrushRenderOutput::Ribbon {
            vertices, indices, ..
        } => {
            assert_valid_ribbon(vertices, indices);
            let max_dev = vertices
                .iter()
                .map(|v| (v.pos[1] - 50.0).abs())
                .fold(0.0_f32, f32::max);
            assert!(
                max_dev > 0.5,
                "small-W Wave must visibly oscillate, got max_dev={max_dev}"
            );
        }
        other => panic!("expected Ribbon, got {other:?}"),
    }
}

#[test]
fn custom_c_abi_width_params_flat_nib_cone_guard_flow_and_streamline() {
    // MAJOR 6: Custom C-ABI min/max/nib_thin survive to_brush_config_c & to_width_options.
    let mut fountain = BrushDescriptor::preset(BrushKind::Fountain);
    fountain.pressure_sensitivity = 0.5;
    let cfg = fountain.to_brush_config_c();
    let canonical = map_tip_sharpness(fountain.tip_sharpness);
    assert!((cfg.min_width_mul - canonical.min_width_mul).abs() < 1e-5);
    assert!((cfg.max_width_mul - canonical.max_width_mul).abs() < 1e-5);
    assert!((cfg.nib_thin - canonical.nib_thin_ratio).abs() < 1e-5);

    // MAJOR 7/8/9: FLAT_NIB=0 disables nib thinning; Flow obeys |dw/ds| <= 0.305 on uneven spacing.
    let mut flow = BrushDescriptor::preset(BrushKind::Flow);
    flow.base_width_pt = 4.0;
    flow.capabilities.remove(BrushCapabilities::FLAT_NIB);
    let uneven_pts = [
        make_point(0.0, 0.0, 0.0, 0.1, FRAC_PI_2, 0),
        make_point(2.0, 0.0, 0.0, 0.9, FRAC_PI_2, 4_166),
        make_point(2.5, 0.0, 0.0, 0.9, FRAC_PI_2, 4_166),
        make_point(40.0, 0.0, 0.0, 0.2, FRAC_PI_2, 4_166),
        make_point(40.5, 0.0, 0.0, 0.95, FRAC_PI_2, 4_166),
        make_point(60.0, 0.0, 0.0, 0.3, FRAC_PI_2, 4_166),
    ];
    let engine = BrushEngine::new();
    let mut baked = vec![StrokePoint::default(); uneven_pts.len()];
    let written = engine
        .bake_ribbon_widths(&flow, &uneven_pts, &mut baked)
        .expect("flow bake should succeed");
    assert_eq!(written, uneven_pts.len());
    for win in baked[..written].windows(2) {
        let ds = (win[1].x - win[0].x).hypot(win[1].y - win[0].y);
        if ds > 1e-3 {
            let rate = (win[1].width - win[0].width).abs() / ds;
            assert!(
                rate <= 0.31,
                "Flow width rate {rate} exceeded |dw/ds| <= 0.30 on uneven spacing (ds={ds})"
            );
        }
    }

    // MAJOR 03 + N02: streamline = 0.0 vs 1.0 produces distinct CleanStage OneEuro output.
    let run_clean = |streamline: f32| -> Vec<[f32; 2]> {
        let mut d = BrushDescriptor::preset(BrushKind::Fountain);
        d.stability_level = 20;
        d.streamline = streamline;
        let mut stage = CleanStage::new(d.to_clean_options());
        let mut out = Vec::new();
        for i in 0..40_u32 {
            let t = f64::from(i) / 240.0;
            let jitter = if i % 2 == 0 { 4.0_f32 } else { -4.0_f32 };
            let raw = RawTouchSample {
                x: i as f32 * 3.0,
                y: 50.0 + jitter,
                force: 0.5,
                altitude: FRAC_PI_2,
                azimuth: 0.0,
                roll_angle: 0.0,
                timestamp_sec: t,
                estimation_update_index: 0,
                phase: if i == 0 {
                    TouchPhase::Began as u8
                } else {
                    TouchPhase::Moved as u8
                },
                input_kind: TouchInputKind::Stylus as u8,
                flags: 0,
                zoom_scale: 1.0,
            };
            let _ = stage.push_raw(raw);
        }
        let slice = stage.finish();
        for s in slice.samples {
            out.push([s.x, s.y]);
        }
        out
    };
    let low_s = run_clean(0.0);
    let high_s = run_clean(1.0);
    let max_diff = low_s
        .iter()
        .zip(high_s.iter())
        .map(|(a, b)| (a[1] - b[1]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_diff > 1e-3,
        "streamline must visibly affect CleanStage OneEuro smoothing (max_diff={max_diff})"
    );
}

#[test]
fn extreme_angles_and_laser_out_of_order_and_u_turn_ccw() {
    // MAJOR 12: lerp_angle(-f32::MAX, f32::MAX, 0.5) & Period extreme step_rad -> 0 NaN/Inf.
    let extreme_lerp = lerp_angle(-f32::MAX, f32::MAX, 0.5);
    assert!(extreme_lerp.is_finite() && (-PI..=PI).contains(&extreme_lerp));

    let mut wc = BrushDescriptor::preset(BrushKind::Watercolor);
    wc.rotation_mode = StampRotationMode::Period {
        period_steps: 5,
        step_rad: f32::MAX,
    };
    let mut engine = BrushEngine::new();
    let pts = [
        make_point(0.0, 0.0, 6.0, 0.5, FRAC_PI_2, 0),
        make_point(20.0, 0.0, 6.0, 0.5, FRAC_PI_2, 4_166),
    ];
    if let BrushRenderOutput::Stamps { instances, .. } = engine
        .render_stroke(&wc, &pts, 3)
        .expect("extreme Period step_rad should render")
    {
        assert_valid_stamps(instances);
    } else {
        panic!("expected Stamps");
    }

    // MAJOR 17 + MAJOR 18: Laser out-of-order rejection & 180-degree U-turn strictly CCW.
    let mut laser_desc = BrushDescriptor::preset(BrushKind::LaserPointer);
    laser_desc.base_width_pt = 6.0;
    laser_desc.laser_has_tail = true;
    laser_desc.laser_duration_ms = 1000;

    let mut laser = EphemeralLaserState::new();
    laser.push(0.0, 0.0, 10.0);
    laser.push(50.0, 50.0, 8.0); // Out-of-order decreasing timestamp rejected
    laser.push(20.0, 0.0, 10.1);
    laser.push(0.0, 0.0, 10.2); // 180-degree hairpin reversal
    assert_eq!(laser.len(), 3);

    match laser.render(&laser_desc, 10.3) {
        BrushRenderOutput::EphemeralLaser {
            trail_vertices,
            trail_indices,
            ..
        } => {
            assert_valid_ribbon(trail_vertices, trail_indices);
            let (tris, rem) = trail_indices.as_chunks::<3>();
            assert_eq!(rem, []);
            for tri in tris {
                let a = trail_vertices[tri[0] as usize].pos;
                let b = trail_vertices[tri[1] as usize].pos;
                let c = trail_vertices[tri[2] as usize].pos;
                assert!(tri_cross_f64(a, b, c) > 0.0, "U-turn triangle must be CCW");
            }
        }
        other => panic!("expected EphemeralLaser, got {other:?}"),
    }

    laser.tick(11.4, 1000);
    assert!(laser.is_empty());
}

// ============================================================================
// Round-3 Audit Regressions (BLOCKER 01..02, MAJOR 03..13, NIT 14..16)
// ============================================================================

/// How far along the stroke the rendered ink reaches.
fn drawn_length(output: Result<BrushRenderOutput<'_>, BrushRenderError>) -> f32 {
    match output {
        Ok(BrushRenderOutput::Ribbon { vertices, .. }) => {
            vertices.iter().map(|v| v.arc_length).fold(0.0, f32::max)
        }
        other => panic!("expected a ribbon, got {other:?}"),
    }
}

#[test]
fn round3_long_strokes_are_complete_and_huge_dashed_segment_overflows() {
    let mut engine = BrushEngine::new();

    // BLOCKER 01: a 2000-point stroke is drawn to its end; beyond the scratch capacity it is
    // refused, never cut off.
    let long_pts: Vec<StrokePoint> = (0..2000)
        .map(|i| make_point(i as f32 * 2.0, 25.0, 3.0, 0.5, FRAC_PI_2, 4_166))
        .collect();
    let fountain = BrushDescriptor::preset(BrushKind::Fountain);
    let reach = drawn_length(engine.render_stroke(&fountain, &long_pts, 1));
    assert!((reach - 3_998.0).abs() < 1.0, "{reach}");
    let endless: Vec<StrokePoint> = (0..20_000)
        .map(|i| make_point(i as f32, 25.0, 3.0, 0.5, FRAC_PI_2, 4_166))
        .collect();
    assert_eq!(
        engine.render_stroke(&fountain, &endless, 1).err(),
        Some(BrushRenderError::BufferTooSmall)
    );

    // BLOCKER 02: Huge dashed segment (2^60, 2^60) -> (2^61, 2^60) returns BufferTooSmall instantly.
    let big = 2.0_f32.powi(60);
    let huge_pts = [
        make_point(big, big, 2.0, 0.5, FRAC_PI_2, 0),
        make_point(big * 2.0, big, 2.0, 0.5, FRAC_PI_2, 4_166),
    ];
    let dashed = BrushDescriptor::preset(BrushKind::DashedPen);
    assert_eq!(
        engine.render_stroke(&dashed, &huge_pts, 1).err(),
        Some(BrushRenderError::BufferTooSmall)
    );
}

#[test]
fn round3_clean_options_bounds_and_c_abi_blob_and_atlas_parity() {
    // MAJOR 03: fit_window_ms strictly in [20, 42] ms independent of streamline; OneEuro active.
    let mut low = BrushDescriptor::preset(BrushKind::Fountain);
    low.stability_level = 0;
    low.streamline = 0.0;
    let opt_low = low.to_clean_options();
    assert_eq!(opt_low.position_mode, PositionSmoothing::OneEuro);
    assert!((opt_low.position_fit_half_window_s - 0.020).abs() < 1e-6);

    let mut high = BrushDescriptor::preset(BrushKind::Fountain);
    high.stability_level = 100;
    high.streamline = 1.0;
    let opt_high = high.to_clean_options();
    assert!((opt_high.position_fit_half_window_s - 0.042).abs() < 1e-6);
    assert!(opt_high.position_one_euro.beta < opt_low.position_one_euro.beta);
    assert!(opt_high.position_one_euro.min_cutoff_hz < opt_low.position_one_euro.min_cutoff_hz);

    // MAJOR 05: stamp_spacing = 3.0 clamps identically across descriptor, C-ABI, and render.
    let mut pencil = BrushDescriptor::preset(BrushKind::GraphitePencil);
    pencil.stamp_spacing_ratio = 3.0;
    assert!(
        (resolve_stamp_spacing(3.0, BrushKind::GraphitePencil) - MAX_STAMP_SPACING_RATIO).abs()
            < 1e-6
    );
    let pencil_cfg = pencil.to_brush_config_c();
    assert!((pencil_cfg.stamp_spacing - MAX_STAMP_SPACING_RATIO).abs() < 1e-6);

    // MAJOR 06: 0.01_f32 nib_angle_rad survives 49 B brush_blob roundtrip with 0 ULP drift.
    let mut raw_cfg = BrushDescriptor::preset(BrushKind::ItalicCalligraphy).to_brush_config_c();
    raw_cfg.nib_angle_rad = 0.01_f32;
    let blob_in = encode_brush_blob(&raw_cfg);
    let decoded_cfg = decode_brush_blob(&blob_in).expect("valid v1 brush_blob");
    let desc_rt = BrushDescriptor::from_brush_config_c(&decoded_cfg);
    let blob_out = encode_brush_blob(&desc_rt.to_brush_config_c());
    assert_eq!(
        decode_brush_blob(&blob_out)
            .expect("roundtripped blob")
            .nib_angle_rad
            .to_bits(),
        0.01_f32.to_bits()
    );

    // MAJOR 07 + Tur-4 MAJOR 06: apply_brush_config_c switches DashedPen <-> DottedPen cleanly
    // while brush_kind=6 preserves existing SoftBrush or decodes to canonical Watercolor.
    let mut dashed = BrushDescriptor::preset(BrushKind::DashedPen);
    let dotted = BrushDescriptor::preset(BrushKind::DottedPen);
    dashed.apply_brush_config_c(&dotted.to_brush_config_c());
    assert_eq!(dashed.kind, BrushKind::DottedPen);
    assert_eq!(dashed.underline_pattern, UnderlinePattern::Dotted);

    let mut soft = BrushDescriptor::preset(BrushKind::SoftBrush);
    let soft_atlas = soft.texture_atlas_id;
    soft.apply_brush_config_c(&BrushDescriptor::preset(BrushKind::SoftBrush).to_brush_config_c());
    assert_eq!(soft.kind, BrushKind::SoftBrush);
    assert_eq!(soft.texture_atlas_id, soft_atlas);

    soft.apply_brush_config_c(&BrushDescriptor::preset(BrushKind::Watercolor).to_brush_config_c());
    assert_eq!(soft.kind, BrushKind::Watercolor);
    assert_eq!(soft.texture_atlas_id, 2);
}

#[test]
fn round3_fixed_width_c_abi_nib_mode_and_nan_bake_parity() {
    let engine = BrushEngine::new();

    // MAJOR 08: WidthSource::Nib + FLAT_NIB with pressure_sensitivity = 0 stays dynamic (4).
    let mut cal = BrushDescriptor::preset(BrushKind::ItalicCalligraphy);
    cal.width_source = WidthSource::Nib;
    cal.pressure_sensitivity = 0.0;
    assert_eq!(cal.to_brush_config_c().width_source, 4);

    // Fixed mode (width_source = 0) produces constant base_width_pt without nib or begin-grow.
    let mut fixed_cfg = BrushDescriptor::preset(BrushKind::Fountain).to_brush_config_c();
    fixed_cfg.width_source = 0;
    fixed_cfg.base_width = 5.0;
    let fixed_desc = BrushDescriptor::from_brush_config_c(&fixed_cfg);
    let pts = [
        make_point(0.0, 0.0, 1.0, 0.1, FRAC_PI_2, 0),
        make_point(10.0, 0.0, 1.0, 0.9, FRAC_PI_2, 4_166),
        make_point(20.0, 10.0, 1.0, 0.5, FRAC_PI_2, 4_166),
    ];
    let mut baked = vec![StrokePoint::default(); pts.len()];
    let written = engine
        .bake_ribbon_widths(&fixed_desc, &pts, &mut baked)
        .expect("fixed bake should succeed");
    assert_eq!(written, pts.len());
    for pt in &baked[..written] {
        assert!((pt.width - 5.0).abs() < 1e-5);
    }

    // MAJOR 10: NaN at start, middle, and end — bake_ribbon_widths matches live render_stroke.
    let nan_pts = [
        make_point(f32::NAN, 0.0, 0.0, 0.5, FRAC_PI_2, 0),
        make_point(0.0, 10.0, 0.0, 0.4, FRAC_PI_2, 4_166),
        make_point(15.0, f32::NAN, 0.0, 0.6, FRAC_PI_2, 4_166),
        make_point(30.0, 15.0, 0.0, 0.8, FRAC_PI_2, 4_166),
        make_point(45.0, 12.0, 0.0, 0.5, FRAC_PI_2, 4_166),
        make_point(f32::INFINITY, 20.0, 0.0, 0.5, FRAC_PI_2, 4_166),
    ];
    let fountain = BrushDescriptor::preset(BrushKind::Fountain);
    let mut nan_baked = vec![StrokePoint::default(); nan_pts.len()];
    let valid_count = engine
        .bake_ribbon_widths(&fountain, &nan_pts, &mut nan_baked)
        .expect("bake with NaN points should succeed");
    assert_eq!(valid_count, 3);
    for pt in &mut nan_baked[..valid_count] {
        pt.force = 0.0;
        pt.tilt_packed = 0;
        pt.dt_micros = 0;
    }

    let mut eng_live = BrushEngine::new();
    let mut eng_persisted = BrushEngine::new();
    match (
        eng_live
            .render_stroke(&fountain, &nan_pts, 1)
            .expect("live NaN render"),
        eng_persisted
            .render_persisted_stroke(&fountain, &nan_baked[..valid_count], 1)
            .expect("persisted NaN render"),
    ) {
        (
            BrushRenderOutput::Ribbon {
                vertices: vl,
                indices: il,
                ..
            },
            BrushRenderOutput::Ribbon {
                vertices: vp,
                indices: ip,
                ..
            },
        ) => {
            assert_eq!(il, ip);
            assert_eq!(vl.len(), vp.len());
            for (a, b) in vl.iter().zip(vp.iter()) {
                assert_eq!(ribbon_vertex_bits(a), ribbon_vertex_bits(b));
            }
        }
        other => panic!("expected Ribbon pair, got {other:?}"),
    }
}

#[test]
fn round3_graphite_seed_parity_wave_corner_period_and_non_persistent_laser() {
    let mut engine = BrushEngine::new();

    // MAJOR 04: Packed seed_u16 in texture_slot_and_seed >> 16 matches CPU LCG displacement.
    let mut pencil = BrushDescriptor::preset(BrushKind::GraphitePencil);
    pencil.base_width_pt = 4.0;
    pencil.altitude_sensitivity = 0.85;
    let single_pt = [make_point(50.0, 60.0, 4.0, 0.5, FRAC_PI_2, 0)];
    if let BrushRenderOutput::Stamps { instances, .. } = engine
        .render_stroke(&pencil, &single_pt, 0x1234_5678)
        .expect("single-point graphite should render")
    {
        assert_eq!(instances.len(), 1);
        let inst = instances[0];
        let seed_u16 = (inst.texture_slot_and_seed >> 16) as u16;
        let [sx, sy] = deterministic_lcg_scatter_2d(f64::from(seed_u16) + 0.137);
        let scatter_r = 0.35 * 4.0 * 0.35; // upright phi = FRAC_PI_2 -> tau_tilt = 0
        assert!((inst.center[0] - (50.0 + sx * scatter_r)).abs() < 1e-4);
        assert!((inst.center[1] - (60.0 + sy * scatter_r)).abs() < 1e-4);
    } else {
        panic!("expected Stamps");
    }

    // MAJOR 09 + MAJOR 15: L-turn (0,0)->(5,0)->(5,5) with horizontal_lock=false preserves BOTH
    // the (5,0) corner and the (5,5) second-leg endpoint.
    let l_corner = [
        make_point(0.0, 0.0, 1.0, 0.5, FRAC_PI_2, 0),
        make_point(5.0, 0.0, 1.0, 0.5, FRAC_PI_2, 4_166),
        make_point(5.0, 5.0, 1.0, 0.5, FRAC_PI_2, 4_166),
    ];
    for pattern in [UnderlinePattern::Wave, UnderlinePattern::ZigZag] {
        let mut tech = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
        tech.base_width_pt = 1.0;
        tech.horizontal_lock = false;
        tech.underline_pattern = pattern;
        tech.pattern_amplitude = 0.0;
        tech.pattern_spacing = 0.5;
        if let BrushRenderOutput::Ribbon {
            vertices, indices, ..
        } = engine
            .render_stroke(&tech, &l_corner, 1)
            .expect("L-turn pattern should render")
        {
            assert_valid_ribbon(vertices, indices);
            let reaches_corner = vertices.iter().any(|v| v.pos[0] >= 4.2 && v.pos[1] <= 1.5);
            let reaches_leg_end = vertices.iter().any(|v| v.pos[0] >= 4.2 && v.pos[1] >= 4.5);
            assert!(reaches_corner, "{pattern:?} must preserve (5,0) corner");
            assert!(
                reaches_leg_end,
                "{pattern:?} must reach (5,5) second-leg endpoint"
            );
        } else {
            panic!("expected Ribbon");
        }
    }

    // NIT 14: Period preserves finite negative and >TAU angles verbatim.
    let mut wc = BrushDescriptor::preset(BrushKind::Watercolor);
    wc.base_width_pt = 10.0;
    wc.stamp_spacing_ratio = 0.25;
    wc.rotation_mode = StampRotationMode::Period {
        period_steps: 4,
        step_rad: -0.5,
    };
    let line = [
        make_point(0.0, 0.0, 10.0, 0.5, FRAC_PI_2, 0),
        make_point(20.0, 0.0, 10.0, 0.5, FRAC_PI_2, 4_166),
    ];
    if let BrushRenderOutput::Stamps { instances, .. } = engine
        .render_stroke(&wc, &line, 1)
        .expect("negative Period should render")
    {
        assert!((instances[1].rotation_rad - (-0.5)).abs() < 1e-6);
        assert!((instances[2].rotation_rad - (-1.0)).abs() < 1e-6);
    }

    wc.rotation_mode = StampRotationMode::Period {
        period_steps: 4,
        step_rad: 4.0,
    };
    if let BrushRenderOutput::Stamps { instances, .. } = engine
        .render_stroke(&wc, &line, 1)
        .expect(">TAU Period should render")
    {
        assert!((instances[2].rotation_rad - 8.0).abs() < 1e-5);
    }

    // MAJOR 13: render_persisted_stroke rejects LaserPointer without mutating live laser_state.
    let laser_desc = BrushDescriptor::preset(BrushKind::LaserPointer);
    engine.push_laser_sample(11.0, 22.0, 100.0);
    assert_eq!(engine.laser_state().len(), 1);
    assert_eq!(
        engine.render_persisted_stroke(&laser_desc, &line, 1).err(),
        Some(BrushRenderError::NonPersistentBrush)
    );
    assert_eq!(
        engine.laser_state().len(),
        1,
        "NonPersistentBrush rejection must not clobber live laser_state"
    );
}

// ============================================================================
// Round-4 Audit Regressions (BLOCKER 1..3, MAJOR 04..15)
// ============================================================================

#[test]
fn round4_long_retracing_stroke_is_complete_and_thin_wave_preview() {
    let mut engine = BrushEngine::new();

    // BLOCKER 2: a self-retracing stroke of 109,500 pt must not be clipped silently.
    let mut retracing = Vec::with_capacity(220);
    for i in 0..220 {
        let x = if i % 2 == 0 { 0.0 } else { 500.0 };
        retracing.push(make_point(x, 20.0, 2.0, 0.5, FRAC_PI_2, 4_166));
    }
    let fountain = BrushDescriptor::preset(BrushKind::Fountain);
    let reach = drawn_length(engine.render_stroke(&fountain, &retracing, 1));
    assert!((reach - 109_500.0).abs() < 50.0, "{reach}");

    // MAJOR 12: Thin Wave (W = 0.2 pt, spacing = 0.4) 250x66 preview renders cleanly without
    // hitting BufferTooSmall.
    let mut thin_wave = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
    thin_wave.base_width_pt = 0.2;
    thin_wave.underline_pattern = UnderlinePattern::Wave;
    thin_wave.pattern_spacing = 0.4;
    thin_wave.pattern_amplitude = 0.5;
    thin_wave.horizontal_lock = false;

    match engine
        .render_preview_stroke(&thin_wave, 250.0, 66.0)
        .expect("thin Wave 250x66 preview must succeed")
    {
        BrushRenderOutput::Ribbon {
            vertices, indices, ..
        } => assert_valid_ribbon(vertices, indices),
        other => panic!("expected Ribbon for thin Wave preview, got {other:?}"),
    }
}

#[test]
fn round4_horizontal_lock_nan_and_slanted_straight_snap_baked_parity() {
    let mut eng_live = BrushEngine::new();
    let mut eng_baked = BrushEngine::new();

    // BLOCKER 3: (0,10), (100,NaN), (10,10) with horizontal_lock=true matches live vs baked.
    let nan_lock_pts = [
        make_point(0.0, 10.0, 2.0, 0.5, FRAC_PI_2, 0),
        make_point(100.0, f32::NAN, 2.0, 0.5, FRAC_PI_2, 4_166),
        make_point(10.0, 10.0, 2.0, 0.5, FRAC_PI_2, 4_166),
    ];
    let mut tech = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
    tech.horizontal_lock = true;
    tech.underline_pattern = UnderlinePattern::Single;

    let mut baked = vec![StrokePoint::default(); nan_lock_pts.len()];
    let written = eng_live
        .bake_ribbon_widths(&tech, &nan_lock_pts, &mut baked)
        .expect("bake horizontal_lock with NaN");
    assert_eq!(written, 2);

    match (
        eng_live
            .render_stroke(&tech, &nan_lock_pts, 1)
            .expect("live horizontal_lock"),
        eng_baked
            .render_persisted_stroke(&tech, &baked[..written], 1)
            .expect("persisted horizontal_lock"),
    ) {
        (
            BrushRenderOutput::Ribbon {
                vertices: vl,
                indices: il,
                ..
            },
            BrushRenderOutput::Ribbon {
                vertices: vp,
                indices: ip,
                ..
            },
        ) => {
            assert_eq!(il, ip);
            assert_eq!(vl.len(), vp.len());
            for (a, b) in vl.iter().zip(vp.iter()) {
                assert_eq!(ribbon_vertex_bits(a), ribbon_vertex_bits(b));
            }
        }
        other => panic!("expected Ribbon pair, got {other:?}"),
    }

    // MAJOR 04: Slanted (0,0),(2,5),(21,10) with straight_line_snap=true matches live vs baked
    // on Highlighter, Ballpoint, and DottedPen without double-snapping.
    let slanted = [
        make_point(0.0, 0.0, 4.0, 0.5, FRAC_PI_2, 0),
        make_point(2.0, 5.0, 4.0, 0.5, FRAC_PI_2, 4_166),
        make_point(21.0, 10.0, 4.0, 0.5, FRAC_PI_2, 4_166),
    ];
    for kind in [
        BrushKind::Highlighter,
        BrushKind::Ballpoint,
        BrushKind::DottedPen,
    ] {
        let mut desc = BrushDescriptor::preset(kind);
        desc.straight_line_snap = true;
        let mut out_baked = vec![StrokePoint::default(); slanted.len()];
        let count = eng_live
            .bake_ribbon_widths(&desc, &slanted, &mut out_baked)
            .expect("bake straight_line_snap");
        match (
            eng_live
                .render_stroke(&desc, &slanted, 1)
                .expect("live straight_snap"),
            eng_baked
                .render_persisted_stroke(&desc, &out_baked[..count], 1)
                .expect("persisted straight_snap"),
        ) {
            (
                BrushRenderOutput::Ribbon {
                    vertices: vl,
                    indices: il,
                    ..
                },
                BrushRenderOutput::Ribbon {
                    vertices: vp,
                    indices: ip,
                    ..
                },
            ) => {
                assert_eq!(il, ip, "{kind:?} slanted straight_snap index drift");
                assert_eq!(vl.len(), vp.len());
                for (a, b) in vl.iter().zip(vp.iter()) {
                    assert_eq!(ribbon_vertex_bits(a), ribbon_vertex_bits(b));
                }
            }
            other => panic!("expected Ribbon pair for {kind:?}, got {other:?}"),
        }
    }
}

#[test]
fn round4_watercolor_canonical_c_abi_tip_sharpness_calligraphy_and_fixed_watercolor() {
    // MAJOR 06: brush_kind = 6, NON_BUILDUP = 0 decodes to canonical Watercolor (atlas 2),
    // while apply_brush_config_c on an existing SoftBrush preserves SoftBrush.
    let mut cfg = BrushDescriptor::preset(BrushKind::Watercolor).to_brush_config_c();
    cfg.flags &= !c_flags::NON_BUILDUP;
    let decoded_wc = BrushDescriptor::from_brush_config_c(&cfg);
    assert_eq!(decoded_wc.kind, BrushKind::Watercolor);
    assert_eq!(decoded_wc.texture_atlas_id, 2);
    assert!(decoded_wc
        .capabilities
        .contains(BrushCapabilities::NO_BUILDUP));

    let mut existing_soft = BrushDescriptor::preset(BrushKind::SoftBrush);
    existing_soft.apply_brush_config_c(&cfg);
    assert_eq!(existing_soft.kind, BrushKind::SoftBrush);

    // MAJOR 07: set_tip_sharpness preserves raw_nib_angle_rad bit-exactly.
    let mut cal_cfg = BrushDescriptor::preset(BrushKind::ItalicCalligraphy).to_brush_config_c();
    cal_cfg.nib_angle_rad = 0.01_f32;
    let mut cal_desc = BrushDescriptor::from_brush_config_c(&cal_cfg);
    cal_desc.set_tip_sharpness(50);
    assert_eq!(
        cal_desc.to_brush_config_c().nib_angle_rad.to_bits(),
        0.01_f32.to_bits()
    );

    // MAJOR 08: ItalicCalligraphy honors custom min_width_mul=0.9 / max_width_mul=1.1.
    let mut narrow_cal_cfg =
        BrushDescriptor::preset(BrushKind::ItalicCalligraphy).to_brush_config_c();
    narrow_cal_cfg.base_width = 10.0;
    narrow_cal_cfg.min_width_mul = 0.9;
    narrow_cal_cfg.max_width_mul = 1.1;
    let narrow_cal = BrushDescriptor::from_brush_config_c(&narrow_cal_cfg);
    let diag = [
        make_point(0.0, 0.0, 0.0, 0.5, FRAC_PI_2, 0),
        make_point(10.0, 0.0, 0.0, 0.5, FRAC_PI_2, 4_166),
        make_point(10.0, 10.0, 0.0, 0.5, FRAC_PI_2, 4_166),
        make_point(20.0, 20.0, 0.0, 0.5, FRAC_PI_2, 4_166),
    ];
    let mut engine = BrushEngine::new();
    let mut baked = vec![StrokePoint::default(); diag.len()];
    let written = engine
        .bake_ribbon_widths(&narrow_cal, &diag, &mut baked)
        .expect("calligraphy bake");
    for pt in &baked[..written] {
        assert!(
            (8.99..=11.01).contains(&pt.width),
            "calligraphy width {} outside [9.0, 11.0]",
            pt.width
        );
    }

    // MAJOR 09: Fixed-width Watercolor (width_source = 0) emits constant radius 0.5 * W.
    let mut fixed_wc_cfg = BrushDescriptor::preset(BrushKind::Watercolor).to_brush_config_c();
    fixed_wc_cfg.width_source = 0;
    fixed_wc_cfg.base_width = 8.0;
    let fixed_wc = BrushDescriptor::from_brush_config_c(&fixed_wc_cfg);
    let varying_w_pts = [
        make_point(0.0, 0.0, 2.0, 0.2, FRAC_PI_2, 0),
        make_point(20.0, 0.0, 18.0, 0.9, FRAC_PI_2, 4_166),
    ];
    if let BrushRenderOutput::Stamps { instances, .. } = engine
        .render_stroke(&fixed_wc, &varying_w_pts, 4)
        .expect("fixed watercolor render")
    {
        assert_valid_stamps(instances);
        for s in instances {
            assert!((s.size[0] - 4.0).abs() < 1e-5);
            assert!((s.size[1] - 4.0).abs() < 1e-5);
        }
    } else {
        panic!("expected Stamps");
    }

    // MAJOR 10: Default GraphitePencil preset has opacity == 1.0 (matches Spec §4.B verbatim).
    let default_pencil = BrushDescriptor::preset(BrushKind::GraphitePencil);
    assert!((default_pencil.opacity - 1.0).abs() < 1e-6);
}

#[test]
fn round4_predicted_stroke_laser_dwell_and_deterministic_slider() {
    let mut engine = BrushEngine::new();
    let pts = [
        make_point(0.0, 0.0, 4.0, 0.5, FRAC_PI_2, 0),
        make_point(20.0, 0.0, 4.0, 0.5, FRAC_PI_2, 4_166),
    ];

    // MAJOR 11: accepts_predicted_samples & render_predicted_stroke gating.
    let mut fountain = BrushDescriptor::preset(BrushKind::Fountain);
    fountain.handwriting_prediction = true;
    assert!(fountain.accepts_predicted_samples());
    assert!(matches!(
        engine.render_predicted_stroke(&fountain, &pts, PredictedStrokeContinuation::default(), 7),
        Ok(Some(BrushRenderOutput::Ribbon { .. }))
    ));

    fountain.handwriting_prediction = false;
    assert!(!fountain.accepts_predicted_samples());
    assert!(matches!(
        engine.render_predicted_stroke(&fountain, &pts, PredictedStrokeContinuation::default(), 7),
        Ok(None)
    ));

    let mut laser_desc = BrushDescriptor::preset(BrushKind::LaserPointer);
    laser_desc.handwriting_prediction = true;
    assert!(!laser_desc.accepts_predicted_samples());
    assert!(matches!(
        engine.render_predicted_stroke(
            &laser_desc,
            &pts,
            PredictedStrokeContinuation::default(),
            7
        ),
        Ok(None)
    ));

    // MAJOR 13: Laser dwell-then-move uses newest dwell timestamp (born=10.7 -> eta=0.8),
    // NOT stale initial dwell timestamp (born=10.0 -> eta=0.1).
    laser_desc.base_width_pt = 10.0;
    laser_desc.laser_has_tail = true;
    laser_desc.laser_duration_ms = 1000;
    laser_desc.opacity = 1.0;

    let mut laser = EphemeralLaserState::new();
    laser.push(0.0, 0.0, 10.0);
    laser.push(0.0, 0.0, 10.3);
    laser.push(0.0, 0.0, 10.7); // newest dwell sample at origin
    laser.push(20.0, 0.0, 10.8);
    if let BrushRenderOutput::EphemeralLaser {
        trail_vertices,
        trail_indices,
        ..
    } = laser.render(&laser_desc, 10.9)
    {
        assert_valid_ribbon(trail_vertices, trail_indices);
        // Expected start width at eta=0.8: 10.0 * 0.8^0.8 ≈ 8.365 pt (vs stale eta=0.1 -> 1.58 pt).
        let start_w = (trail_vertices[0].pos[1] - trail_vertices[1].pos[1]).abs();
        assert!(
            (start_w - 10.0 * 0.8_f32.powf(0.8)).abs() < 1e-3,
            "dwell start width {start_w} should match eta=0.8"
        );
        // Expected start alpha at eta=0.8: 0.8^1.5 ≈ 0.7155 -> ~182/255 (vs stale ~8/255).
        let start_a = unpack_premul_rgba8(trail_vertices[0].rgba_packed)[3];
        assert!(
            start_a >= 170,
            "dwell start alpha {start_a} should reflect newest dwell timestamp (eta=0.8)"
        );
    } else {
        panic!("expected EphemeralLaser");
    }

    // MAJOR 05: Deterministic zero-libm slider_to_width_pt exact golden repeatability.
    let s1 = slider_to_width_pt(500, 10, 3000);
    let s2 = slider_to_width_pt(500, 10, 3000);
    assert_eq!(s1.to_bits(), s2.to_bits());
    assert!(s1.is_finite() && (0.2..=60.0).contains(&s1));
}

// ============================================================================
// Round-5 Audit Regressions (B01, M01..M10)
// ============================================================================

#[test]
fn round5_many_sharp_turns_and_fountain_flow_strict_bounds() {
    let mut engine = BrushEngine::new();

    // B01: 514 sharp turns are drawn to the end; more than one pass can hold are refused.
    let zigzag = |count: usize| -> Vec<StrokePoint> {
        (0..count)
            .map(|i| {
                let y = if i % 2 == 0 { 0.0 } else { 4.0 };
                make_point(i as f32 * 2.0, y, 2.0, 0.5, FRAC_PI_2, 4_166)
            })
            .collect()
    };
    let mut tech = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
    tech.horizontal_lock = false;
    tech.underline_pattern = UnderlinePattern::Single;
    let reach = drawn_length(engine.render_stroke(&tech, &zigzag(514), 1));
    let length = 513.0 * 20.0_f32.sqrt();
    assert!(reach > 0.99 * length, "{reach} of {length}");
    assert_eq!(
        engine.render_stroke(&tech, &zigzag(3_000), 1).err(),
        Some(BrushRenderError::BufferTooSmall)
    );

    // M01: Fountain & Flow with begin_grow_length_pt = 0.0 stay strictly inside [9.0, 11.0].
    let pts: Vec<StrokePoint> = (0..16)
        .map(|i| {
            let f = if i % 2 == 0 { 0.05 } else { 1.0 };
            make_point(
                i as f32 * 8.0,
                (i as f32 * 0.7).sin() * 12.0,
                0.0,
                f,
                FRAC_PI_2,
                4_166,
            )
        })
        .collect();

    for kind in [BrushKind::Fountain, BrushKind::Flow] {
        let mut cfg = BrushDescriptor::preset(kind).to_brush_config_c();
        cfg.base_width = 10.0;
        cfg.min_width_mul = 0.9;
        cfg.max_width_mul = 1.1;
        cfg.nib_thin = 0.5;
        let mut desc = BrushDescriptor::preset(kind);
        desc.apply_brush_config_c(&cfg);
        desc.begin_grow_length_pt = 0.0;

        let mut baked = vec![StrokePoint::default(); pts.len()];
        let written = engine
            .bake_ribbon_widths(&desc, &pts, &mut baked)
            .expect("bake fountain/flow");
        for pt in &baked[..written] {
            assert!(
                (8.99..=11.01).contains(&pt.width),
                "{kind:?} width {} escaped [9.0, 11.0]",
                pt.width
            );
        }
    }
}

#[test]
fn round5_stamp_baked_parity_preset_metadata_and_fixed_width_lock() {
    let mut eng_a = BrushEngine::new();
    let mut eng_b = BrushEngine::new();

    // M02: Watercolor & SoftBrush preserve dynamic StrokePoint::width [4..20] across bake & replay.
    let pts = [
        make_point(0.0, 0.0, 4.0, 0.3, FRAC_PI_2, 0),
        make_point(12.0, 5.0, 12.0, 0.6, FRAC_PI_2, 4_166),
        make_point(24.0, 2.0, 20.0, 0.9, FRAC_PI_2, 4_166),
    ];
    for kind in [BrushKind::Watercolor, BrushKind::SoftBrush] {
        let desc = BrushDescriptor::preset(kind);
        let mut baked = vec![StrokePoint::default(); pts.len()];
        let written = eng_a
            .bake_ribbon_widths(&desc, &pts, &mut baked)
            .expect("stamp bake");
        assert!((baked[0].width - 4.0).abs() < 1e-5);
        assert!((baked[2].width - 20.0).abs() < 1e-5);
        match (
            eng_a.render_stroke(&desc, &pts, 77).expect("live stamp"),
            eng_b
                .render_persisted_stroke(&desc, &baked[..written], 77)
                .expect("baked stamp"),
        ) {
            (
                BrushRenderOutput::Stamps { instances: la, .. },
                BrushRenderOutput::Stamps { instances: lb, .. },
            ) => {
                assert_eq!(la.len(), lb.len());
                for (a, b) in la.iter().zip(lb.iter()) {
                    assert_eq!(stamp_bits(a), stamp_bits(b));
                }
            }
            other => panic!("expected Stamps pair for {kind:?}, got {other:?}"),
        }
    }

    // M03: BrushPresetMetadata losslessly restores SoftBrush (atlas 3, NO_BUILDUP=false) & Flow.
    let soft = BrushDescriptor::preset(BrushKind::SoftBrush);
    let soft_meta = soft.preset_metadata();
    let soft_cfg = soft.to_brush_config_c();
    let restored_soft =
        BrushDescriptor::from_brush_config_c_with_metadata(&soft_cfg, Some(&soft_meta));
    assert_eq!(restored_soft.kind, BrushKind::SoftBrush);
    assert_eq!(restored_soft.texture_atlas_id, soft.texture_atlas_id);
    assert!(!restored_soft
        .capabilities
        .contains(BrushCapabilities::NO_BUILDUP));

    let fallback_wc = BrushDescriptor::from_brush_config_c_with_metadata(&soft_cfg, None);
    assert_eq!(fallback_wc.kind, BrushKind::Watercolor);

    let mut flow = BrushDescriptor::preset(BrushKind::Flow);
    flow.begin_grow_length_pt = 9.5;
    flow.body_smoothness = 0.72;
    let flow_meta = flow.preset_metadata();
    let restored_flow = BrushDescriptor::from_brush_config_c_with_metadata(
        &flow.to_brush_config_c(),
        Some(&flow_meta),
    );
    assert_eq!(restored_flow.kind, BrushKind::Flow);
    assert!((restored_flow.begin_grow_length_pt - 9.5).abs() < 1e-5);
    assert!((restored_flow.body_smoothness - 0.72).abs() < 1e-5);

    // M04 + M05: Fixed lock survives set_tip_sharpness/apply_feel_preset; Calligraphy DownStroke/Force.
    let mut fixed_cal = BrushDescriptor::preset(BrushKind::ItalicCalligraphy);
    fixed_cal.base_width_pt = 6.0;
    fixed_cal.set_fixed_width(true);
    fixed_cal.set_tip_sharpness(80);
    fixed_cal.apply_feel_preset(BrushFeelPreset::CalligraphyExpressive);
    assert!(!fixed_cal.resolved_width_params().0);

    let mut force_cal = BrushDescriptor::preset(BrushKind::ItalicCalligraphy);
    force_cal.base_width_pt = 6.0;
    force_cal.width_source = WidthSource::Force;
    force_cal.nib_rule = NibRule::DownStroke;
    let mut baked_force = vec![StrokePoint::default(); pts.len()];
    let n = eng_a
        .bake_ribbon_widths(&force_cal, &pts, &mut baked_force)
        .expect("calligraphy Force+DownStroke bake");
    assert!(
        baked_force[n - 1].width > baked_force[0].width,
        "ItalicCalligraphy Force mode must widen with higher force"
    );
}

#[test]
fn round5_predicted_continuation_fountain_and_dashed_phase() {
    let mut engine = BrushEngine::new();

    // M06: PredictedStrokeContinuation avoids restarting Fountain begin_grow & keeps Dashed phase.
    let mut fountain = BrushDescriptor::preset(BrushKind::Fountain);
    fountain.base_width_pt = 6.0;
    fountain.begin_grow_length_pt = 20.0;
    fountain.handwriting_prediction = true;
    let pred_pts = [
        make_point(30.0, 10.0, 6.0, 0.7, FRAC_PI_2, 4_166),
        make_point(40.0, 10.0, 6.0, 0.7, FRAC_PI_2, 4_166),
    ];
    let cont = PredictedStrokeContinuation {
        anchor_point: Some(make_point(25.0, 10.0, 6.0, 0.7, FRAC_PI_2, 4_166)),
        prior_arc_length_pt: 25.0,
        prior_width_pt: 6.0,
    };
    let cont_span = match engine
        .render_predicted_stroke(&fountain, &pred_pts, cont, 1)
        .expect("predicted fountain with continuation")
        .expect("should produce ribbon")
    {
        BrushRenderOutput::Ribbon { vertices, .. } => vertices
            .iter()
            .map(|v| (v.pos[1] - 10.0).abs())
            .fold(0.0_f32, f32::max),
        other => panic!("expected Ribbon, got {other:?}"),
    };
    let fresh_span = match engine
        .render_predicted_stroke(
            &fountain,
            &pred_pts,
            PredictedStrokeContinuation::default(),
            1,
        )
        .expect("predicted fountain without continuation")
        .expect("should produce ribbon")
    {
        BrushRenderOutput::Ribbon { vertices, .. } => vertices
            .iter()
            .map(|v| (v.pos[1] - 10.0).abs())
            .fold(0.0_f32, f32::max),
        other => panic!("expected Ribbon, got {other:?}"),
    };
    assert!(
        cont_span > fresh_span,
        "continuation past begin_grow should not restart start taper ({cont_span} vs {fresh_span})"
    );

    // M06 (pattern phase): DashedPen (W=2, amp=0, spacing=0 -> L_on=3.0, L_off=2.0) starting at
    // prior_arc_length_pt=3.0 begins in the off-phase gap [3..5], unlike prior_arc_length_pt=0.0.
    let mut dashed = BrushDescriptor::preset(BrushKind::DashedPen);
    dashed.base_width_pt = 2.0;
    dashed.pattern_amplitude = 0.0;
    dashed.pattern_spacing = 0.0;
    dashed.handwriting_prediction = true;
    let short_pred = [
        make_point(0.0, 10.0, 2.0, 0.5, FRAC_PI_2, 0),
        make_point(1.5, 10.0, 2.0, 0.5, FRAC_PI_2, 4_166),
    ];
    let phase_off_verts = match engine
        .render_predicted_stroke(
            &dashed,
            &short_pred,
            PredictedStrokeContinuation {
                anchor_point: None,
                prior_arc_length_pt: 3.0,
                prior_width_pt: 2.0,
            },
            1,
        )
        .expect("dashed off-phase predicted")
        .expect("should return Ribbon")
    {
        BrushRenderOutput::Ribbon { vertices, .. } => vertices.len(),
        other => panic!("expected Ribbon, got {other:?}"),
    };
    let phase_on_verts = match engine
        .render_predicted_stroke(
            &dashed,
            &short_pred,
            PredictedStrokeContinuation::default(),
            1,
        )
        .expect("dashed on-phase predicted")
        .expect("should return Ribbon")
    {
        BrushRenderOutput::Ribbon { vertices, .. } => vertices.len(),
        other => panic!("expected Ribbon, got {other:?}"),
    };
    assert_eq!(phase_off_verts, 0, "prior_arc=3.0 starts in off-phase gap");
    assert!(phase_on_verts > 0, "prior_arc=0.0 starts in on-phase dash");
}

#[test]
fn round5_batch_laser_isolation_and_5s_240hz_tail() {
    let mut engine = BrushEngine::new();
    let pred_pts = [
        make_point(30.0, 10.0, 6.0, 0.7, FRAC_PI_2, 4_166),
        make_point(40.0, 10.0, 6.0, 0.7, FRAC_PI_2, 4_166),
    ];

    // M07: Batch render_stroke(LaserPointer) never mutates live laser_state (t = 100s).
    let laser_desc = BrushDescriptor::preset(BrushKind::LaserPointer);
    engine.push_laser_sample(77.0, 88.0, 100.0);
    assert_eq!(engine.laser_state().len(), 1);
    let _ = engine
        .render_stroke(&laser_desc, &pred_pts, 1)
        .expect("batch laser render");
    assert_eq!(engine.laser_state().len(), 1);
    if let BrushRenderOutput::EphemeralLaser { head_center, .. } =
        engine.tick_and_render_laser(&laser_desc, 100.1)
    {
        assert!((head_center[0] - 77.0).abs() < 1e-5);
        assert!((head_center[1] - 88.0).abs() < 1e-5);
    }

    // M08: 5s continuous 240Hz (1200 samples) preserves t=0.0 tail and prunes cleanly at 10.1s.
    let mut laser_5s = BrushDescriptor::preset(BrushKind::LaserPointer);
    laser_5s.laser_duration_ms = 5000;
    laser_5s.laser_has_tail = true;
    engine.laser_state_mut().clear();
    for i in 0..1200_u32 {
        engine.push_laser_sample(i as f32 * 0.5, 10.0, f64::from(i) / 240.0);
    }
    if let BrushRenderOutput::EphemeralLaser {
        trail_vertices,
        trail_indices,
        ..
    } = engine.tick_and_render_laser(&laser_5s, 4.996)
    {
        assert_valid_ribbon(trail_vertices, trail_indices);
        assert!(trail_vertices[0].pos[0].abs() < 1.0);
    }
    let _ = engine.tick_and_render_laser(&laser_5s, 10.1);
    assert!(engine.laser_state().is_empty());
}

#[test]
fn round5_double_u_turn_and_zero_spacing_wave_preview() {
    let mut engine = BrushEngine::new();

    // M09: Double pattern on 180° U-turn (0,0)->(10,0)->(0,0): two strips stay strictly on
    // opposite sides without crossing at (5,0).
    let mut double_desc = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
    double_desc.base_width_pt = 1.0;
    double_desc.underline_pattern = UnderlinePattern::Double;
    double_desc.pattern_amplitude = 0.5;
    double_desc.horizontal_lock = false;
    let u_turn = [
        make_point(0.0, 0.0, 1.0, 0.5, FRAC_PI_2, 0),
        make_point(10.0, 0.0, 1.0, 0.5, FRAC_PI_2, 4_166),
        make_point(0.0, 0.0, 1.0, 0.5, FRAC_PI_2, 4_166),
    ];
    if let BrushRenderOutput::Ribbon {
        vertices, indices, ..
    } = engine
        .render_stroke(&double_desc, &u_turn, 1)
        .expect("Double U-turn should render")
    {
        assert_valid_ribbon(vertices, indices);
        let comps = count_connected_components(vertices.len(), indices);
        assert_eq!(comps.len(), 2);
        let c0_pos = comps[0].iter().all(|&i| vertices[i].pos[1] > 0.0);
        let c0_neg = comps[0].iter().all(|&i| vertices[i].pos[1] < 0.0);
        let c1_pos = comps[1].iter().all(|&i| vertices[i].pos[1] > 0.0);
        let c1_neg = comps[1].iter().all(|&i| vertices[i].pos[1] < 0.0);
        assert!(
            (c0_pos && c1_neg) || (c0_neg && c1_pos),
            "Double U-turn strips must stay strictly separated on opposite sides of y=0"
        );
    }

    // M10: Wave with W=0.2, pattern_spacing=0.0 on 250x66 preview succeeds without BufferTooSmall.
    let mut dense_wave = BrushDescriptor::preset(BrushKind::TechnicalUnderline);
    dense_wave.base_width_pt = 0.2;
    dense_wave.underline_pattern = UnderlinePattern::Wave;
    dense_wave.pattern_spacing = 0.0;
    dense_wave.pattern_amplitude = 0.5;
    dense_wave.horizontal_lock = false;
    if let BrushRenderOutput::Ribbon {
        vertices, indices, ..
    } = engine
        .render_preview_stroke(&dense_wave, 250.0, 66.0)
        .expect("dense Wave W=0.2 spacing=0.0 250x66 preview must succeed")
    {
        assert_valid_ribbon(vertices, indices);
    } else {
        panic!("expected Ribbon");
    }
}

// ============================================================================
// Proptest: LCG scatter, c_flags roundtrip, and stamp brush safety invariants
// ============================================================================

proptest! {
    #[test]
    fn prop_lcg_scatter_always_bounded_and_repeatable(seed in any::<f64>()) {
        let a = deterministic_lcg_scatter(seed);
        let b = deterministic_lcg_scatter(seed);
        prop_assert!(a.is_finite());
        prop_assert!((-1.0..=1.0).contains(&a));
        prop_assert_eq!(a.to_bits(), b.to_bits());
    }

    #[test]
    fn prop_c_flags_roundtrip_and_zero_reserved(
        straight_snap in any::<bool>(),
        non_buildup in any::<bool>(),
        pressure_cone_85_75 in any::<bool>(),
        blend_raw in 0_u8..4_u8,
        pattern_raw in 0_u8..6_u8,
        tape_mode in 0_u8..3_u8,
        laser_tail in any::<bool>(),
        horizontal_lock in any::<bool>(),
        auto_deselect_hint in any::<bool>(),
    ) {
        let flags = DecodedCFlags {
            straight_snap,
            non_buildup,
            pressure_cone_85_75,
            highlighter_blend: HighlighterBlendMode::from_bits(blend_raw),
            line_pattern: UnderlinePattern::from_bits(pattern_raw),
            tape_mode,
            laser_tail,
            horizontal_lock,
            auto_deselect_hint,
        };
        let encoded = encode_c_flags(flags);
        prop_assert_eq!(encoded & !0x1FFF, 0);
        prop_assert_eq!(decode_c_flags(encoded), flags);
    }

    #[test]
    fn prop_graphite_and_watercolor_zero_nan(
        seed in any::<u64>(),
        base_width in 0.2_f32..30.0_f32,
        altitude in 0.0_f32..FRAC_PI_2,
        force in 0.0_f32..1.0_f32,
        dx in 1.0_f32..20.0_f32,
        dy in -20.0_f32..20.0_f32,
    ) {
        let pts = vec![
            make_point(0.0, 0.0, base_width, force, altitude, 4_166),
            make_point(dx, dy, base_width, force, altitude, 4_166),
            make_point(dx * 2.0, dy * 1.5, base_width, force, altitude, 4_166),
        ];
        let mut engine = BrushEngine::new();
        for kind in [BrushKind::GraphitePencil, BrushKind::Watercolor, BrushKind::SoftBrush] {
            let mut desc = BrushDescriptor::preset(kind);
            desc.base_width_pt = base_width;
            if let Ok(BrushRenderOutput::Stamps { instances, .. }) = engine.render_stroke(&desc, &pts, seed) {
                prop_assert!(!instances.is_empty());
                for s in instances {
                    prop_assert!(s.center[0].is_finite() && s.center[1].is_finite());
                    prop_assert!(s.size[0].is_finite() && s.size[1].is_finite());
                    prop_assert!(s.size[0] > 0.0 && s.size[1] > 0.0);
                    prop_assert!(s.rotation_rad.is_finite());
                    prop_assert!(s.opacity.is_finite() && (0.0..=1.0).contains(&s.opacity));
                }
            } else {
                prop_assert!(false, "stamp brush must emit Ok(Stamps)");
            }
        }
    }
}
