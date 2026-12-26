//! Cuts eraser regions out of finished stroke meshes.
//!
//! Working on the rendered triangles keeps the exact brush look (pressure, pencil grain, dashes)
//! on both sides of a cut and is cheap enough to run on every pointer move.
use egui::{
    epaint::{Vertex, WHITE_UV},
    Color32, Mesh, Pos2, Rect, Vec2,
};
use ink_contracts::StrokePoint;

/// Distances below this many page points count as touching, not overlapping.
const EDGE_EPS: f32 = 1e-4;
/// Overlaps smaller than this area leave a triangle untouched.
const MIN_CUT_AREA: f32 = 1e-4;

/// A convex counter-clockwise polygon in page coordinates.
#[derive(Debug, Clone)]
pub struct ConvexRing {
    points: Vec<Pos2>,
    bounds: Rect,
}

impl ConvexRing {
    /// Returns `None` when the ring has no area.
    #[must_use]
    pub fn new(points: &[[f32; 2]]) -> Option<Self> {
        let mut points: Vec<Pos2> = points.iter().copied().map(Pos2::from).collect();
        points.dedup_by(|a, b| a.distance(*b) < EDGE_EPS);
        while points.len() > 1 && points[0].distance(points[points.len() - 1]) < EDGE_EPS {
            points.pop();
        }
        let area = area(&points);
        if points.len() < 3 || !area.is_finite() || area.abs() < MIN_CUT_AREA {
            return None;
        }
        if area < 0. {
            points.reverse();
        }
        let bounds = Rect::from_points(&points);
        Some(Self { points, bounds })
    }

    fn edges(&self) -> impl Iterator<Item = (Pos2, Pos2)> + '_ {
        edges(&self.points)
    }

    // Separating axis test: two convex shapes are disjoint if an edge of either one separates them.
    fn overlaps(&self, tri: [Pos2; 3]) -> bool {
        if !self.bounds.intersects(Rect::from_points(&tri)) {
            return false;
        }
        let turn = area(&tri).signum();
        !self
            .edges()
            .any(|e| tri.iter().all(|&p| side(e, p) <= EDGE_EPS))
            && !edges(&tri).any(|e| self.points.iter().all(|&p| side(e, p) * turn <= EDGE_EPS))
    }
}

fn edges(points: &[Pos2]) -> impl Iterator<Item = (Pos2, Pos2)> + '_ {
    points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
}

/// Signed distance of `p` from the line through `a` and `b`, positive on the left.
fn side((from, to): (Pos2, Pos2), p: Pos2) -> f32 {
    let along = to - from;
    cross(along, p - from) / along.length().max(f32::MIN_POSITIVE)
}

fn cross(a: Vec2, b: Vec2) -> f32 {
    a.x * b.y - a.y * b.x
}

fn area(points: &[Pos2]) -> f32 {
    let Some(&origin) = points.first() else {
        return 0.;
    };
    points
        .windows(2)
        .map(|w| cross(w[0] - origin, w[1] - origin) * 0.5)
        .sum()
}

fn mix(from: Vertex, to: Vertex, t: f32) -> Vertex {
    let (start, end) = (from.color.to_array(), to.color.to_array());
    let channel = |i: usize| {
        let (a, b) = (f32::from(start[i]), f32::from(end[i]));
        (a + (b - a) * t).round() as u8
    };
    Vertex {
        pos: from.pos + (to.pos - from.pos) * t,
        uv: WHITE_UV,
        color: Color32::from_rgba_premultiplied(channel(0), channel(1), channel(2), channel(3)),
    }
}

/// Splits a convex polygon by a line into its left (inside) and right (outside) parts.
fn split(poly: &[Vertex], edge: (Pos2, Pos2)) -> (Vec<Vertex>, Vec<Vertex>) {
    let (mut inside, mut outside) = (Vec::new(), Vec::new());
    for (i, &a) in poly.iter().enumerate() {
        let b = poly[(i + 1) % poly.len()];
        let (da, db) = (side(edge, a.pos), side(edge, b.pos));
        if da >= 0. {
            inside.push(a);
        }
        if da <= 0. {
            outside.push(a);
        }
        if da * db < 0. {
            let cut = mix(a, b, da / (da - db));
            inside.push(cut);
            outside.push(cut);
        }
    }
    (inside, outside)
}

