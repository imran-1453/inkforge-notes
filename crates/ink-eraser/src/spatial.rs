//! `rstar` R*-Tree spatial index for sub-millisecond hit-testing, erasing, and lasso selection.
//!
//! Owned by Dev A (Imran). See `docs/specs/02_brushes_geometry_and_sandbox.md` (`T-011`).

use std::collections::HashMap;

use ink_contracts::StrokePoint;
use rstar::{RTree, RTreeObject, AABB};

/// Maximum number of stroke points grouped into a single overlapping R*-Tree chunk AABB.
pub const STROKE_CHUNK_SIZE: usize = 48;

/// Maximum safe finite coordinate magnitude (`±1.0e15`) accepted by the R*-Tree index.
///
/// Bounding coordinates to `|c| <= 1.0e15` guarantees `(2 * c)^2 = 4.0e30 < f32::MAX`
/// and `lower + upper` never overflows to `∞`, preventing `NaN` panics inside `rstar`
/// node splits and `AABB::center()` calculations.
pub const MAX_SAFE_COORD_F32: f32 = 1.0e15;

/// Category of an indexed page entity stored inside [`PageSpatialIndex`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum EntityKind {
    /// Freehand ink handwriting stroke.
    Handwriting,
    /// Translucent highlighter stroke.
    Highlighter,
    /// Study masking tape strip.
    Tape,
    /// Structured text box frame.
    TextFrame,
    /// Embedded raster or vector image frame.
    Image,
}

/// Axis-aligned bounding entry stored in [`PageSpatialIndex`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct IndexedEntity {
    /// Stable entity identifier (stroke, tape, text frame, or image ID).
    pub id: u64,
    /// Owning page layer identifier.
    pub layer_id: u32,
    /// Sub-chunk index for long strokes partitioned into [`STROKE_CHUNK_SIZE`]-point chunks.
    pub chunk_index: u32,
    /// Semantic entity kind used by eraser and lasso filters.
    pub kind: EntityKind,
    /// Lower-left `(min_x, min_y)` corner of the axis-aligned bounding box in page points.
    pub min: [f32; 2],
    /// Upper-right `(max_x, max_y)` corner of the axis-aligned bounding box in page points.
    pub max: [f32; 2],
}

impl IndexedEntity {
    /// Constructs a normalized [`IndexedEntity`] from two arbitrary corners, returning `None`
    /// if any coordinate is `NaN`, infinite, or exceeds [`MAX_SAFE_COORD_F32`] in magnitude.
    #[must_use]
    pub fn try_new(
        id: u64,
        layer_id: u32,
        chunk_index: u32,
        kind: EntityKind,
        a: [f32; 2],
        b: [f32; 2],
    ) -> Option<Self> {
        let (min, max) = normalize_safe_corners(a, b)?;
        Some(Self {
            id,
            layer_id,
            chunk_index,
            kind,
            min,
            max,
        })
    }

    /// Constructs a normalized [`IndexedEntity`], substituting `0.0` for any non-finite
    /// coordinate, clamping finite coordinates to `[-MAX_SAFE_COORD_F32, MAX_SAFE_COORD_F32]`,
    /// and enforcing `min <= max` per axis.
    #[must_use]
    pub fn new(
        id: u64,
        layer_id: u32,
        chunk_index: u32,
        kind: EntityKind,
        min: [f32; 2],
        max: [f32; 2],
    ) -> Self {
        let (norm_min, norm_max) = sanitize_corners(min, max);
        Self {
            id,
            layer_id,
            chunk_index,
            kind,
            min: norm_min,
            max: norm_max,
        }
    }

    /// Returns `true` if all bounding-box coordinates are finite (`!is_nan && !is_infinite`).
    #[must_use]
    pub const fn is_finite(&self) -> bool {
        is_finite_point(self.min) && is_finite_point(self.max)
    }

    /// Returns a safe, finite, `min <= max` normalized copy, or `None` if any coordinate is
    /// non-finite or exceeds [`MAX_SAFE_COORD_F32`] in magnitude.
    fn into_normalized_finite(self) -> Option<Self> {
        let (min, max) = normalize_safe_corners(self.min, self.max)?;
        Some(Self { min, max, ..self })
    }
}

impl RTreeObject for IndexedEntity {
    type Envelope = AABB<[f32; 2]>;

    fn envelope(&self) -> Self::Envelope {
        let (min, max) = sanitize_corners(self.min, self.max);
        AABB::from_corners(min, max)
    }
}

