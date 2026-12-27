use ink_storage::template::{
    blend_paper_warmth_rgba as warmth, generate_template_primitives as generate, presets,
    Orientation, PaperSize, PaperTemplateSpec, TemplateStyle as Style, VectorPrimitive as Shape,
};

fn sample(style: Style) -> PaperTemplateSpec {
    let mut spec = presets().remove(0);
    spec.style = style;
    spec.orientation = Orientation::Portrait;
    spec.paper_size = PaperSize::Custom {
        width_pt: 240.0,
        height_pt: 350.0,
    };
    spec.spacing_pt = 20.0;
    spec.margins_pt = [10.0, 20.0, 30.0, 30.0];
    spec
}

fn inside(shape: &Shape, width: f32, height: f32) {
    let point = |x, y| {
        assert!(
            (0.0..=width).contains(&x) && (0.0..=height).contains(&y),
            "{shape:?}"
        );
    };
    match *shape {
        Shape::Line {
            x0,
            y0,
            x1,
            y1,
            width_pt,
            ..
        } => {
            point(x0, y0);
            point(x1, y1);
            assert!(width_pt.is_finite() && width_pt > 0.0);
        }
        Shape::Dot {
            cx,
            cy,
            radius_pt: r,
            ..
        } => {
            point(cx - r, cy - r);
            point(cx + r, cy + r);
            assert!(r > 0.0);
        }
        Shape::StrokeRect { x, y, w, h, .. } | Shape::FillRect { x, y, w, h, .. } => {
            point(x, y);
            point(x + w, y + h);
            assert!(w > 0.0 && h > 0.0);
        }
    }
}

#[test]
fn all_styles_fit_each_paper_in_both_orientations() {
    let catalog = presets();
    assert_eq!(catalog.len(), 16);
    for mut spec in catalog {
        for size in [
            PaperSize::A3,
            PaperSize::A4,
            PaperSize::A5,
            PaperSize::A6,
            PaperSize::Letter,
            PaperSize::Legal,
            PaperSize::Tabloid,
        ] {
            for orientation in [Orientation::Portrait, Orientation::Landscape] {
                spec.paper_size = size;
                spec.orientation = orientation;
                let (w, h) = size.dimensions_pt(orientation);
                let shapes = generate(&spec);
                assert_eq!(
                    shapes[0],
                    Shape::FillRect {
                        x: 0.0,
                        y: 0.0,
                        w,
                        h,
                        rgba: spec.background_rgba
                    }
                );
                assert_eq!(shapes.len() == 1, spec.style == Style::Blank);
                for shape in &shapes {
                    inside(shape, w, h);
                }
            }
        }
    }
}

#[test]
fn cornell_markers_and_grid_respect_asymmetric_margins() {
    for style in [Style::CornellGrid, Style::CornellRuled] {
        let spec = sample(style);
        let shapes = generate(&spec);
        for (x0, y0, x1, y1) in [
            (10., 50., 210., 50.),
            (10., 275., 210., 275.),
            (66., 50., 66., 275.),
        ] {
            assert!(shapes.contains(&Shape::Line {
                x0,
                y0,
                x1,
                y1,
                width_pt: 1.,
                rgba: spec.accent_line_rgba
            }));
        }
        let mut vertical = 0;
        for shape in &shapes {
            if let Shape::Line {
                x0,
                y0,
                x1,
                y1,
                rgba,
                ..
            } = *shape
            {
                if rgba == spec.primary_line_rgba {
                    assert!(x0 >= 66. && y0 >= 50. && x1 <= 210. && y1 <= 275.);
                    vertical += usize::from((x1 - x0).abs() < 0.001);
                }
            }
        }
        assert_eq!(vertical, if style == Style::CornellGrid { 7 } else { 0 });
    }
}