/// Returns the parts of `tri` outside `ring`, or `None` if the overlap is negligible.
fn cut_triangle(tri: [Vertex; 3], ring: &ConvexRing) -> Option<Vec<Vec<Vertex>>> {
    let mut rest = tri.to_vec();
    let mut kept = Vec::new();
    for edge in ring.edges() {
        if rest.iter().all(|v| side(edge, v.pos) >= -EDGE_EPS) {
            continue;
        }
        let (inside, outside) = split(&rest, edge);
        kept.push(outside);
        rest = inside;
        if rest.len() < 3 {
            return None;
        }
    }
    let removed: Vec<Pos2> = rest.iter().map(|v| v.pos).collect();
    (area(&removed).abs() >= MIN_CUT_AREA).then_some(kept)
}

/// Removes `region` from `mesh`. Returns `None` when no ink lies inside the region.
#[must_use]
pub fn subtract(mesh: &Mesh, region: &[ConvexRing]) -> Option<Mesh> {
    let bounds = region
        .iter()
        .fold(Rect::NOTHING, |all, ring| all.union(ring.bounds));
    // Most triangles are nowhere near the eraser. Set them aside before copying anything.
    let (mut triangles, far): (Vec<[u32; 3]>, Vec<[u32; 3]>) =
        mesh.indices.as_chunks::<3>().0.iter().partition(|tri| {
            let [a, b, c] = tri.map(|i| mesh.vertices[i as usize].pos);
            let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
            lo.x <= bounds.max.x
                && hi.x >= bounds.min.x
                && lo.y <= bounds.max.y
                && hi.y >= bounds.min.y
        });
    if triangles.is_empty() {
        return None;
    }
    let mut vertices = mesh.vertices.clone();
    let mut changed = false;
    for ring in region {
        let mut next = Vec::with_capacity(triangles.len());
        for tri in triangles {
            let corners = tri.map(|i| vertices[i as usize]);
            let pieces = ring
                .overlaps(corners.map(|v| v.pos))
                .then(|| cut_triangle(corners, ring))
                .flatten();
            let Some(pieces) = pieces else {
                next.push(tri);
                continue;
            };
            changed = true;
            for piece in pieces {
                let outline: Vec<Pos2> = piece.iter().map(|v| v.pos).collect();
                if area(&outline).abs() < MIN_CUT_AREA {
                    continue;
                }
                let base = vertices.len() as u32;
                let count = piece.len() as u32;
                vertices.extend(piece);
                next.extend((1..count - 1).map(|i| [base, base + i, base + i + 1]));
            }
        }
        triangles = next;
    }
    changed.then(|| {
        triangles.extend(far);
        compact(&vertices, &triangles)
    })
}

/// Draws a polyline with round joins in which no two triangles overlap, so translucent ink keeps
/// one even tone in the corners.
#[must_use]
pub fn flat_polyline(points: &[Pos2], width: f32, color: Color32) -> Mesh {
    let radius = width * 0.5;
    let bars = points.windows(2).filter_map(|w| {
        let normal = (w[1] - w[0]).normalized().rot90() * radius;
        ConvexRing::new(
            &[w[0] - normal, w[1] - normal, w[1] + normal, w[0] + normal].map(Into::into),
        )
    });
    let joints = points.iter().filter_map(|&p| {
        let circle: Vec<[f32; 2]> = (0..24)
            .map(|i| (p + Vec2::angled(i as f32 * std::f32::consts::TAU / 24.) * radius).into())
            .collect();
        ConvexRing::new(&circle)
    });
    let mut drawn: Vec<ConvexRing> = Vec::new();
    let mut out = Mesh::default();
    for ring in bars.chain(joints) {
        let mut part = Mesh::default();
        for &p in &ring.points {
            part.colored_vertex(p, color);
        }
        for i in 2..ring.points.len() as u32 {
            part.add_triangle(0, i - 1, i);
        }
        out.append(subtract(&part, &drawn).unwrap_or(part));
        drawn.push(ring);
    }
    out
}

