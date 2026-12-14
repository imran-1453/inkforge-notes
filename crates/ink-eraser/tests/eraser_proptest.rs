//! Property-based fuzz tests (`10_000` polygon cases + affine/filter properties) for `ink-eraser`.

use core::f32::consts::TAU;

use ink_contracts::StrokePoint;
use ink_eraser::{
    apply_affine_to_stroke_points, boxed_rect_to_polygon, build_eraser_capsule,
    clip_stroke_polygon, signed_area_ring, slice_stroke_polygon, AffineTransform2D, EntityKind,
    LassoFilterFlags, LassoFilterMask, LassoGeometryMode, SlicedPolygonShape,
    MAX_AFFINE_STROKE_WIDTH_PT, MIN_AFFINE_STROKE_WIDTH_PT,
};
use proptest::prelude::*;

fn assert_shapes_clean(shapes: &[SlicedPolygonShape]) -> Result<(), TestCaseError> {
    for shape in shapes {
        prop_assert!(shape.is_valid(), "invalid shape returned: {shape:?}");
        for &[x, y] in &shape.outer {
            prop_assert!(x.is_finite() && y.is_finite(), "non-finite outer vertex");
        }
        let outer_area = signed_area_ring(&shape.outer);
        prop_assert!(
            outer_area.is_finite() && outer_area > 0.0,
            "outer ring must be CCW with finite positive area, got {outer_area}"
        );
        for hole in &shape.holes {
            for &[x, y] in hole {
                prop_assert!(x.is_finite() && y.is_finite(), "non-finite hole vertex");
            }
            let hole_area = signed_area_ring(hole);
            prop_assert!(
                hole_area.is_finite() && hole_area < 0.0,
                "hole ring must be CW with finite negative area, got {hole_area}"
            );
        }
        let net = shape.net_area();
        prop_assert!(
            net.is_finite() && net > 0.0,
            "net area must be finite and positive, got {net}"
        );
    }
    Ok(())
}

fn make_rect_ccw(cx: f32, cy: f32, half_w: f32, half_h: f32) -> Vec<[f32; 2]> {
    boxed_rect_to_polygon([cx - half_w, cy - half_h], [cx + half_w, cy + half_h]).to_vec()
}

fn make_rect_cw(cx: f32, cy: f32, half_w: f32, half_h: f32) -> Vec<[f32; 2]> {
    let mut ring = make_rect_ccw(cx, cy, half_w, half_h);
    ring.reverse();
    ring
}

