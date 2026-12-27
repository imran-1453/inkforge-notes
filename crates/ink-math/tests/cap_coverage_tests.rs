//! Round caps must meet the ribbon exactly: no hole between them, and no area drawn twice, which
//! would show as a darker patch in translucent ink.

use std::collections::HashMap;

use ink_math::{RibbonTessellator, StrokePoint};

type Triangle = [[f32; 2]; 3];

/// Probes per side of the square around a cap: at least one per pixel at 16x zoom.
const PROBES: usize = 180;

fn stroke(points: &[(f32, f32, f32)]) -> Vec<StrokePoint> {
    points
        .iter()
        .map(|&(x, y, width)| StrokePoint {
            x,
            y,
            width,
            force: 0.5,
            tilt_packed: 0,
            dt_micros: 4_167,
        })
        .collect()
}

struct Shape {
    triangles: Vec<Triangle>,
    /// Closed outlines from the same edges: what the mesh is supposed to fill.
    rings: Vec<Vec<[f64; 2]>>,
}

fn tessellate(points: &[StrokePoint]) -> Shape {
    let mut tess = RibbonTessellator::default();
    let (mut verts, mut indices) = (Vec::new(), Vec::new());
    tess.tessellate_ribbon(points, 0xFF00_0000, 0, &mut verts, &mut indices, None);
    let mut rings = Vec::new();
    tess.build_closed_outline_polygon(points, &mut rings, None);
    Shape {
        triangles: indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| t.map(|i| verts[i as usize].pos))
            .collect(),
        rings,
    }
}

fn cross(a: [f64; 2], b: [f64; 2], p: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
}

fn times_covered(triangles: &[&Triangle], p: [f64; 2]) -> usize {
    triangles
        .iter()
        .filter(|tri| {
            let [a, b, c] = tri.map(|v| v.map(f64::from));
            cross(a, b, p) > 0.0 && cross(b, c, p) > 0.0 && cross(c, a, p) > 0.0
        })
        .count()
}

fn inside_ring(ring: &[[f64; 2]], p: [f64; 2]) -> bool {
    let mut inside = false;
    for (i, a) in ring.iter().enumerate() {
        let b = ring[(i + 1) % ring.len()];
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
    }
    inside
}

fn distance_to_segment(a: [f64; 2], b: [f64; 2], p: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len_sq = (dx * dx + dy * dy).max(1e-18);
    let along = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len_sq).clamp(0.0, 1.0);
    (p[0] - a[0] - along * dx).hypot(p[1] - a[1] - along * dy)
}

fn distance_to_rings(rings: &[Vec<[f64; 2]>], p: [f64; 2]) -> f64 {
    let mut best = f64::INFINITY;
    for ring in rings {
        for (i, &a) in ring.iter().enumerate() {
            best = best.min(distance_to_segment(a, ring[(i + 1) % ring.len()], p));
        }
    }
    best
}

#[derive(Debug, Default)]
struct Probe {
    holes: usize,
    doubled: usize,
    spilled: usize,
    deepest_hole: f64,
}

/// Probes a square around `centre`. Arcs of mesh and outline may use different facet counts, so
/// disagreements closer to the outline than one facet's sagitta are ignored.
fn probe(shape: &Shape, centre: [f64; 2], radius: f64) -> Probe {
    let reach = radius * 1.4;
    let near: Vec<&Triangle> = shape
        .triangles
        .iter()
        .filter(|tri| {
            (0..2).all(|axis| {
                let v = tri.map(|p| f64::from(p[axis]));
                v.iter().any(|&c| c > centre[axis] - reach)
                    && v.iter().any(|&c| c < centre[axis] + reach)
            })
        })
        .collect();
    let facet = 0.05 * radius;
    let step = 2.0 * reach / PROBES as f64;
    let mut found = Probe::default();
    for iy in 0..PROBES {
        for ix in 0..PROBES {
            // The odd offset keeps probes off axis-aligned triangle edges.
            let p = [
                centre[0] - reach + (ix as f64 + 0.371) * step,
                centre[1] - reach + (iy as f64 + 0.613) * step,
            ];
            let covered = times_covered(&near, p);
            let expected = shape.rings.iter().any(|ring| inside_ring(ring, p));
            if covered == usize::from(expected) {
                continue;
            }
            let depth = distance_to_rings(&shape.rings, p);
            if covered > 1 {
                found.doubled += 1;
            } else if depth > facet {
                if expected {
                    found.holes += 1;
                    found.deepest_hole = found.deepest_hole.max(depth);
                } else {
                    found.spilled += 1;
                }
            }
        }
    }
    found
}