/// Builds a mesh holding only the vertices that `triangles` still use.
fn compact(vertices: &[Vertex], triangles: &[[u32; 3]]) -> Mesh {
    let mut remap = vec![u32::MAX; vertices.len()];
    let mut out = Mesh::default();
    for &old in triangles.iter().flatten() {
        let slot = &mut remap[old as usize];
        if *slot == u32::MAX {
            *slot = out.vertices.len() as u32;
            out.vertices.push(vertices[old as usize]);
        }
        out.indices.push(*slot);
    }
    out
}

/// Total ink area of a mesh, counting overlapping triangles separately.
#[must_use]
pub fn ink_area(mesh: &Mesh) -> f32 {
    mesh.indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|tri| area(&tri.map(|i| mesh.vertices[i as usize].pos)).abs())
        .sum()
}

/// Gives every triangle to the closest of several centerline pieces.
#[must_use]
pub fn partition(mesh: &Mesh, pieces: &[Vec<StrokePoint>]) -> Vec<Mesh> {
    let at = |s: &StrokePoint| egui::pos2(s.x, s.y);
    let bounds: Vec<Rect> = pieces
        .iter()
        .map(|piece| Rect::from_points(&piece.iter().map(at).collect::<Vec<_>>()))
        .collect();
    let mut owned = vec![Vec::new(); pieces.len()];
    for &tri in mesh.indices.as_chunks::<3>().0 {
        let sum = tri.iter().fold(Vec2::ZERO, |sum, &i| {
            sum + mesh.vertices[i as usize].pos.to_vec2()
        });
        let center = (sum / 3.).to_pos2();
        let mut nearest = (f32::INFINITY, 0);
        for (i, piece) in pieces.iter().enumerate() {
            // The box is never farther away than the piece inside it.
            if bounds[i].distance_sq_to_pos(center) >= nearest.0 {
                continue;
            }
            for w in piece
                .windows(2)
                .chain((piece.len() == 1).then_some(&piece[..]))
            {
                let from = at(&w[0]);
                let along = at(&w[w.len() - 1]) - from;
                let t = (center - from).dot(along) / along.length_sq().max(f32::MIN_POSITIVE);
                let distance = center.distance_sq(from + along * t.clamp(0., 1.));
                if distance < nearest.0 {
                    nearest = (distance, i);
                }
            }
        }
        if let Some(tris) = owned.get_mut(nearest.1) {
            tris.push(tri);
        }
    }
    owned
        .iter()
        .map(|tris| compact(&mesh.vertices, tris))
        .collect()
}