fn non_finite_val(kind: u8) -> f32 {
    match kind % 3 {
        0 => f32::NAN,
        1 => f32::INFINITY,
        _ => f32::NEG_INFINITY,
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        ..ProptestConfig::with_cases(10_000)
    })]

    /// 10,000 randomized intersecting, holed, degenerate (`Δx²+Δy² <= 1.0`),
    /// extreme-coordinate (`±1e6..±1e9`), and `NaN`/`Inf` polygon fuzz cases:
    /// 0 panics, 0 `NaN`/`Inf` outputs, valid winding & positive finite areas.
    #[test]
    fn slice_and_clip_10000_random_polygons_zero_panic_zero_nan(
        scenario in 0u8..5,
        sx in -500.0_f32..500.0_f32,
        sy in -500.0_f32..500.0_f32,
        hw in 2.0_f32..120.0_f32,
        hh in 2.0_f32..120.0_f32,
        dx in -150.0_f32..150.0_f32,
        dy in -150.0_f32..150.0_f32,
        radius in 0.1_f32..80.0_f32,
        hole_scale in 0.15_f32..0.75_f32,
        scale_exp in 6i32..10i32,
        bad_kind in 0u8..3u8,
    ) {
        let (subjects, clip_poly): (Vec<SlicedPolygonShape>, Vec<[f32; 2]>) = match scenario {
            // 0: Intersecting standard rectangle + capsule sweep
            0 => {
                let subj = SlicedPolygonShape {
                    outer: make_rect_ccw(sx, sy, hw, hh),
                    holes: Vec::new(),
                };
                let p0 = [sx - dx * 0.5, sy - dy * 0.5];
                let p1 = [sx + dx * 0.5, sy + dy * 0.5];
                let cap = build_eraser_capsule(p0, p1, radius);
                (vec![subj], cap)
            }
            // 1: Holed subject polygon sliced/clipped by capsule or box
            1 => {
                let outer = make_rect_ccw(sx, sy, hw, hh);
                let hole = make_rect_cw(sx, sy, hw * hole_scale, hh * hole_scale);
                let subj = SlicedPolygonShape {
                    outer,
                    holes: vec![hole],
                };
                let p0 = [sx + dx * 0.25, sy - dy * 0.25];
                let p1 = [sx - dx * 0.25, sy + dy * 0.25];
                let cap = build_eraser_capsule(p0, p1, radius * 0.5);
                (vec![subj], cap)
            }
            // 2: Degenerate segment (Δx²+Δy² <= 1.0) and tiny/zero-area rings
            2 => {
                let subj = SlicedPolygonShape {
                    outer: make_rect_ccw(sx, sy, hw, hh),
                    holes: Vec::new(),
                };
                let tiny_dx = (dx / 150.0) * 0.6;
                let tiny_dy = (dy / 150.0) * 0.6;
                let p0 = [sx, sy];
                let p1 = [sx + tiny_dx, sy + tiny_dy];
                let cap = build_eraser_capsule(p0, p1, radius);
                (vec![subj], cap)
            }
            // 3: Extreme coordinates (±1e6 .. ±1e9) hammering i64 -> IntPoint overflow armor
            3 => {
                let factor = 10.0_f32.powi(scale_exp);
                let base_x = (sx / 500.0) * factor;
                let base_y = (sy / 500.0) * factor;
                let span_x = (hw / 120.0) * (factor * 0.01).max(10.0);
                let span_y = (hh / 120.0) * (factor * 0.01).max(10.0);
                let subj = SlicedPolygonShape {
                    outer: make_rect_ccw(base_x, base_y, span_x, span_y),
                    holes: Vec::new(),
                };
                let clip = make_rect_ccw(
                    base_x + span_x * 0.5,
                    base_y,
                    span_x * 0.75,
                    span_y * 0.75,
                );
                (vec![subj], clip)
            }
            // 4: Non-finite (NaN / +Inf / -Inf) coordinates in subject or clip
            _ => {
                let bad = non_finite_val(bad_kind);
                let mut outer = make_rect_ccw(sx, sy, hw, hh);
                let mut clip = make_rect_ccw(sx + 5.0, sy + 5.0, hw * 0.5, hh * 0.5);
                if bad_kind % 2 == 0 {
                    if let Some(first) = outer.first_mut() {
                        first[0] = bad;
                    }
                } else if let Some(first) = clip.first_mut() {
                    first[1] = bad;
                }
                let subj = SlicedPolygonShape {
                    outer,
                    holes: Vec::new(),
                };
                (vec![subj], clip)
            }
        };

        let (_did_intersect, sliced) = slice_stroke_polygon(&subjects, &clip_poly);
        assert_shapes_clean(&sliced)?;

        let (inside, outside) = clip_stroke_polygon(&subjects, &clip_poly);
        assert_shapes_clean(&inside)?;
        assert_shapes_clean(&outside)?;
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        ..ProptestConfig::with_cases(2_000)
    })]

    #[test]
    fn affine_transform_width_clamp_and_contract_matrix_parity(
        px in -1_000.0_f32..1_000.0_f32,
        py in -1_000.0_f32..1_000.0_f32,
        tx in -1_000.0_f32..1_000.0_f32,
        ty in -1_000.0_f32..1_000.0_f32,
        sx in -500.0_f32..500.0_f32,
        sy in -500.0_f32..500.0_f32,
        angle in -TAU..TAU,
        allow_exceed in any::<bool>(),
        pt_x in -500.0_f32..500.0_f32,
        pt_y in -500.0_f32..500.0_f32,
        width in 0.0_f32..400.0_f32,
    ) {
        let tf = AffineTransform2D {
            pivot: [px, py],
            translate: [tx, ty],
            scale: [sx, sy],
            angle_rad: angle,
            allow_exceed_max_width: allow_exceed,
        };
        let mat = tf.to_contract_affine2d();
        prop_assert!(mat.a.is_finite() && mat.b.is_finite());
        prop_assert!(mat.c.is_finite() && mat.d.is_finite());
        prop_assert!(mat.tx.is_finite() && mat.ty.is_finite());

        let mut pts = [StrokePoint {
            x: pt_x,
            y: pt_y,
            width,
            force: 0.5,
            tilt_packed: 0,
            dt_micros: 0,
        }];
        apply_affine_to_stroke_points(&mut pts, tf);

        prop_assert!(pts[0].x.is_finite() && pts[0].y.is_finite());
        prop_assert!(pts[0].width.is_finite());
        prop_assert!(pts[0].width >= MIN_AFFINE_STROKE_WIDTH_PT);
        if !allow_exceed {
            prop_assert!(pts[0].width <= MAX_AFFINE_STROKE_WIDTH_PT);
        }

        let mx = mat.a * pt_x + mat.b * pt_y + mat.tx;
        let my = mat.c * pt_x + mat.d * pt_y + mat.ty;
        let mag_x = (mat.a * pt_x).abs() + (mat.b * pt_y).abs() + mat.tx.abs();
        let mag_y = (mat.c * pt_x).abs() + (mat.d * pt_y).abs() + mat.ty.abs();
        let tol_x = (mag_x * 1e-5).max(1e-2);
        let tol_y = (mag_y * 1e-5).max(1e-2);
        prop_assert!((pts[0].x - mx).abs() <= tol_x);
        prop_assert!((pts[0].y - my).abs() <= tol_y);
    }

    #[test]
    fn lasso_filter_mask_and_geometry_mode_bitmask_roundtrip(
        handwriting in any::<bool>(),
        highlighter in any::<bool>(),
        images in any::<bool>(),
        text_boxes in any::<bool>(),
        masking_tapes in any::<bool>(),
        raw_bits in any::<u8>(),
    ) {
        let mask = LassoFilterMask {
            handwriting,
            highlighter,
            images,
            text_boxes,
            masking_tapes,
        };
        let flags = mask.to_flags();
        prop_assert_eq!(LassoFilterMask::from_flags(flags), mask);

        prop_assert_eq!(
            mask.allows(EntityKind::Handwriting),
            flags.contains(LassoFilterFlags::HANDWRITING)
        );
        prop_assert_eq!(
            mask.allows(EntityKind::Highlighter),
            flags.contains(LassoFilterFlags::HIGHLIGHTER)
        );
        prop_assert_eq!(
            mask.allows(EntityKind::Image),
            flags.contains(LassoFilterFlags::IMAGES)
        );
        prop_assert_eq!(
            mask.allows(EntityKind::TextFrame),
            flags.contains(LassoFilterFlags::TEXT_BOXES)
        );
        prop_assert_eq!(
            mask.allows(EntityKind::Tape),
            flags.contains(LassoFilterFlags::MASKING_TAPES)
        );

        let truncated = LassoFilterFlags::from_bits_truncate(raw_bits);
        prop_assert_eq!(truncated.bits(), raw_bits & 0b0001_1111);

        match LassoGeometryMode::from_u8(raw_bits) {
            Some(mode) => {
                prop_assert!(raw_bits <= 1);
                prop_assert_eq!(mode.to_u8(), raw_bits);
            }
            None => prop_assert!(raw_bits > 1),
        }
    }
}