/// Directed triangle edges without a matching opposite edge, joined into closed loops.
fn boundary_loops(triangles: &[Triangle]) -> usize {
    let key = |p: [f32; 2]| p.map(f32::to_bits);
    let mut open: HashMap<([u32; 2], [u32; 2]), i32> = HashMap::new();
    for tri in triangles {
        for i in 0..3 {
            let (a, b) = (key(tri[i]), key(tri[(i + 1) % 3]));
            if let Some(count) = open.get_mut(&(b, a)).filter(|c| **c > 0) {
                *count -= 1;
            } else {
                *open.entry((a, b)).or_default() += 1;
            }
        }
    }
    let mut next: HashMap<[u32; 2], Vec<[u32; 2]>> = HashMap::new();
    for ((a, b), count) in open {
        for _ in 0..count {
            next.entry(a).or_default().push(b);
        }
    }
    let mut loops = 0;
    while let Some(&start) = next.keys().next() {
        let mut at = start;
        while let Some(targets) = next.get_mut(&at) {
            let to = targets.pop().expect("no empty entries");
            if targets.is_empty() {
                next.remove(&at);
            }
            at = to;
        }
        assert_eq!(at, start, "boundary must close");
        loops += 1;
    }
    loops
}

/// Both ends of each stroke, for widths that grow, shrink or stay the same.
fn tapered_strokes() -> Vec<(&'static str, Vec<StrokePoint>)> {
    vec![
        ("constant", stroke(&[(10.0, 10.0, 6.0), (40.0, 10.0, 6.0)])),
        ("grows", stroke(&[(10.0, 10.0, 2.0), (20.0, 14.0, 8.0)])),
        ("shrinks", stroke(&[(10.0, 10.0, 8.0), (20.0, 14.0, 2.0)])),
        // Steeper than the 0.5 slope limit of the outline.
        ("grows fast", stroke(&[(10.0, 10.0, 1.0), (14.0, 9.0, 9.0)])),
        (
            "shrinks fast",
            stroke(&[(10.0, 10.0, 9.0), (14.0, 9.0, 1.0)]),
        ),
        (
            "fountain pen: grows, then lifts off",
            stroke(&[
                (10.0, 10.0, 1.1),
                (13.0, 11.0, 2.4),
                (18.0, 14.0, 4.6),
                (26.0, 17.0, 5.2),
                (33.0, 16.0, 3.4),
                (37.0, 13.5, 1.4),
            ]),
        ),
        (
            "barely moves",
            stroke(&[(10.0, 10.0, 3.0), (10.4, 10.1, 3.2), (10.9, 10.3, 3.6)]),
        ),
    ]
}

#[test]
fn round_caps_close_without_holes_or_double_coverage() {
    let mut failures = Vec::new();
    for (name, points) in tapered_strokes() {
        let shape = tessellate(&points);
        assert_eq!(shape.rings.len(), 1, "{name}");
        for (end, point) in [("start", &points[0]), ("end", &points[points.len() - 1])] {
            let centre = [f64::from(point.x), f64::from(point.y)];
            let found = probe(&shape, centre, 0.5 * f64::from(point.width));
            if found.holes + found.doubled + found.spilled > 0 {
                failures.push(format!("{name}, {end}: {found:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn capped_ribbon_is_one_watertight_surface() {
    for (name, points) in tapered_strokes() {
        let shape = tessellate(&points);
        assert_eq!(boundary_loops(&shape.triangles), 1, "{name}");
    }
}

#[test]
fn caps_at_sharp_turns_leave_no_hole() {
    // Joint caps overlap their neighbour by design, so only holes count here.
    for (name, widths) in [
        ("constant", [5.0, 5.0, 5.0, 5.0]),
        ("widest at the first corner", [2.0, 7.0, 3.0, 6.0]),
        ("narrowest at the first corner", [7.0, 2.0, 6.0, 1.5]),
    ] {
        let points = stroke(&[
            (10.0, 10.0, widths[0]),
            (26.0, 13.0, widths[1]),
            (14.0, 22.0, widths[2]),
            (30.0, 27.0, widths[3]),
        ]);
        let shape = tessellate(&points);
        assert!(shape.rings.len() >= 2, "{name}: corners must split");
        for p in &points {
            let centre = [f64::from(p.x), f64::from(p.y)];
            let found = probe(&shape, centre, 0.5 * f64::from(p.width));
            assert_eq!(found.holes, 0, "{name} at {centre:?}: {found:?}");
        }
    }
}