/// Partitions a stroke's points into overlapping [`STROKE_CHUNK_SIZE`]-point chunk AABBs,
/// expanding each point's bounds by half its stroke width (`width * 0.5`) and skipping
/// non-finite or out-of-range points safely.
#[must_use]
pub fn index_stroke_chunks(
    id: u64,
    layer_id: u32,
    kind: EntityKind,
    points: &[StrokePoint],
) -> Vec<IndexedEntity> {
    if points.is_empty() {
        return Vec::new();
    }

    let stride = STROKE_CHUNK_SIZE.saturating_sub(1).max(1);
    let mut chunks = Vec::with_capacity(points.len().div_ceil(stride));

    let mut chunk_index = 0u32;
    let mut cur_min = [0.0_f32; 2];
    let mut cur_max = [0.0_f32; 2];
    let mut cur_count = 0usize;
    let mut last_pt_bounds: Option<([f32; 2], [f32; 2])> = None;

    for pt in points {
        if !(is_safe_coord(pt.x) && is_safe_coord(pt.y)) {
            continue;
        }
        let half_w = if pt.width.is_finite() && pt.width > 0.0 {
            pt.width * 0.5
        } else {
            0.0
        };
        let pt_min = [pt.x - half_w, pt.y - half_w];
        let pt_max = [pt.x + half_w, pt.y + half_w];
        if !(is_safe_point(pt_min) && is_safe_point(pt_max)) {
            continue;
        }

        if cur_count == STROKE_CHUNK_SIZE {
            chunks.push(IndexedEntity {
                id,
                layer_id,
                chunk_index,
                kind,
                min: cur_min,
                max: cur_max,
            });
            chunk_index = chunk_index.saturating_add(1);

            if let Some((prev_min, prev_max)) = last_pt_bounds {
                cur_min = min_point(prev_min, pt_min);
                cur_max = max_point(prev_max, pt_max);
                cur_count = 2;
            } else {
                cur_min = pt_min;
                cur_max = pt_max;
                cur_count = 1;
            }
        } else if cur_count == 0 {
            cur_min = pt_min;
            cur_max = pt_max;
            cur_count = 1;
        } else {
            cur_min = min_point(cur_min, pt_min);
            cur_max = max_point(cur_max, pt_max);
            cur_count += 1;
        }

        last_pt_bounds = Some((pt_min, pt_max));
    }

    if cur_count > 0 {
        chunks.push(IndexedEntity {
            id,
            layer_id,
            chunk_index,
            kind,
            min: cur_min,
            max: cur_max,
        });
    }

    chunks
}

/// Page-wide R*-Tree spatial index backed by `rstar::RTree<IndexedEntity>` with an
/// `id -> chunks` secondary index for `O(chunks)` removal and union-AABB lookup.
#[derive(Clone, Debug, Default)]
pub struct PageSpatialIndex {
    tree: RTree<IndexedEntity>,
    by_id: HashMap<u64, Vec<IndexedEntity>>,
}

impl PageSpatialIndex {
    /// Creates an empty spatial index.
    #[must_use]
    pub fn new() -> Self {
        Self {
            tree: RTree::new(),
            by_id: HashMap::new(),
        }
    }

    /// Bulk-loads finite, safe-range, normalized entities into an STR-packed R*-Tree.
    #[must_use]
    pub fn bulk_load(items: Vec<IndexedEntity>) -> Self {
        let valid: Vec<IndexedEntity> = items
            .into_iter()
            .filter_map(IndexedEntity::into_normalized_finite)
            .collect();
        let mut by_id: HashMap<u64, Vec<IndexedEntity>> = HashMap::with_capacity(valid.len());
        for entity in &valid {
            by_id.entry(entity.id).or_default().push(*entity);
        }
        Self {
            tree: RTree::bulk_load(valid),
            by_id,
        }
    }

    /// Returns the total number of indexed entries (including stroke chunks).
    #[must_use]
    pub fn len(&self) -> usize {
        self.tree.size()
    }