/// Decomposes a freehand loop into trapezoids using the even-odd rule, so self-crossing and
/// concave loops work.
#[must_use]
pub fn loop_region(path: &[[f32; 2]]) -> Vec<ConvexRing> {
    // Dense pointer input adds slabs without adding visible detail.
    let mut points: Vec<Pos2> = Vec::new();
    for &p in path {
        let p = Pos2::from(p);
        if points.last().is_none_or(|q| q.distance(p) >= 1.5) {
            points.push(p);
        }
    }
    let edges: Vec<_> = edges(&points)
        .filter(|(from, to)| (to.y - from.y).abs() > f32::EPSILON)
        .collect();
    let mut rows: Vec<f32> = points.iter().map(|p| p.y).collect();
    for (i, &(start, end)) in edges.iter().enumerate() {
        for &(other, other_end) in &edges[i + 1..] {
            let (along, across, gap) = (end - start, other_end - other, other - start);
            let denominator = cross(along, across);
            let t = cross(gap, across) / denominator;
            let u = cross(gap, along) / denominator;
            if (0. ..=1.).contains(&t) && (0. ..=1.).contains(&u) {
                rows.push(start.y + along.y * t);
            }
        }
    }
    rows.sort_by(f32::total_cmp);
    rows.dedup_by(|a, b| *a - *b < 1e-3);
    let mut region = Vec::new();
    for row in rows.windows(2) {
        let (top, bottom) = (row[0], row[1]);
        let middle = f32::midpoint(top, bottom);
        let mut spans: Vec<[f32; 2]> = edges
            .iter()
            .filter(|(a, b)| a.y.min(b.y) < middle && a.y.max(b.y) > middle)
            .map(|&(a, b)| [top, bottom].map(|y| a.x + (b.x - a.x) * ((y - a.y) / (b.y - a.y))))
            .collect();
        spans.sort_by(|a, b| (a[0] + a[1]).total_cmp(&(b[0] + b[1])));
        region.extend(spans.as_chunks::<2>().0.iter().filter_map(|[l, r]| {
            ConvexRing::new(&[[l[0], top], [r[0], top], [r[1], bottom], [l[1], bottom]])
        }));
    }
    region
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square_mesh(min: f32, max: f32) -> Mesh {
        let mut mesh = Mesh::default();
        mesh.add_colored_rect(
            Rect::from_min_max(egui::pos2(min, min), egui::pos2(max, max)),
            Color32::RED,
        );
        mesh
    }

    fn ring(points: &[[f32; 2]]) -> ConvexRing {
        ConvexRing::new(points).unwrap()
    }

    #[test]
    fn subtract_removes_exactly_the_overlap() {
        let mesh = square_mesh(0., 10.);
        // Clockwise input is accepted.
        let hole = ring(&[[3., 3.], [3., 7.], [7., 7.], [7., 3.]]);
        let cut = subtract(&mesh, std::slice::from_ref(&hole)).unwrap();
        assert!(cut.is_valid());
        assert!((ink_area(&cut) - 84.).abs() < 1e-2);
        assert!(cut.vertices.iter().all(|v| v.color == Color32::RED));
        assert!(subtract(&cut, &[hole]).is_none(), "nothing left to erase");
        assert!(subtract(&mesh, &[ring(&[[20., 0.], [30., 0.], [30., 9.]])]).is_none());
        let all = ring(&[[-1., -1.], [11., -1.], [11., 11.], [-1., 11.]]);
        assert!(subtract(&mesh, &[all]).unwrap().is_empty());
    }

    #[test]
    fn flat_polyline_has_no_overlap() {
        let corners = [[0., 0.], [100., 0.], [100., 100.], [0., 100.], [0., 0.]];
        let mesh = flat_polyline(&corners.map(Pos2::from), 10., Color32::RED);
        assert!(mesh.is_valid());
        // Outer rounded square minus the inner square.
        let expected = 110_f32.powi(2) - (100. - std::f32::consts::PI * 25.) - 90_f32.powi(2);
        assert!((ink_area(&mesh) - expected).abs() < 2.);
    }

    #[test]
    fn loop_region_covers_concave_and_crossing_loops() {
        let erased = |path: &[[f32; 2]]| {
            let mesh = square_mesh(-50., 50.);
            1e4 - ink_area(&subtract(&mesh, &loop_region(path)).unwrap())
        };
        // An L shape: 20 x 20 minus one 10 x 10 quadrant.
        let l = [
            [0., 0.],
            [20., 0.],
            [20., 10.],
            [10., 10.],
            [10., 20.],
            [0., 20.],
        ];
        assert!((erased(&l) - 300.).abs() < 0.5);
        // A bow tie: two triangles of base 20 and height 10.
        let bow = [[0., 0.], [20., 0.], [0., 20.], [20., 20.]];
        assert!((erased(&bow) - 200.).abs() < 0.5);
        assert!(loop_region(&[[1., 1.]]).is_empty());
    }
}