#[test]
fn affine_contract_matrix_parity_under_catastrophic_cancellation() {
    let tf = AffineTransform2D {
        pivot: [-62.996_19, 469.016_97],
        translate: [-830.435_7, 400.724_64],
        scale: [-398.543_58, 0.0],
        angle_rad: 5.255_642,
        allow_exceed_max_width: false,
    };
    let pt_x = 63.400_803_f32;
    let pt_y = 493.033_84_f32;
    let mat = tf.to_contract_affine2d();
    let mut pts = [StrokePoint {
        x: pt_x,
        y: pt_y,
        width: 0.0,
        force: 0.5,
        tilt_packed: 0,
        dt_micros: 0,
    }];
    apply_affine_to_stroke_points(&mut pts, tf);

    let mx = mat.a * pt_x + mat.b * pt_y + mat.tx;
    let my = mat.c * pt_x + mat.d * pt_y + mat.ty;
    let mag_x = (mat.a * pt_x).abs() + (mat.b * pt_y).abs() + mat.tx.abs();
    let mag_y = (mat.c * pt_x).abs() + (mat.d * pt_y).abs() + mat.ty.abs();
    let tol_x = (mag_x * 1e-5).max(1e-2);
    let tol_y = (mag_y * 1e-5).max(1e-2);

    assert!(pts[0].x.is_finite() && pts[0].y.is_finite());
    assert!((pts[0].width - MIN_AFFINE_STROKE_WIDTH_PT).abs() < 1e-6);
    assert!((pts[0].x - mx).abs() <= tol_x);
    assert!((pts[0].y - my).abs() <= tol_y);
}