    /// Returns `true` if the spatial index contains no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tree.size() == 0
    }

    /// Removes all entries from the spatial index.
    pub fn clear(&mut self) {
        self.tree = RTree::new();
        self.by_id.clear();
    }

    /// Inserts a safe, finite entity after normalizing `min <= max`.
    /// Non-finite or out-of-range (`|c| > MAX_SAFE_COORD_F32`) items are ignored.
    pub fn insert(&mut self, item: IndexedEntity) {
        if let Some(normalized) = item.into_normalized_finite() {
            self.tree.insert(normalized);
            self.by_id
                .entry(normalized.id)
                .or_default()
                .push(normalized);
        }
    }

    /// Removes a specific entity entry from the spatial index, returning `true` if found.
    pub fn remove(&mut self, item: &IndexedEntity) -> bool {
        let Some(normalized) = item.into_normalized_finite() else {
            return false;
        };
        if self.tree.remove(&normalized).is_some() {
            if let Some(entries) = self.by_id.get_mut(&normalized.id) {
                if let Some(pos) = entries.iter().position(|entry| *entry == normalized) {
                    entries.swap_remove(pos);
                }
                if entries.is_empty() {
                    self.by_id.remove(&normalized.id);
                }
            }
            return true;
        }
        false
    }

    /// Removes all entries (including every chunk) belonging to `id` in `O(chunks * log N)`
    /// time and returns them.
    pub fn remove_by_id(&mut self, id: u64) -> Vec<IndexedEntity> {
        let Some(entries) = self.by_id.remove(&id) else {
            return Vec::new();
        };
        let mut removed = Vec::with_capacity(entries.len());
        for entity in entries {
            if let Some(found) = self.tree.remove(&entity) {
                removed.push(found);
            }
        }
        removed
    }

    /// Atomically removes all [`EntityKind::Handwriting`] and [`EntityKind::Highlighter`]
    /// entries on `layer_id` (plus [`EntityKind::Tape`] when `include_tapes` is `true`),
    /// leaving other layers, [`EntityKind::TextFrame`], and [`EntityKind::Image`] untouched.
    pub fn remove_layer_entities(
        &mut self,
        layer_id: u32,
        include_tapes: bool,
    ) -> Vec<IndexedEntity> {
        let should_remove = |entity: &IndexedEntity| -> bool {
            if entity.layer_id != layer_id {
                return false;
            }
            match entity.kind {
                EntityKind::Handwriting | EntityKind::Highlighter => true,
                EntityKind::Tape => include_tapes,
                EntityKind::TextFrame | EntityKind::Image => false,
            }
        };

        let mut to_remove = Vec::new();
        self.by_id.retain(|_, entries| {
            entries.retain(|entity| {
                if should_remove(entity) {
                    to_remove.push(*entity);
                    false
                } else {
                    true
                }
            });
            !entries.is_empty()
        });

        if to_remove.is_empty() {
            return to_remove;
        }

        // Rebuild via STR bulk_load when clearing a large fraction of the page so the
        // R*-Tree stays tightly packed and avoids expensive repeated reinsertions.
        if to_remove.len().saturating_mul(8) >= self.tree.size() {
            let kept: Vec<IndexedEntity> = self
                .by_id
                .values()
                .flat_map(|entries| entries.iter().copied())
                .collect();
            self.tree = RTree::bulk_load(kept);
            return to_remove;
        }

        let mut removed = Vec::with_capacity(to_remove.len());
        for entity in to_remove {
            if let Some(found) = self.tree.remove(&entity) {
                removed.push(found);
            }
        }
        removed
    }

    /// Queries all entities whose AABB intersects the rectangle defined by `min` and `max`.
    #[must_use]
    pub fn query_aabb(&self, min: [f32; 2], max: [f32; 2]) -> Vec<IndexedEntity> {
        let mut out = Vec::new();
        self.query_aabb_into(min, max, &mut out);
        out
    }

    /// Queries all entities intersecting the `[min, max]` AABB into a reusable output buffer.
    pub fn query_aabb_into(&self, min: [f32; 2], max: [f32; 2], out: &mut Vec<IndexedEntity>) {
        out.clear();
        if !(is_finite_point(min) && is_finite_point(max)) {
            return;
        }
        let (lo, hi) = sanitize_corners(min, max);
        let query = AABB::from_corners(lo, hi);
        out.extend(self.tree.locate_in_envelope_intersecting(&query).copied());
    }

    /// Queries all entities within Euclidean distance `<= radius_pt` of segment `p0 -> p1`.
    #[must_use]
    pub fn query_capsule(&self, p0: [f32; 2], p1: [f32; 2], radius_pt: f32) -> Vec<IndexedEntity> {
        let mut out = Vec::new();
        self.query_capsule_into(p0, p1, radius_pt, &mut out);
        out
    }

    /// Queries all entities within Euclidean distance `<= radius_pt` of segment `p0 -> p1`
    /// into a reusable output buffer.
    ///
    /// Performs a broad-phase expanded AABB lookup in the R*-Tree followed by an exact
    /// 2D segment-to-AABB Euclidean distance check so diagonal capsules reject corner
    /// false positives.
    pub fn query_capsule_into(
        &self,
        p0: [f32; 2],
        p1: [f32; 2],
        radius_pt: f32,
        out: &mut Vec<IndexedEntity>,
    ) {
        out.clear();
        if !(is_finite_point(p0)
            && is_finite_point(p1)
            && radius_pt.is_finite()
            && radius_pt >= 0.0)
        {
            return;
        }

        let [x0, y0] = p0;
        let [x1, y1] = p1;
        let lo = [
            (x0.min(x1) - radius_pt).clamp(-MAX_SAFE_COORD_F32, MAX_SAFE_COORD_F32),
            (y0.min(y1) - radius_pt).clamp(-MAX_SAFE_COORD_F32, MAX_SAFE_COORD_F32),
        ];
        let hi = [
            (x0.max(x1) + radius_pt).clamp(-MAX_SAFE_COORD_F32, MAX_SAFE_COORD_F32),
            (y0.max(y1) + radius_pt).clamp(-MAX_SAFE_COORD_F32, MAX_SAFE_COORD_F32),
        ];

        let query = AABB::from_corners(lo, hi);
        let p0_f64 = [f64::from(x0), f64::from(y0)];
        let p1_f64 = [f64::from(x1), f64::from(y1)];
        let r_f64 = f64::from(radius_pt);
        let radius_sq = r_f64 * r_f64;

        for entity in self.tree.locate_in_envelope_intersecting(&query) {
            let [emin_x, emin_y] = entity.min;
            let [emax_x, emax_y] = entity.max;
            let bmin = [f64::from(emin_x), f64::from(emin_y)];
            let bmax = [f64::from(emax_x), f64::from(emax_y)];
            if capsule_intersects_aabb_f64(p0_f64, p1_f64, radius_sq, bmin, bmax) {
                out.push(*entity);
            }
        }
    }

    /// Returns the union AABB across all chunks belonging to `id` in `O(chunks)` time,
    /// or `None` if absent.
    #[must_use]
    pub fn stroke_aabb(&self, id: u64) -> Option<([f32; 2], [f32; 2])> {
        let entries = self.by_id.get(&id)?;
        let mut bounds: Option<([f32; 2], [f32; 2])> = None;
        for entity in entries {
            bounds = Some(match bounds {
                Some((cur_min, cur_max)) => (
                    min_point(cur_min, entity.min),
                    max_point(cur_max, entity.max),
                ),
                None => (entity.min, entity.max),
            });
        }
        bounds
    }

    /// Returns an iterator over all entries currently stored in the spatial index.
    pub fn iter(&self) -> impl Iterator<Item = &IndexedEntity> {
        self.tree.iter()
    }
}