#[test]
fn staves_and_structured_pages_have_complete_groups() {
    let music = generate(&sample(Style::MusicStaff));
    assert_eq!(music.len(), 1 + 5 * 7);
    for (i, staff) in music[1..].as_chunks::<7>().0.iter().enumerate() {
        for j in 0..5 {
            let y = 20. + i as f32 * 60. + j as f32 * 6.;
            assert!(staff.iter().any(|s| matches!(s,
                Shape::Line { x0: 10., y0, x1: 210., y1, .. }
                if (y0 - y).abs() + (y1 - y).abs() < 0.001
            )));
        }
    }
    assert!(generate(&sample(Style::McKinsey)).iter().any(|s| matches!(
        s,
        Shape::StrokeRect {
            x: 10.,
            y: 20.,
            w: 200.,
            h: 36.,
            ..
        }
    )));
    assert_eq!(
        generate(&sample(Style::EbbinghausReview))
            .iter()
            .filter(|s| matches!(s, Shape::StrokeRect { w, h, .. } if (w - h).abs() < 0.001))
            .count(),
        6
    );
}

#[test]
fn isometric_and_flat_top_lattices_have_exact_pitch() {
    let iso = generate(&sample(Style::IsometricGrid));
    let mut slopes = [false; 2];
    let mut columns = Vec::new();
    for shape in iso {
        if let Shape::Line { x0, y0, x1, y1, .. } = shape {
            if (x1 - x0).abs() < 0.001 {
                columns.push(x0);
            } else {
                let slope = (y1 - y0) / (x1 - x0);
                assert!((slope.abs() - 0.577_350_27).abs() < 0.001);
                slopes[usize::from(slope > 0.)] = true;
            }
        }
    }
    assert_eq!(slopes, [true, true]);
    assert!((columns[1] - columns[0] - 10. * 3_f32.sqrt()).abs() < 0.001);
    let hex = generate(&sample(Style::HexGrid));
    for (x, y) in [
        (20., 20.),
        (50., 20. + 10. * 3_f32.sqrt()),
        (20., 20. + 20. * 3_f32.sqrt()),
    ] {
        assert!(hex.iter().any(|s| matches!(s,
            Shape::Line { x0, y0, x1, y1, .. }
            if (x0 - x).abs() + (x1 - x - 20.).abs() + (y0 - y).abs() + (y1 - y).abs() < 0.001
        )));
    }
}

#[test]
fn invalid_or_dense_specs_cannot_create_unbounded_geometry() {
    for mut spec in presets() {
        spec.paper_size = PaperSize::Custom {
            width_pt: 14400.,
            height_pt: 14400.,
        };
        for value in [
            f32::NAN,
            f32::INFINITY,
            -1.,
            0.,
            f32::MIN_POSITIVE,
            f32::MAX,
        ] {
            spec.spacing_pt = value;
            spec.line_width_pt = value;
            let shapes = generate(&spec);
            assert!(shapes.len() <= 131_072);
            for s in shapes {
                inside(&s, 14400., 14400.);
            }
        }
    }
}

#[test]
fn malformed_margins_cannot_extend_the_writing_area() {
    let mut spec = sample(Style::HexGrid);
    spec.margins_pt = [f32::NAN, -5., f32::NEG_INFINITY, 0.];
    for shape in generate(&spec) {
        inside(&shape, 240., 350.);
    }
    spec.margins_pt = [50., 0., 200., f32::INFINITY];
    assert_eq!(generate(&spec).len(), 1);
}

#[test]
fn warmth_blends_rgb_preserves_alpha_and_clamps_input() {
    assert_eq!(warmth(u32::MAX, 0.), u32::MAX);
    assert_eq!(warmth(u32::MAX, 1.), 0xFFFE_EAFF);
    assert_eq!(warmth(0x0000_0042, -1.), 0x42);
    assert_eq!(warmth(0x0000_0042, 0.5), 0x807F_7542);
    assert_eq!(warmth(0x0000_0042, 2.), 0xFFFE_EA42);
    assert_eq!(warmth(0x1234_5642, f32::NAN), 0x1234_5642);
}
