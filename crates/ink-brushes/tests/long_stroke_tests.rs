//! Strokes between 8,192 points and the limit of 16,384 have to be drawn from end to end.

use ink_brushes::{
    BrushDescriptor, BrushEngine, BrushKind, BrushRenderError, BrushRenderOutput, UnderlinePattern,
};
use ink_contracts::StrokePoint;

const MAX_POINTS: u16 = 16_384;

fn path(count: u16, at: impl Fn(f32) -> (f32, f32)) -> Vec<StrokePoint> {
    (0..count)
        .map(|i| {
            let (x, y) = at(f32::from(i));
            StrokePoint {
                x,
                y,
                width: 1.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 4_167,
            }
        })
        .collect()
}

/// Points on a circle of `radius`, `spacing` apart.
fn arc(count: u16, radius: f32, spacing: f32) -> Vec<StrokePoint> {
    path(count, |i| {
        let angle = i * spacing / radius;
        (300.0 + radius * angle.cos(), 300.0 + radius * angle.sin())
    })
}

fn pens() -> [BrushDescriptor; 3] {
    [
        (BrushKind::Ballpoint, 1.0),
        (BrushKind::Fountain, 1.5),
        (BrushKind::Highlighter, 12.0),
    ]
    .map(|(kind, width)| {
        let mut desc = BrushDescriptor::preset(kind);
        desc.base_width_pt = width;
        desc
    })
}

fn assert_complete(name: &str, desc: &BrushDescriptor, points: &[StrokePoint]) {
    let mut engine = BrushEngine::new();
    let output = engine.render_stroke(desc, points, 1);
    let Ok(BrushRenderOutput::Ribbon { vertices, .. }) = output else {
        panic!("{name}: {output:?}");
    };
    let length: f32 = points
        .windows(2)
        .map(|p| (p[1].x - p[0].x).hypot(p[1].y - p[0].y))
        .sum();
    let drawn = vertices.iter().map(|v| v.arc_length).fold(0.0, f32::max);
    assert!(
        drawn > 0.998 * length,
        "{name}: {drawn} pt of {length} pt drawn"
    );
    let last = points[points.len() - 1];
    let near = vertices
        .iter()
        .map(|v| (v.pos[0] - last.x).hypot(v.pos[1] - last.y))
        .fold(f32::INFINITY, f32::min);
    assert!(near < desc.base_width_pt, "{name}: ends {near} pt early");
}

#[test]
fn an_arc_of_8200_points_is_drawn() {
    assert_complete("arc", &pens()[0], &arc(8_200, 200.0, 1.1));
}

#[test]
fn every_length_up_to_the_point_limit_is_drawn() {
    for desc in pens() {
        for count in [
            8_191, 8_192, 8_193, 9_000, 10_000, 12_345, 16_383, MAX_POINTS,
        ] {
            // Spacing just above a power of two splits every span once more than needed.
            for spacing in [0.4, 1.02, 1.1, 2.05, 4.9] {
                let name = format!("{:?}, {count} points, {spacing} pt apart", desc.kind);
                assert_complete(&name, &desc, &arc(count, 200.0, spacing));
            }
        }
        // Bends tight enough to be split for their curvature, whatever the segment length.
        for count in [8_300, 10_000, 13_000, MAX_POINTS] {
            let loops = path(count, |i| {
                let angle = 0.6 * i;
                (0.05 * i + 9.0 * angle.cos(), 40.0 + 9.0 * angle.sin())
            });
            let name = format!("{:?}, {count} points in tight loops", desc.kind);
            assert_complete(&name, &desc, &loops);
        }
    }
}

#[test]
fn a_stroke_beyond_the_point_limit_is_refused_at_once() {
    let mut engine = BrushEngine::with_capacities(40_000, 200_000, 600_000, 64);
    let points = arc(20_000, 200.0, 1.1);
    for desc in pens() {
        assert_eq!(
            engine.render_stroke(&desc, &points, 1).err(),
            Some(BrushRenderError::BufferTooSmall),
            "{:?}",
            desc.kind
        );
    }
}

#[test]
fn a_crowded_dotted_line_gets_simpler_dots_and_not_fewer() {
    let mut desc = BrushDescriptor::preset(BrushKind::Ballpoint);
    desc.underline_pattern = UnderlinePattern::Dotted;
    desc.base_width_pt = 2.0;
    let mut engine = BrushEngine::new();
    let mut dots = |length: u16| {
        let line = path(length / 100 + 1, |i| (100.0 * i, 10.0));
        match engine.render_stroke(&desc, &line, 1) {
            Ok(BrushRenderOutput::Ribbon {
                vertices, indices, ..
            }) => {
                assert!(vertices.len() <= 65_536 && indices.len() <= 196_608);
                Ok(vertices.iter().filter(|v| v.edge_dist == 0.0).count())
            }
            Ok(other) => panic!("{other:?}"),
            Err(error) => Err(error),
        }
    };
    let per_pt = dots(10_000).expect("room for round dots") as f64 / 10_000.0;
    let many = dots(50_000).expect("room for simpler dots") as f64;
    assert!((many / (50_000.0 * per_pt) - 1.0).abs() < 0.001, "{many}");
}