#[inline]
const fn is_finite_point(pt: [f32; 2]) -> bool {
    let [x, y] = pt;
    x.is_finite() && y.is_finite()
}

#[inline]
const fn is_safe_coord(v: f32) -> bool {
    v.is_finite() && v.abs() <= MAX_SAFE_COORD_F32
}

#[inline]
const fn is_safe_point(pt: [f32; 2]) -> bool {
    let [x, y] = pt;
    is_safe_coord(x) && is_safe_coord(y)
}

#[inline]
const fn sanitize_coord(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(-MAX_SAFE_COORD_F32, MAX_SAFE_COORD_F32)
    } else {
        0.0
    }
}

#[inline]
fn normalize_safe_corners(a: [f32; 2], b: [f32; 2]) -> Option<([f32; 2], [f32; 2])> {
    if !(is_safe_point(a) && is_safe_point(b)) {
        return None;
    }
    let [ax, ay] = a;
    let [bx, by] = b;
    Some(([ax.min(bx), ay.min(by)], [ax.max(bx), ay.max(by)]))
}

#[inline]
fn sanitize_corners(a: [f32; 2], b: [f32; 2]) -> ([f32; 2], [f32; 2]) {
    let [ax, ay] = a;
    let [bx, by] = b;
    let sx0 = sanitize_coord(ax);
    let sy0 = sanitize_coord(ay);
    let sx1 = sanitize_coord(bx);
    let sy1 = sanitize_coord(by);
    ([sx0.min(sx1), sy0.min(sy1)], [sx0.max(sx1), sy0.max(sy1)])
}

#[inline]
fn min_point(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    let [ax, ay] = a;
    let [bx, by] = b;
    [ax.min(bx), ay.min(by)]
}

#[inline]
fn max_point(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    let [ax, ay] = a;
    let [bx, by] = b;
    [ax.max(bx), ay.max(by)]
}

/// Exact Kay-Kajiya slab intersection test between closed segment `p0 -> p1` and `[bmin, bmax]`.
#[inline]
fn segment_intersects_aabb_f64(p0: [f64; 2], p1: [f64; 2], bmin: [f64; 2], bmax: [f64; 2]) -> bool {
    let [x0, y0] = p0;
    let [x1, y1] = p1;
    let [min_x, min_y] = bmin;
    let [max_x, max_y] = bmax;

    let mut t_enter = 0.0_f64;
    let mut t_exit = 1.0_f64;

    let dx = x1 - x0;
    if dx == 0.0 {
        if x0 < min_x || x0 > max_x {
            return false;
        }
    } else {
        let t1 = (min_x - x0) / dx;
        let t2 = (max_x - x0) / dx;
        t_enter = t_enter.max(t1.min(t2));
        t_exit = t_exit.min(t1.max(t2));
        if t_enter > t_exit {
            return false;
        }
    }

    let dy = y1 - y0;
    if dy == 0.0 {
        if y0 < min_y || y0 > max_y {
            return false;
        }
    } else {
        let t1 = (min_y - y0) / dy;
        let t2 = (max_y - y0) / dy;
        t_enter = t_enter.max(t1.min(t2));
        t_exit = t_exit.min(t1.max(t2));
        if t_enter > t_exit {
            return false;
        }
    }

    t_enter <= t_exit
}

/// Squared Euclidean distance from point `pt` to axis-aligned box `[bmin, bmax]`.
#[inline]
fn point_to_aabb_dist_sq_f64(pt: [f64; 2], bmin: [f64; 2], bmax: [f64; 2]) -> f64 {
    let [px, py] = pt;
    let [min_x, min_y] = bmin;
    let [max_x, max_y] = bmax;

    let dx = if px < min_x {
        min_x - px
    } else if px > max_x {
        px - max_x
    } else {
        0.0
    };
    let dy = if py < min_y {
        min_y - py
    } else if py > max_y {
        py - max_y
    } else {
        0.0
    };

    dx * dx + dy * dy
}

/// Squared Euclidean distance from point `q` to closed segment `p0 -> p1`.
#[inline]
fn point_to_segment_dist_sq_f64(q: [f64; 2], p0: [f64; 2], p1: [f64; 2]) -> f64 {
    let [qx, qy] = q;
    let [x0, y0] = p0;
    let [x1, y1] = p1;

    let vx = x1 - x0;
    let vy = y1 - y0;
    let len_sq = vx * vx + vy * vy;
    let t = if len_sq > 0.0 {
        let proj = (qx - x0) * vx + (qy - y0) * vy;
        (proj / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let cx = x0 + t * vx;
    let cy = y0 + t * vy;
    let dx = qx - cx;
    let dy = qy - cy;
    dx * dx + dy * dy
}

/// Exact test for whether the minimum Euclidean distance between closed segment `p0 -> p1`
/// and axis-aligned box `[bmin, bmax]` is `<= sqrt(radius_sq)`.
///
/// For disjoint compact convex sets in 2D (segment and AABB), the minimum distance is
/// always attained at either a segment endpoint against the box or a box corner against
/// the segment.
#[inline]
fn capsule_intersects_aabb_f64(
    p0: [f64; 2],
    p1: [f64; 2],
    radius_sq: f64,
    bmin: [f64; 2],
    bmax: [f64; 2],
) -> bool {
    if segment_intersects_aabb_f64(p0, p1, bmin, bmax) {
        return true;
    }
    if radius_sq == 0.0 {
        return false;
    }
    if point_to_aabb_dist_sq_f64(p0, bmin, bmax) <= radius_sq
        || point_to_aabb_dist_sq_f64(p1, bmin, bmax) <= radius_sq
    {
        return true;
    }
    let [x0, y0] = p0;
    let [x1, y1] = p1;
    let dx = x1 - x0;
    let dy = y1 - y0;
    if dx * dx + dy * dy == 0.0 {
        return false;
    }
    let [min_x, min_y] = bmin;
    let [max_x, max_y] = bmax;
    point_to_segment_dist_sq_f64([min_x, min_y], p0, p1) <= radius_sq
        || point_to_segment_dist_sq_f64([max_x, min_y], p0, p1) <= radius_sq
        || point_to_segment_dist_sq_f64([min_x, max_y], p0, p1) <= radius_sq
        || point_to_segment_dist_sq_f64([max_x, max_y], p0, p1) <= radius_sq
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    fn make_point(x: f32, y: f32, width: f32) -> StrokePoint {
        StrokePoint {
            x,
            y,
            width,
            force: 0.5,
            tilt_packed: 0,
            dt_micros: 4_167,
        }
    }

    #[test]
    fn entity_try_new_new_and_nan_safety() {
        let e = IndexedEntity::try_new(1, 0, 0, EntityKind::Handwriting, [20.0, 30.0], [10.0, 5.0])
            .expect("finite corners should succeed");
        assert_eq!(e.min, [10.0, 5.0]);
        assert_eq!(e.max, [20.0, 30.0]);
        assert!(e.is_finite());

        assert!(IndexedEntity::try_new(
            1,
            0,
            0,
            EntityKind::Handwriting,
            [f32::NAN, 0.0],
            [1.0, 1.0],
        )
        .is_none());
        assert!(IndexedEntity::try_new(
            1,
            0,
            0,
            EntityKind::Handwriting,
            [0.0, 0.0],
            [f32::INFINITY, 1.0],
        )
        .is_none());
        assert!(IndexedEntity::try_new(
            1,
            0,
            0,
            EntityKind::Handwriting,
            [f32::MAX, 0.0],
            [1.0, 1.0],
        )
        .is_none());

        let sanitized = IndexedEntity::new(
            2,
            1,
            0,
            EntityKind::Tape,
            [f32::NAN, 10.0],
            [5.0, f32::NEG_INFINITY],
        );
        assert!(sanitized.is_finite());
        assert_eq!(sanitized.min, [0.0, 0.0]);
        assert_eq!(sanitized.max, [5.0, 10.0]);

        // Direct struct literal with NaN must never panic on envelope(), insert(), or bulk_load().
        let raw_nan = IndexedEntity {
            id: 99,
            layer_id: 0,
            chunk_index: 0,
            kind: EntityKind::Image,
            min: [f32::NAN, f32::INFINITY],
            max: [f32::NEG_INFINITY, f32::NAN],
        };
        assert!(!raw_nan.is_finite());
        let env = raw_nan.envelope();
        assert_eq!(env.lower(), [0.0, 0.0]);
        assert_eq!(env.upper(), [0.0, 0.0]);

        let mut idx = PageSpatialIndex::new();
        idx.insert(raw_nan);
        assert!(idx.is_empty());
        assert!(!idx.remove(&raw_nan));

        // Inverted corners passed directly to insert/remove are normalized consistently.
        let inverted = IndexedEntity {
            id: 77,
            layer_id: 2,
            chunk_index: 0,
            kind: EntityKind::TextFrame,
            min: [30.0, 40.0],
            max: [10.0, 20.0],
        };
        idx.insert(inverted);
        assert_eq!(idx.len(), 1);
        assert_eq!(idx.stroke_aabb(77), Some(([10.0, 20.0], [30.0, 40.0])));
        assert!(idx.remove(&inverted));
        assert!(idx.is_empty());
        assert!(idx.stroke_aabb(77).is_none());

        let bulk = PageSpatialIndex::bulk_load(vec![raw_nan, inverted]);
        assert_eq!(bulk.len(), 1);
        let stored = bulk.iter().next().expect("valid entity should be loaded");
        assert_eq!(stored.min, [10.0, 20.0]);
        assert_eq!(stored.max, [30.0, 40.0]);
    }

    #[test]
    fn extreme_f32_max_insertions_never_panic_in_rtree_splits() {
        // 16 raw struct literals at f32::MAX / 1e38 are safely rejected by insert/bulk_load.
        let mut raw_idx = PageSpatialIndex::new();
        let mut raw_items = Vec::with_capacity(16);
        for i in 0..16u64 {
            let extreme = IndexedEntity {
                id: i + 1,
                layer_id: 0,
                chunk_index: 0,
                kind: EntityKind::Handwriting,
                min: [f32::MAX * 0.5, -1.0e38],
                max: [f32::MAX, 1.0e38],
            };
            let env = extreme.envelope();
            assert_eq!(env.lower(), [MAX_SAFE_COORD_F32, -MAX_SAFE_COORD_F32]);
            assert_eq!(env.upper(), [MAX_SAFE_COORD_F32, MAX_SAFE_COORD_F32]);
            raw_idx.insert(extreme);
            raw_items.push(extreme);
        }
        assert!(raw_idx.is_empty());
        assert!(PageSpatialIndex::bulk_load(raw_items).is_empty());

        // 16 entities constructed via IndexedEntity::new with extreme coordinates near
        // ±f32::MAX / ±1e38 clamp to ±MAX_SAFE_COORD_F32 and trigger R*-Tree node splits
        // without overflowing AABB::center() or panicking.
        let mut clamped_idx = PageSpatialIndex::new();
        let mut clamped_items = Vec::with_capacity(16);
        for i in 0..16u64 {
            let anchor = ((i as f32) - 8.0) * 1.0e14;
            let entity = IndexedEntity::new(
                100 + i,
                0,
                0,
                EntityKind::Handwriting,
                [anchor, -f32::MAX],
                [f32::MAX, 1.0e38],
            );
            assert_eq!(entity.min, [anchor, -MAX_SAFE_COORD_F32]);
            assert_eq!(entity.max, [MAX_SAFE_COORD_F32, MAX_SAFE_COORD_F32]);
            clamped_idx.insert(entity);
            clamped_items.push(entity);
        }
        assert_eq!(clamped_idx.len(), 16);
        assert_eq!(
            clamped_idx
                .query_aabb([-f32::MAX, -f32::MAX], [f32::MAX, f32::MAX])
                .len(),
            16
        );

        let bulk_clamped = PageSpatialIndex::bulk_load(clamped_items);
        assert_eq!(bulk_clamped.len(), 16);
    }

    #[test]
    fn five_entity_kinds_aabb_and_diagonal_capsule_filtering() {
        let items = vec![
            IndexedEntity::new(1, 0, 0, EntityKind::Handwriting, [46.0, 53.0], [48.0, 55.0]),
            IndexedEntity::new(2, 0, 0, EntityKind::Highlighter, [0.0, 90.0], [10.0, 100.0]),
            IndexedEntity::new(3, 0, 0, EntityKind::Tape, [90.0, 0.0], [100.0, 10.0]),
            IndexedEntity::new(4, 0, 0, EntityKind::TextFrame, [15.0, 15.0], [25.0, 25.0]),
            IndexedEntity::new(5, 0, 0, EntityKind::Image, [200.0, 200.0], [220.0, 220.0]),
        ];
        let sentinel = items[0];
        let index = PageSpatialIndex::bulk_load(items);
        assert_eq!(index.len(), 5);

        // Expanded AABB for diagonal (0,0)->(100,100) with r=5 covers ids 1, 2, 3, 4.
        let aabb_hits = index.query_aabb([-5.0, -5.0], [105.0, 105.0]);
        assert_eq!(aabb_hits.len(), 4);

        // Inverted query corners also normalize cleanly.
        let aabb_inv = index.query_aabb([105.0, 105.0], [-5.0, -5.0]);
        assert_eq!(aabb_inv.len(), 4);

        // Exact capsule filter must reject corner false positives (ids 2 and 3)
        // and keep id 1 (distance sqrt(12.5) ~= 3.535 <= 5.0) and id 4 (intersects diagonal, dist 0).
        let cap_hits = index.query_capsule([0.0, 0.0], [100.0, 100.0], 5.0);
        let mut cap_ids: Vec<u64> = cap_hits.iter().map(|e| e.id).collect();
        cap_ids.sort_unstable();
        assert_eq!(cap_ids, vec![1, 4]);

        // Degenerate point capsule (p0 == p1) acts as exact circle query.
        let circle_hits = index.query_capsule([210.0, 210.0], [210.0, 210.0], 2.0);
        assert_eq!(circle_hits.len(), 1);
        assert_eq!(circle_hits[0].id, 5);
        assert_eq!(circle_hits[0].kind, EntityKind::Image);

        // Zero radius hits only intersecting boxes (id 4).
        let zero_hits = index.query_capsule([0.0, 0.0], [100.0, 100.0], 0.0);
        assert_eq!(zero_hits.len(), 1);
        assert_eq!(zero_hits[0].id, 4);

        // Invalid AABB / capsule inputs return empty and clear reusable buffers.
        let mut reused = vec![sentinel];
        index.query_aabb_into([f32::NAN, 0.0], [10.0, 10.0], &mut reused);
        assert_eq!(reused, Vec::new());

        reused.push(sentinel);
        index.query_capsule_into([0.0, 0.0], [100.0, 100.0], -1.0, &mut reused);
        assert_eq!(reused, Vec::new());

        assert_eq!(
            index.query_capsule([f32::NAN, 0.0], [100.0, 100.0], 5.0),
            Vec::new()
        );
        assert_eq!(
            index.query_capsule([0.0, 0.0], [100.0, 100.0], f32::NAN),
            Vec::new()
        );

        // Huge finite radius must not overflow AABB expansion into Infinity/NaN.
        let huge_hits = index.query_capsule([0.0, 0.0], [10.0, 10.0], f32::MAX);
        assert_eq!(huge_hits.len(), 5);
    }

    #[test]
    fn stroke_chunk_indexing_48_point_overlap_width_and_nan_skip() {
        // 100 valid points + 2 non-finite points interleaved -> 3 overlapping chunks:
        // chunk 0: 0..=47 (48 pts), chunk 1: 47..=94 (48 pts), chunk 2: 94..=99 (6 pts)
        let mut pts = Vec::with_capacity(102);
        for i in 0..100u32 {
            if i == 25 {
                pts.push(make_point(f32::NAN, 50.0, 4.0));
            }
            if i == 75 {
                pts.push(make_point(50.0, f32::INFINITY, 4.0));
            }
            pts.push(make_point(i as f32 * 2.0, 10.0, 6.0));
        }

        let chunks = index_stroke_chunks(42, 3, EntityKind::Handwriting, &pts);
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].chunk_index, 0);
        assert_eq!(chunks[1].chunk_index, 1);
        assert_eq!(chunks[2].chunk_index, 2);

        // Width = 6.0 -> half-width = 3.0
        assert_eq!(chunks[0].min, [-3.0, 7.0]);
        assert_eq!(chunks[0].max, [47.0 * 2.0 + 3.0, 13.0]);
        // Chunk 1 starts at point 47 (x=94.0) so it overlaps chunk 0 at point 47
        assert_eq!(chunks[1].min, [47.0 * 2.0 - 3.0, 7.0]);
        assert_eq!(chunks[1].max, [94.0 * 2.0 + 3.0, 13.0]);
        // Chunk 2 starts at point 94 (x=188.0) through point 99 (x=198.0)
        assert_eq!(chunks[2].min, [94.0 * 2.0 - 3.0, 7.0]);
        assert_eq!(chunks[2].max, [99.0 * 2.0 + 3.0, 13.0]);

        let mut index = PageSpatialIndex::bulk_load(chunks);
        let union = index.stroke_aabb(42).expect("stroke 42 should exist");
        assert_eq!(union, ([-3.0, 7.0], [198.0 + 3.0, 13.0]));
        assert!(index.stroke_aabb(999).is_none());

        let removed = index.remove_by_id(42);
        assert_eq!(removed.len(), 3);
        assert!(index.is_empty());
        assert!(index.stroke_aabb(42).is_none());

        // Exactly 48 points -> single chunk (no trailing redundant chunk)
        let exact_48: Vec<StrokePoint> = (0..STROKE_CHUNK_SIZE)
            .map(|i| make_point(i as f32, 0.0, 2.0))
            .collect();
        let c48 = index_stroke_chunks(7, 0, EntityKind::Highlighter, &exact_48);
        assert_eq!(c48.len(), 1);

        // Exactly 49 points -> 2 overlapping chunks
        let mut exact_49 = exact_48;
        exact_49.push(make_point(48.0, 0.0, 2.0));
        let c49 = index_stroke_chunks(8, 0, EntityKind::Highlighter, &exact_49);
        assert_eq!(c49.len(), 2);

        // Empty or all-NaN input produces empty vec
        assert_eq!(
            index_stroke_chunks(9, 0, EntityKind::Handwriting, &[]),
            Vec::new()
        );
        assert_eq!(
            index_stroke_chunks(
                10,
                0,
                EntityKind::Handwriting,
                &[make_point(f32::NAN, f32::NAN, 4.0)]
            ),
            Vec::new()
        );
    }

    #[test]
    fn remove_layer_entities_isolates_layers_and_kinds() {
        let mut index = PageSpatialIndex::bulk_load(vec![
            IndexedEntity::new(10, 1, 0, EntityKind::Handwriting, [0.0, 0.0], [10.0, 10.0]),
            IndexedEntity::new(10, 1, 1, EntityKind::Handwriting, [10.0, 0.0], [20.0, 10.0]),
            IndexedEntity::new(11, 1, 0, EntityKind::Highlighter, [0.0, 10.0], [10.0, 20.0]),
            IndexedEntity::new(12, 1, 0, EntityKind::Tape, [0.0, 20.0], [10.0, 30.0]),
            IndexedEntity::new(13, 1, 0, EntityKind::TextFrame, [0.0, 30.0], [10.0, 40.0]),
            IndexedEntity::new(14, 1, 0, EntityKind::Image, [0.0, 40.0], [10.0, 50.0]),
            IndexedEntity::new(20, 2, 0, EntityKind::Handwriting, [0.0, 0.0], [10.0, 10.0]),
            IndexedEntity::new(21, 2, 0, EntityKind::Tape, [0.0, 20.0], [10.0, 30.0]),
        ]);

        // Clear layer 1 without tapes -> removes ids 10 (2 chunks) and 11 only
        let removed_no_tapes = index.remove_layer_entities(1, false);
        assert_eq!(removed_no_tapes.len(), 3);
        let mut rem_ids: Vec<u64> = removed_no_tapes.iter().map(|e| e.id).collect();
        rem_ids.sort_unstable();
        assert_eq!(rem_ids, vec![10, 10, 11]);
        assert!(index.stroke_aabb(10).is_none());
        assert!(index.stroke_aabb(11).is_none());
        assert!(index.stroke_aabb(12).is_some());

        // Remaining on layer 1: Tape (12), TextFrame (13), Image (14); layer 2 untouched (20, 21)
        let mut remaining_ids: Vec<u64> = index.iter().map(|e| e.id).collect();
        remaining_ids.sort_unstable();
        assert_eq!(remaining_ids, vec![12, 13, 14, 20, 21]);

        // Clear layer 1 WITH tapes -> removes Tape (12), still leaves TextFrame (13), Image (14), layer 2
        let removed_tapes = index.remove_layer_entities(1, true);
        assert_eq!(removed_tapes.len(), 1);
        assert_eq!(removed_tapes[0].id, 12);
        assert!(index.stroke_aabb(12).is_none());

        let mut after_ids: Vec<u64> = index.iter().map(|e| e.id).collect();
        after_ids.sort_unstable();
        assert_eq!(after_ids, vec![13, 14, 20, 21]);

        // Clearing an empty layer is a no-op
        assert_eq!(index.remove_layer_entities(99, true), Vec::new());

        // clear() empties both tree and secondary index completely
        index.clear();
        assert!(index.is_empty());
        assert_eq!(index.len(), 0);
        assert!(index.stroke_aabb(13).is_none());
        assert!(index.stroke_aabb(20).is_none());
    }

    #[test]
    fn remove_by_id_and_stroke_aabb_use_secondary_index() {
        let mut items = Vec::with_capacity(20_000);
        for i in 0..10_000u64 {
            let x = (i % 200) as f32 * 20.0;
            let y = (i / 200) as f32 * 20.0;
            items.push(IndexedEntity::new(
                i + 1,
                0,
                0,
                EntityKind::Handwriting,
                [x, y],
                [x + 8.0, y + 8.0],
            ));
            items.push(IndexedEntity::new(
                i + 1,
                0,
                1,
                EntityKind::Handwriting,
                [x + 8.0, y],
                [x + 16.0, y + 8.0],
            ));
        }

        let mut index = PageSpatialIndex::bulk_load(items);
        assert_eq!(index.len(), 20_000);

        // Remove 200 strokes (400 chunks) by id and verify secondary index consistency.
        for id in 1..=200u64 {
            let aabb = index.stroke_aabb(id).expect("stroke should exist");
            assert!((aabb.1[0] - aabb.0[0] - 16.0).abs() < 1.0e-4);
            let removed = index.remove_by_id(id);
            assert_eq!(removed.len(), 2);
            assert!(index.stroke_aabb(id).is_none());
            assert_eq!(index.remove_by_id(id), Vec::new());
        }
        assert_eq!(index.len(), 19_600);
        assert!(index.stroke_aabb(201).is_some());
    }

    #[test]
    fn rtree_10k_and_100k_bulk_load_query_performance_sla() {
        let build_grid = |count: usize| -> PageSpatialIndex {
            let cols = 320usize;
            let mut items = Vec::with_capacity(count);
            for i in 0..count {
                let gx = (i % cols) as f32 * 25.0;
                let gy = (i / cols) as f32 * 25.0;
                items.push(IndexedEntity::new(
                    i as u64 + 1,
                    0,
                    0,
                    EntityKind::Handwriting,
                    [gx, gy],
                    [gx + 10.0, gy + 10.0],
                ));
            }
            PageSpatialIndex::bulk_load(items)
        };

        let small_index = build_grid(10_000);
        assert_eq!(small_index.len(), 10_000);

        let large_index = build_grid(100_000);
        assert_eq!(large_index.len(), 100_000);

        let iterations: u32 = if cfg!(debug_assertions) { 50 } else { 2_000 };
        let mut buf = Vec::with_capacity(16);

        // Warmup
        for k in 0..20u32 {
            let x = (k as f32).mul_add(73.0, 50.0) % 7_500.0;
            let y = (k as f32).mul_add(41.0, 50.0) % 700.0;
            small_index.query_capsule_into([x, y], [x + 12.0, y + 8.0], 6.0, &mut buf);
            large_index.query_capsule_into([x, y], [x + 12.0, y + 8.0], 6.0, &mut buf);
        }

        // Measure 10k capsule query
        let t0 = Instant::now();
        let mut total_hits_small = 0usize;
        for k in 0..iterations {
            let x = (k as f32).mul_add(97.0, 12.0) % 7_900.0;
            let y = (k as f32).mul_add(53.0, 12.0) % 750.0;
            small_index.query_capsule_into([x, y], [x + 10.0, y + 10.0], 5.0, &mut buf);
            total_hits_small += buf.len();
        }
        let avg_small_us = t0.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(iterations);
        assert!(total_hits_small > 0);

        // Measure 100k AABB query
        let t1 = Instant::now();
        let mut total_hits_aabb = 0usize;
        for k in 0..iterations {
            let x = (k as f32).mul_add(97.0, 12.0) % 7_900.0;
            let y = (k as f32).mul_add(131.0, 12.0) % 7_700.0;
            large_index.query_aabb_into([x, y], [x + 12.0, y + 12.0], &mut buf);
            total_hits_aabb += buf.len();
        }
        let avg_aabb_us = t1.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(iterations);
        assert!(total_hits_aabb > 0);

        // Measure 100k capsule query
        let t2 = Instant::now();
        let mut total_hits_cap = 0usize;
        for k in 0..iterations {
            let x = (k as f32).mul_add(97.0, 12.0) % 7_900.0;
            let y = (k as f32).mul_add(131.0, 12.0) % 7_700.0;
            large_index.query_capsule_into([x, y], [x + 10.0, y + 10.0], 5.0, &mut buf);
            total_hits_cap += buf.len();
        }
        let avg_cap_us = t2.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(iterations);
        assert!(total_hits_cap > 0);

        println!(
            "R*-Tree perf: 10k capsule={avg_small_us:.2}us, 100k aabb={avg_aabb_us:.2}us, 100k capsule={avg_cap_us:.2}us"
        );

        #[cfg(not(debug_assertions))]
        {
            assert!(
                avg_small_us < 100.0,
                "10k capsule query exceeded 100us SLA: {avg_small_us:.2}us"
            );
            assert!(
                avg_aabb_us < 10.0,
                "100k AABB query exceeded 10us SLA: {avg_aabb_us:.2}us"
            );
            assert!(
                avg_cap_us < 10.0,
                "100k capsule query exceeded 10us SLA: {avg_cap_us:.2}us"
            );
        }
    }
}
