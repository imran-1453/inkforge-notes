//! Lasso selection (freehand & boxed), 5-kind entity filter bitmask, partial polygon clipping,
//! and width-clamped 2D affine transforms (`T-011`).
//!
//! See `docs/specs/02_brushes_geometry_and_sandbox.md` (`T-011` §3–§4.B) and
//! `docs/CONTRACTS.md` (§6 `Affine2D`, §8.3 `LassoFilterMask`).

use core::ops::{BitAnd, BitAndAssign, BitOr, BitOrAssign};
use std::collections::BTreeMap;

use ink_contracts::{Affine2D, StrokePoint};

use crate::polygon_slice::{
    clip_stroke_polygon, stroke_points_to_ribbon_polygon, SlicedPolygonShape,
};
use crate::spatial::{EntityKind, IndexedEntity, PageSpatialIndex};

/// Minimum stroke width (pt) preserved after affine scaling so aggressively shrunk strokes
/// never collapse to zero width (Spec 02 §4.B).
pub const MIN_AFFINE_STROKE_WIDTH_PT: f32 = 2.0;

/// Maximum stroke width (pt) enforced after affine scaling unless
/// [`AffineTransform2D::allow_exceed_max_width`] is `true` (Spec 02 §4.B).
pub const MAX_AFFINE_STROKE_WIDTH_PT: f32 = 252.0;

/// Lasso selection geometry mode (`docs/CONTRACTS.md` §8.3 parity: `0 = Freehand`, `1 = Boxed`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum LassoGeometryMode {
    /// Arbitrary closed freehand polygon evaluated with even-odd ray casting and segment hits.
    #[default]
    Freehand = 0,
    /// Axis-aligned rectangular selection box normalized to `min <= max`.
    Boxed = 1,
}

impl LassoGeometryMode {
    /// Encodes the geometry mode as the canonical `u8` wire value (`0 = Freehand`, `1 = Boxed`).
    #[must_use]
    pub const fn to_u8(self) -> u8 {
        self as u8
    }

    /// Decodes a canonical `u8` wire value into [`LassoGeometryMode`], returning `None` for
    /// unknown discriminants.
    #[must_use]
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Freehand),
            1 => Some(Self::Boxed),
            _ => None,
        }
    }
}

/// Zero-dependency 5-bit entity filter bitmask for lasso selection.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct LassoFilterFlags(u8);

impl LassoFilterFlags {
    /// Bit 0: handwriting vector strokes (`EntityKind::Handwriting`).
    pub const HANDWRITING: Self = Self(1 << 0);
    /// Bit 1: highlighter strokes (`EntityKind::Highlighter`).
    pub const HIGHLIGHTER: Self = Self(1 << 1);
    /// Bit 2: embedded images / video frames (`EntityKind::Image`).
    pub const IMAGES: Self = Self(1 << 2);
    /// Bit 3: rich text / LaTeX frames (`EntityKind::TextFrame`).
    pub const TEXT_BOXES: Self = Self(1 << 3);
    /// Bit 4: masking tapes (`EntityKind::Tape`).
    pub const MASKING_TAPES: Self = Self(1 << 4);

    const ALL_BITS: u8 = Self::HANDWRITING.0
        | Self::HIGHLIGHTER.0
        | Self::IMAGES.0
        | Self::TEXT_BOXES.0
        | Self::MASKING_TAPES.0;

    /// Returns an empty filter mask (allows no entity kinds).
    #[must_use]
    pub const fn empty() -> Self {
        Self(0)
    }

    /// Returns a filter mask with all 5 entity kind bits enabled.
    #[must_use]
    pub const fn all() -> Self {
        Self(Self::ALL_BITS)
    }

    /// Returns the raw 5-bit integer representation.
    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Constructs flags from a raw byte, truncating any undefined upper bits (`bits 5..7`).
    #[must_use]
    pub const fn from_bits_truncate(bits: u8) -> Self {
        Self(bits & Self::ALL_BITS)
    }

    /// Returns `true` if every bit set in `other` is also set in `self`.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Returns `true` if no entity bits are set.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl BitOr for LassoFilterFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self((self.0 | rhs.0) & Self::ALL_BITS)
    }
}

impl BitOrAssign for LassoFilterFlags {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 = (self.0 | rhs.0) & Self::ALL_BITS;
    }
}

impl BitAnd for LassoFilterFlags {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0)
    }
}

impl BitAndAssign for LassoFilterFlags {
    fn bitand_assign(&mut self, rhs: Self) {
        self.0 &= rhs.0;
    }
}

/// 5-kind entity filter mask controlling which page entities a lasso sweep can select.
///
/// Matches `docs/CONTRACTS.md` §8.3 (`LassoFilterMask`) and Spec 02 §3.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[allow(clippy::struct_excessive_bools)]
pub struct LassoFilterMask {
    /// Include handwriting strokes (`EntityKind::Handwriting`).
    pub handwriting: bool,
    /// Include highlighter strokes (`EntityKind::Highlighter`).
    pub highlighter: bool,
    /// Include embedded images (`EntityKind::Image`).
    pub images: bool,
    /// Include text boxes / LaTeX frames (`EntityKind::TextFrame`).
    pub text_boxes: bool,
    /// Include masking tapes (`EntityKind::Tape`).
    pub masking_tapes: bool,
}

impl LassoFilterMask {
    /// Returns a filter mask that allows all 5 entity kinds.
    #[must_use]
    pub const fn all() -> Self {
        Self {
            handwriting: true,
            highlighter: true,
            images: true,
            text_boxes: true,
            masking_tapes: true,
        }
    }

    /// Returns a filter mask that rejects all 5 entity kinds.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            handwriting: false,
            highlighter: false,
            images: false,
            text_boxes: false,
            masking_tapes: false,
        }
    }

    /// Returns `true` if `kind` is permitted by this lasso filter mask.
    #[must_use]
    pub const fn allows(self, kind: EntityKind) -> bool {
        match kind {
            EntityKind::Handwriting => self.handwriting,
            EntityKind::Highlighter => self.highlighter,
            EntityKind::Image => self.images,
            EntityKind::TextFrame => self.text_boxes,
            EntityKind::Tape => self.masking_tapes,
        }
    }

    /// Packs the 5 boolean switches into a compact [`LassoFilterFlags`] bitmask.
    #[must_use]
    pub const fn to_flags(self) -> LassoFilterFlags {
        let mut bits = 0u8;
        if self.handwriting {
            bits |= LassoFilterFlags::HANDWRITING.bits();
        }
        if self.highlighter {
            bits |= LassoFilterFlags::HIGHLIGHTER.bits();
        }
        if self.images {
            bits |= LassoFilterFlags::IMAGES.bits();
        }
        if self.text_boxes {
            bits |= LassoFilterFlags::TEXT_BOXES.bits();
        }
        if self.masking_tapes {
            bits |= LassoFilterFlags::MASKING_TAPES.bits();
        }
        LassoFilterFlags::from_bits_truncate(bits)
    }

    /// Unpacks a [`LassoFilterFlags`] bitmask into explicit boolean fields.
    #[must_use]
    pub const fn from_flags(flags: LassoFilterFlags) -> Self {
        Self {
            handwriting: flags.contains(LassoFilterFlags::HANDWRITING),
            highlighter: flags.contains(LassoFilterFlags::HIGHLIGHTER),
            images: flags.contains(LassoFilterFlags::IMAGES),
            text_boxes: flags.contains(LassoFilterFlags::TEXT_BOXES),
            masking_tapes: flags.contains(LassoFilterFlags::MASKING_TAPES),
        }
    }
}

impl Default for LassoFilterMask {
    fn default() -> Self {
        Self::all()
    }
}

/// Configuration for a lasso selection query.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct LassoSelectionConfig {
    /// Freehand polygon vs. axis-aligned boxed selection mode.
    pub geometry: LassoGeometryMode,
    /// 5-kind entity filter mask.
    pub filter: LassoFilterMask,
    /// When `true`, selected strokes are also clipped into inside/outside polygon pieces.
    pub partial_clip: bool,
}

/// Inside/outside polygon split emitted for a stroke in partial-clip lasso mode.
#[derive(Clone, Debug, PartialEq)]
pub struct PartialLassoClip {
    /// Identifier of the clipped stroke.
    pub stroke_id: u64,
    /// Closed polygon shapes strictly inside the lasso boundary (`OverlayRule::Intersect`).
    pub inside_shapes: Vec<SlicedPolygonShape>,
    /// Closed polygon shapes remaining outside the lasso boundary (`OverlayRule::Difference`).
    pub outside_shapes: Vec<SlicedPolygonShape>,
}

/// Output of a lasso selection query against a [`PageSpatialIndex`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LassoSelectionResult {
    /// Deterministically sorted, deduplicated identifiers of all selected entities.
    pub selected_ids: Vec<u64>,
    /// Matching spatial-index entries sorted by `(id, chunk_index)`.
    pub selected_entities: Vec<IndexedEntity>,
    /// Optional partial-clip polygon results when partial clipping is enabled.
    pub clipped_strokes: Vec<PartialLassoClip>,
}

/// Stateless lasso selection engine backed by [`PageSpatialIndex`] and `i_overlay` clipping.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct LassoEngine;

impl LassoEngine {
    /// Selects page entities overlapping `lasso_polygon` using a two-stage R*-Tree broad-phase
    /// followed by [`LassoFilterMask`] filtering and narrow-phase point/segment/AABB tests.
    ///
    /// When `config.partial_clip` is `true`, selected strokes whose centerline points are
    /// provided by `stroke_points_lookup` are also clipped via [`clip_stroke_polygon`].
    #[must_use]
    pub fn select_entities<'a, F>(
        index: &PageSpatialIndex,
        lasso_polygon: &[[f32; 2]],
        config: LassoSelectionConfig,
        mut stroke_points_lookup: F,
    ) -> LassoSelectionResult
    where
        F: FnMut(u64) -> Option<&'a [StrokePoint]>,
    {
        let boxed_storage: [[f32; 2]; 4];
        let (active_poly, poly_min, poly_max): (&[[f32; 2]], [f32; 2], [f32; 2]) =
            match config.geometry {
                LassoGeometryMode::Freehand => {
                    let Some((min_pt, max_pt)) = finite_polygon_aabb(lasso_polygon, 3) else {
                        return LassoSelectionResult::default();
                    };
                    (lasso_polygon, min_pt, max_pt)
                }
                LassoGeometryMode::Boxed => {
                    let Some((min_pt, max_pt)) = finite_polygon_aabb(lasso_polygon, 2) else {
                        return LassoSelectionResult::default();
                    };
                    boxed_storage = boxed_rect_to_polygon(min_pt, max_pt);
                    (&boxed_storage, min_pt, max_pt)
                }
            };

        if config.filter.to_flags().is_empty() {
            return LassoSelectionResult::default();
        }

        let candidates = index.query_aabb(poly_min, poly_max);
        if candidates.is_empty() {
            return LassoSelectionResult::default();
        }

        // Cache per-id stroke lookups so multi-chunk strokes are evaluated once while
        // AABB-only entities (`None` lookup) still test each chunk's own bounding box.
        let mut evaluated: BTreeMap<u64, EvaluatedLookup> = BTreeMap::new();
        let mut clips_by_id: BTreeMap<u64, PartialLassoClip> = BTreeMap::new();
        let mut selected_entities: Vec<IndexedEntity> = Vec::new();

        for entity in candidates {
            if !config.filter.allows(entity.kind) {
                continue;
            }

            let is_hit = match evaluated.get(&entity.id).copied() {
                Some(EvaluatedLookup::StrokeHit) => true,
                Some(EvaluatedLookup::StrokeMiss) => false,
                Some(EvaluatedLookup::AabbOnly) => {
                    aabb_intersects_polygon(entity.min, entity.max, active_poly)
                }
                None => match stroke_points_lookup(entity.id) {
                    Some(points) if !points.is_empty() => {
                        let (hit, maybe_clip) = evaluate_stroke_against_lasso(
                            entity.id,
                            points,
                            active_poly,
                            config.partial_clip,
                        );
                        evaluated.insert(
                            entity.id,
                            if hit {
                                EvaluatedLookup::StrokeHit
                            } else {
                                EvaluatedLookup::StrokeMiss
                            },
                        );
                        if let Some(clip) = maybe_clip {
                            clips_by_id.insert(entity.id, clip);
                        }
                        hit
                    }
                    _ => {
                        evaluated.insert(entity.id, EvaluatedLookup::AabbOnly);
                        aabb_intersects_polygon(entity.min, entity.max, active_poly)
                    }
                },
            };

            if is_hit {
                selected_entities.push(entity);
            }
        }

        selected_entities.sort_unstable_by_key(|e| (e.id, e.chunk_index));

        let mut selected_ids: Vec<u64> = Vec::with_capacity(selected_entities.len());
        for entity in &selected_entities {
            if selected_ids.last().copied() != Some(entity.id) {
                selected_ids.push(entity.id);
            }
        }

        let clipped_strokes = if config.partial_clip {
            clips_by_id.into_values().collect()
        } else {
            Vec::new()
        };

        LassoSelectionResult {
            selected_ids,
            selected_entities,
            clipped_strokes,
        }
    }

    /// Convenience wrapper for axis-aligned boxed lasso selection between `min` and `max`.
    #[must_use]
    pub fn select_boxed<'a, F>(
        index: &PageSpatialIndex,
        min: [f32; 2],
        max: [f32; 2],
        filter: LassoFilterMask,
        stroke_points_lookup: F,
    ) -> LassoSelectionResult
    where
        F: FnMut(u64) -> Option<&'a [StrokePoint]>,
    {
        if !is_finite_point(min) || !is_finite_point(max) {
            return LassoSelectionResult::default();
        }
        let rect = boxed_rect_to_polygon(min, max);
        let config = LassoSelectionConfig {
            geometry: LassoGeometryMode::Boxed,
            filter,
            partial_clip: false,
        };
        Self::select_entities(index, &rect, config, stroke_points_lookup)
    }

    /// Selects entities overlapping `lasso_polygon` and always splits selected strokes into
    /// inside/outside closed polygon shapes using [`clip_stroke_polygon`].
    #[must_use]
    pub fn select_and_clip_partial<'a, F>(
        index: &PageSpatialIndex,
        lasso_polygon: &[[f32; 2]],
        mut config: LassoSelectionConfig,
        stroke_points_lookup: F,
    ) -> LassoSelectionResult
    where
        F: FnMut(u64) -> Option<&'a [StrokePoint]>,
    {
        config.partial_clip = true;
        Self::select_entities(index, lasso_polygon, config, stroke_points_lookup)
    }
}

/// Converts two opposite box corners into a normalized counter-clockwise 4-vertex rectangle
/// polygon with `min <= max`. Non-finite coordinates are safely sanitized to `0.0`.
#[must_use]
pub fn boxed_rect_to_polygon(min: [f32; 2], max: [f32; 2]) -> [[f32; 2]; 4] {
    let [ax, ay] = sanitize_point(min);
    let [bx, by] = sanitize_point(max);
    let min_x = ax.min(bx);
    let max_x = ax.max(bx);
    let min_y = ay.min(by);
    let max_y = ay.max(by);
    [
        [min_x, min_y],
        [max_x, min_y],
        [max_x, max_y],
        [min_x, max_y],
    ]
}

/// Exact even-odd ray-casting point-in-polygon test.
///
/// - Completely `NaN`/`Inf`-safe (returns `false` if `pt` or any polygon vertex is non-finite,
///   or if `poly.len() < 3`).
/// - Uses the strict half-open Y-interval rule `(yi > py) != (yj > py)` in `f64`, avoiding
///   division by zero on horizontal edges and eliminating double-counting when the ray passes
///   through a shared polygon vertex.
#[must_use]
pub fn point_in_polygon_even_odd(pt: [f32; 2], poly: &[[f32; 2]]) -> bool {
    let [px, py] = pt;
    if poly.len() < 3 || !px.is_finite() || !py.is_finite() {
        return false;
    }

    let Some(&last_vertex) = poly.last() else {
        return false;
    };
    if !is_finite_point(last_vertex) {
        return false;
    }

    let query_x = f64::from(px);
    let query_y = f64::from(py);
    let mut inside = false;
    let mut prev = last_vertex;

    for &curr in poly {
        if !is_finite_point(curr) {
            return false;
        }
        let curr_x = f64::from(curr[0]);
        let curr_y = f64::from(curr[1]);
        let prev_x = f64::from(prev[0]);
        let prev_y = f64::from(prev[1]);

        if (curr_y > query_y) != (prev_y > query_y) {
            let x_intersect = curr_x + (query_y - curr_y) * (prev_x - curr_x) / (prev_y - curr_y);
            if query_x < x_intersect {
                inside = !inside;
            }
        }
        prev = curr;
    }

    inside
}

/// Returns `true` if closed line segment `[a, b]` lies inside or intersects any edge of `poly`.
///
/// Completely `NaN`/`Inf`-safe; returns `false` for non-finite inputs or polygons with fewer
/// than 3 vertices.
#[must_use]
pub fn segment_intersects_polygon(a: [f32; 2], b: [f32; 2], poly: &[[f32; 2]]) -> bool {
    if poly.len() < 3 || !is_finite_point(a) || !is_finite_point(b) {
        return false;
    }
    if !poly.iter().copied().all(is_finite_point) {
        return false;
    }

    if point_in_polygon_even_odd(a, poly) || point_in_polygon_even_odd(b, poly) {
        return true;
    }

    let Some(&last_vertex) = poly.last() else {
        return false;
    };
    let mut prev = last_vertex;
    for &curr in poly {
        if segments_intersect_f64(a, b, prev, curr) {
            return true;
        }
        prev = curr;
    }

    false
}

/// Parameterized 2D affine transform applied to lasso selections around a pivot point.
///
/// Follows the exact Spec 02 §4.B formulation:
/// 1. Translate relative to pivot: `x' = (x + tx) - px`, `y' = (y + ty) - py`
/// 2. Rotate by `angle_rad` and scale by `(sx, sy)` around `pivot`:
///    `x_new = (x' cos θ - y' sin θ) * sx + px`,
///    `y_new = (x' sin θ + y' cos θ) * sy + py`
/// 3. Clamp stroke width to `[2.0, 252.0]` pt unless `allow_exceed_max_width` is `true`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct AffineTransform2D {
    /// Center of rotation and scaling in page coordinates (pt).
    pub pivot: [f32; 2],
    /// Pre-rotation translation offset in page coordinates (pt).
    pub translate: [f32; 2],
    /// Horizontal and vertical scale factors `(sx, sy)`.
    pub scale: [f32; 2],
    /// Counter-clockwise rotation angle in radians.
    pub angle_rad: f32,
    /// When `false`, scaled stroke widths are clamped to `[2.0, 252.0]` pt.
    pub allow_exceed_max_width: bool,
}

impl AffineTransform2D {
    /// Returns the identity affine transform (no translation, unit scale, zero rotation).
    #[must_use]
    pub const fn identity() -> Self {
        Self {
            pivot: [0.0, 0.0],
            translate: [0.0, 0.0],
            scale: [1.0, 1.0],
            angle_rad: 0.0,
            allow_exceed_max_width: false,
        }
    }

    /// Converts this parameterized transform into the canonical row-major 2×3 contract matrix
    /// [`ink_contracts::Affine2D`] (`x_new = a*x + b*y + tx`, `y_new = c*x + d*y + ty`).
    ///
    /// Returns the identity matrix if any parameter is non-finite or if the resulting entries
    /// would overflow `f32`.
    #[must_use]
    pub fn to_contract_affine2d(self) -> Affine2D {
        const IDENTITY: Affine2D = Affine2D {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            tx: 0.0,
            ty: 0.0,
        };

        if !self.is_finite() {
            return IDENTITY;
        }

        let [px, py] = self.pivot;
        let [tx, ty] = self.translate;
        let [sx, sy] = self.scale;

        let pivot_x = f64::from(px);
        let pivot_y = f64::from(py);
        let delta_x = f64::from(tx) - pivot_x;
        let delta_y = f64::from(ty) - pivot_y;
        let scale_x = f64::from(sx);
        let scale_y = f64::from(sy);
        let (sin_t, cos_t) = f64::from(self.angle_rad).sin_cos();

        let a = (scale_x * cos_t) as f32;
        let b = (-scale_x * sin_t) as f32;
        let c = (scale_y * sin_t) as f32;
        let d = (scale_y * cos_t) as f32;
        let shift_x = ((delta_x * cos_t - delta_y * sin_t) * scale_x + pivot_x) as f32;
        let shift_y = ((delta_x * sin_t + delta_y * cos_t) * scale_y + pivot_y) as f32;

        if a.is_finite()
            && b.is_finite()
            && c.is_finite()
            && d.is_finite()
            && shift_x.is_finite()
            && shift_y.is_finite()
        {
            Affine2D {
                a,
                b,
                c,
                d,
                tx: shift_x,
                ty: shift_y,
            }
        } else {
            IDENTITY
        }
    }

    #[must_use]
    fn is_finite(self) -> bool {
        is_finite_point(self.pivot)
            && is_finite_point(self.translate)
            && is_finite_point(self.scale)
            && self.angle_rad.is_finite()
    }
}

impl Default for AffineTransform2D {
    fn default() -> Self {
        Self::identity()
    }
}

/// Applies `tf` in place to every [`StrokePoint`] in `points` using the exact Spec 02 §4.B
/// formula and `[2.0, 252.0]` pt width clamp.
///
/// Non-finite transform parameters turn this function into a safe no-op; individual points with
/// non-finite coordinates are left unmodified, and non-finite widths are sanitized to `2.0` pt.
pub fn apply_affine_to_stroke_points(points: &mut [StrokePoint], tf: AffineTransform2D) {
    if !tf.is_finite() {
        return;
    }

    let [px, py] = tf.pivot;
    let [tx, ty] = tf.translate;
    let [sx, sy] = tf.scale;

    let pivot_x = f64::from(px);
    let pivot_y = f64::from(py);
    let trans_x = f64::from(tx);
    let trans_y = f64::from(ty);
    let scale_x = f64::from(sx);
    let scale_y = f64::from(sy);
    let abs_scale_x = scale_x.abs();
    let (sin_t, cos_t) = f64::from(tf.angle_rad).sin_cos();

    for pt in points {
        if pt.x.is_finite() && pt.y.is_finite() {
            let x_rel = (f64::from(pt.x) + trans_x) - pivot_x;
            let y_rel = (f64::from(pt.y) + trans_y) - pivot_y;
            let x_new = ((x_rel * cos_t - y_rel * sin_t) * scale_x + pivot_x) as f32;
            let y_new = ((x_rel * sin_t + y_rel * cos_t) * scale_y + pivot_y) as f32;
            if x_new.is_finite() && y_new.is_finite() {
                pt.x = x_new;
                pt.y = y_new;
            }
        }

        if pt.width.is_finite() {
            let w_scaled = (f64::from(pt.width) - 2.0) * abs_scale_x;
            let w_new = if w_scaled <= 0.0 {
                MIN_AFFINE_STROKE_WIDTH_PT
            } else if w_scaled > 250.0 && !tf.allow_exceed_max_width {
                MAX_AFFINE_STROKE_WIDTH_PT
            } else {
                let candidate = (w_scaled + 2.0) as f32;
                if candidate.is_finite() {
                    candidate
                } else {
                    f32::MAX
                }
            };
            pt.width = w_new;
        } else {
            pt.width = MIN_AFFINE_STROKE_WIDTH_PT;
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum EvaluatedLookup {
    StrokeHit,
    StrokeMiss,
    AabbOnly,
}

fn evaluate_stroke_against_lasso(
    stroke_id: u64,
    points: &[StrokePoint],
    active_poly: &[[f32; 2]],
    partial_clip: bool,
) -> (bool, Option<PartialLassoClip>) {
    let centerline_hit = stroke_points_intersect_polygon(points, active_poly);
    if !partial_clip {
        return (centerline_hit, None);
    }

    if let Some(ribbon) = stroke_points_to_ribbon_polygon(points) {
        let (inside_shapes, outside_shapes) = clip_stroke_polygon(&[ribbon], active_poly);
        let ribbon_hit = !inside_shapes.is_empty();
        let hit = centerline_hit || ribbon_hit;
        let clip =
            (hit && (ribbon_hit || !outside_shapes.is_empty())).then_some(PartialLassoClip {
                stroke_id,
                inside_shapes,
                outside_shapes,
            });
        (hit, clip)
    } else {
        (centerline_hit, None)
    }
}

#[inline]
fn is_finite_point(pt: [f32; 2]) -> bool {
    let [x, y] = pt;
    x.is_finite() && y.is_finite()
}

#[inline]
fn sanitize_point(pt: [f32; 2]) -> [f32; 2] {
    let [x, y] = pt;
    [
        if x.is_finite() { x } else { 0.0 },
        if y.is_finite() { y } else { 0.0 },
    ]
}

fn finite_polygon_aabb(poly: &[[f32; 2]], min_vertices: usize) -> Option<([f32; 2], [f32; 2])> {
    if poly.len() < min_vertices {
        return None;
    }
    let &[first_x, first_y] = poly.first()?;
    if !first_x.is_finite() || !first_y.is_finite() {
        return None;
    }
    let mut min_x = first_x;
    let mut max_x = first_x;
    let mut min_y = first_y;
    let mut max_y = first_y;
    for &[x, y] in poly {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    Some(([min_x, min_y], [max_x, max_y]))
}

fn stroke_points_intersect_polygon(points: &[StrokePoint], poly: &[[f32; 2]]) -> bool {
    let mut prev_finite: Option<[f32; 2]> = None;

    for pt in points {
        let cur = [pt.x, pt.y];
        if !is_finite_point(cur) {
            prev_finite = None;
            continue;
        }
        if point_in_polygon_even_odd(cur, poly) {
            return true;
        }
        if let Some(prev) = prev_finite {
            if segment_intersects_polygon(prev, cur, poly) {
                return true;
            }
        } else if segment_intersects_polygon(cur, cur, poly) {
            // Handles a single point lying directly on a polygon edge.
            return true;
        }
        prev_finite = Some(cur);
    }

    false
}

fn aabb_intersects_polygon(min: [f32; 2], max: [f32; 2], poly: &[[f32; 2]]) -> bool {
    if !is_finite_point(min) || !is_finite_point(max) || poly.len() < 3 {
        return false;
    }

    let rect = boxed_rect_to_polygon(min, max);
    for &corner in &rect {
        if point_in_polygon_even_odd(corner, poly) {
            return true;
        }
    }
    for &vertex in poly {
        if point_in_polygon_even_odd(vertex, &rect) {
            return true;
        }
    }

    let Some(&last_corner) = rect.last() else {
        return false;
    };
    let mut prev = last_corner;
    for &curr in &rect {
        if segment_intersects_polygon(prev, curr, poly) {
            return true;
        }
        prev = curr;
    }

    false
}

fn segments_intersect_f64(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> bool {
    let [ax, ay] = [f64::from(a[0]), f64::from(a[1])];
    let [bx, by] = [f64::from(b[0]), f64::from(b[1])];
    let [cx, cy] = [f64::from(c[0]), f64::from(c[1])];
    let [dx, dy] = [f64::from(d[0]), f64::from(d[1])];

    if ax.max(bx) < cx.min(dx)
        || cx.max(dx) < ax.min(bx)
        || ay.max(by) < cy.min(dy)
        || cy.max(dy) < ay.min(by)
    {
        return false;
    }

    let orient = |px: f64, py: f64, qx: f64, qy: f64, rx: f64, ry: f64| -> f64 {
        (qx - px) * (ry - py) - (qy - py) * (rx - px)
    };
    let on_seg = |px: f64, py: f64, qx: f64, qy: f64, rx: f64, ry: f64| -> bool {
        rx >= px.min(qx) && rx <= px.max(qx) && ry >= py.min(qy) && ry <= py.max(qy)
    };

    let o1 = orient(ax, ay, bx, by, cx, cy);
    let o2 = orient(ax, ay, bx, by, dx, dy);
    let o3 = orient(cx, cy, dx, dy, ax, ay);
    let o4 = orient(cx, cy, dx, dy, bx, by);

    if (o1 == 0.0 && on_seg(ax, ay, bx, by, cx, cy))
        || (o2 == 0.0 && on_seg(ax, ay, bx, by, dx, dy))
        || (o3 == 0.0 && on_seg(cx, cy, dx, dy, ax, ay))
        || (o4 == 0.0 && on_seg(cx, cy, dx, dy, bx, by))
    {
        return true;
    }

    ((o1 > 0.0 && o2 < 0.0) || (o1 < 0.0 && o2 > 0.0))
        && ((o3 > 0.0 && o4 < 0.0) || (o3 < 0.0 && o4 > 0.0))
}

#[cfg(test)]
mod tests {
    use core::f32::consts::FRAC_PI_2;

    use super::*;

    #[test]
    fn geometry_mode_u8_roundtrip() {
        assert_eq!(LassoGeometryMode::default(), LassoGeometryMode::Freehand);
        assert_eq!(LassoGeometryMode::Freehand.to_u8(), 0);
        assert_eq!(LassoGeometryMode::Boxed.to_u8(), 1);
        assert_eq!(
            LassoGeometryMode::from_u8(0),
            Some(LassoGeometryMode::Freehand)
        );
        assert_eq!(
            LassoGeometryMode::from_u8(1),
            Some(LassoGeometryMode::Boxed)
        );
        assert_eq!(LassoGeometryMode::from_u8(2), None);
        assert_eq!(LassoGeometryMode::from_u8(255), None);
    }

    #[test]
    fn filter_flags_and_mask_roundtrip() {
        let flags = LassoFilterFlags::HANDWRITING | LassoFilterFlags::MASKING_TAPES;
        assert_eq!(flags.bits(), 0b1_0001);
        assert!(flags.contains(LassoFilterFlags::HANDWRITING));
        assert!(flags.contains(LassoFilterFlags::MASKING_TAPES));
        assert!(!flags.contains(LassoFilterFlags::HIGHLIGHTER));
        assert_eq!(
            (flags & LassoFilterFlags::HANDWRITING).bits(),
            LassoFilterFlags::HANDWRITING.bits()
        );

        let truncated = LassoFilterFlags::from_bits_truncate(0xFF);
        assert_eq!(truncated, LassoFilterFlags::all());
        assert_eq!(truncated.bits(), 0b0001_1111);

        let mask = LassoFilterMask::from_flags(flags);
        assert!(mask.allows(EntityKind::Handwriting));
        assert!(mask.allows(EntityKind::Tape));
        assert!(!mask.allows(EntityKind::Highlighter));
        assert!(!mask.allows(EntityKind::Image));
        assert!(!mask.allows(EntityKind::TextFrame));
        assert_eq!(mask.to_flags(), flags);
        assert_eq!(LassoFilterMask::default(), LassoFilterMask::all());
        assert_eq!(
            LassoFilterMask::none().to_flags(),
            LassoFilterFlags::empty()
        );
    }

    #[test]
    fn even_odd_handles_concave_vertices_horizontal_edges_and_nan() {
        // Concave U-shape: bottom horizontal edge at y=0, notch horizontal edge at y=4.
        let u_shape = [
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [7.0, 10.0],
            [7.0, 4.0],
            [3.0, 4.0],
            [3.0, 10.0],
            [0.0, 10.0],
        ];
        // Ray from left at y=4 passes along the horizontal notch edge (3,4)-(7,4):
        // point at (-1, 4) is outside; (1.5, 4) is inside left arm; (5, 4) is in notch?
        // At y=4: edges crossing y>4 are (0,10)-(0,0) [x=0], (3,4)-(3,10) [x=3],
        // (7,10)-(7,4) [x=7], (10,0)-(10,10) [x=10] -> 4 crossings total!
        assert!(!point_in_polygon_even_odd([-1.0, 4.0], &u_shape));
        assert!(point_in_polygon_even_odd([1.5, 4.0], &u_shape));
        assert!(!point_in_polygon_even_odd([5.0, 4.0], &u_shape));
        assert!(point_in_polygon_even_odd([8.5, 4.0], &u_shape));
        assert!(!point_in_polygon_even_odd([12.0, 4.0], &u_shape));

        // Ray passing through a diamond vertex at y=5 must not double-count.
        let diamond = [[5.0, 0.0], [10.0, 5.0], [5.0, 10.0], [0.0, 5.0]];
        assert!(!point_in_polygon_even_odd([-2.0, 5.0], &diamond));
        assert!(point_in_polygon_even_odd([5.0, 5.0], &diamond));
        assert!(!point_in_polygon_even_odd([12.0, 5.0], &diamond));

        // NaN / Inf safety.
        assert!(!point_in_polygon_even_odd([f32::NAN, 5.0], &diamond));
        assert!(!point_in_polygon_even_odd([5.0, f32::INFINITY], &diamond));
        let bad_poly = [[0.0, 0.0], [f32::NAN, 0.0], [5.0, 5.0]];
        assert!(!point_in_polygon_even_odd([1.0, 1.0], &bad_poly));
    }

    #[test]
    fn segment_and_boxed_helpers_work() {
        let rect = boxed_rect_to_polygon([20.0, 30.0], [10.0, 15.0]);
        assert_eq!(
            rect,
            [[10.0, 15.0], [20.0, 15.0], [20.0, 30.0], [10.0, 30.0]]
        );
        // Segment passing completely across the box with endpoints outside.
        assert!(segment_intersects_polygon([0.0, 22.0], [30.0, 22.0], &rect));
        // Segment completely disjoint.
        assert!(!segment_intersects_polygon([0.0, 0.0], [5.0, 5.0], &rect));
        // NaN guard.
        assert!(!segment_intersects_polygon(
            [f32::NAN, 22.0],
            [30.0, 22.0],
            &rect
        ));
    }

    #[test]
    fn affine_contract_matrix_matches_point_transform() {
        let tf = AffineTransform2D {
            pivot: [50.0, 30.0],
            translate: [12.5, -7.25],
            scale: [1.75, 0.85],
            angle_rad: FRAC_PI_2 * 0.4,
            allow_exceed_max_width: false,
        };
        let m = tf.to_contract_affine2d();
        let mut pts = [StrokePoint {
            x: 100.0,
            y: 25.0,
            width: 10.0,
            ..StrokePoint::default()
        }];
        let expected_x = m.a * pts[0].x + m.b * pts[0].y + m.tx;
        let expected_y = m.c * pts[0].x + m.d * pts[0].y + m.ty;
        apply_affine_to_stroke_points(&mut pts, tf);

        assert!((pts[0].x - expected_x).abs() < 1e-4);
        assert!((pts[0].y - expected_y).abs() < 1e-4);
    }

    #[test]
    fn partial_clip_selects_wide_stroke_edge_without_centerline_hit() {
        let wide_stroke = [
            StrokePoint {
                x: 0.0,
                y: 50.0,
                width: 40.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 0,
            },
            StrokePoint {
                x: 100.0,
                y: 50.0,
                width: 40.0,
                force: 0.5,
                tilt_packed: 0,
                dt_micros: 4_167,
            },
        ];
        let chunks =
            crate::spatial::index_stroke_chunks(42, 0, EntityKind::Handwriting, &wide_stroke);
        let index = PageSpatialIndex::bulk_load(chunks);

        // Lasso covers y in [60, 65] (top edge of the y in [30, 70] ribbon), missing centerline y=50.
        let edge_lasso = [[20.0, 60.0], [80.0, 60.0], [80.0, 65.0], [20.0, 65.0]];
        let cfg = LassoSelectionConfig {
            geometry: LassoGeometryMode::Freehand,
            filter: LassoFilterMask::all(),
            partial_clip: true,
        };
        let res = LassoEngine::select_entities(&index, &edge_lasso, cfg, |id| {
            (id == 42).then_some(wide_stroke.as_slice())
        });
        assert_eq!(res.selected_ids, vec![42]);
        assert_eq!(res.clipped_strokes.len(), 1);

        let clip = &res.clipped_strokes[0];
        assert_eq!(clip.stroke_id, 42);
        let inside_area: f64 = clip
            .inside_shapes
            .iter()
            .map(SlicedPolygonShape::net_area)
            .sum();
        let outside_area: f64 = clip
            .outside_shapes
            .iter()
            .map(SlicedPolygonShape::net_area)
            .sum();
        assert!(((inside_area - 300.0).abs() / 300.0) < 0.01);
        assert!(((outside_area - 3_700.0).abs() / 3_700.0) < 0.01);
    }

    #[test]
    fn aabb_only_multi_chunk_entity_not_blocked_by_first_chunk_miss() {
        // Concave U-polygon: notch covers x in (30, 70), y in (40, 100].
        let u_poly = [
            [0.0, 0.0],
            [100.0, 0.0],
            [100.0, 100.0],
            [70.0, 100.0],
            [70.0, 40.0],
            [30.0, 40.0],
            [30.0, 100.0],
            [0.0, 100.0],
        ];
        // Entity 77 has two AABB-only chunks (no StrokePoint lookup):
        // chunk 0 sits inside the concave notch (AABB hits U's envelope, narrow-phase misses),
        // chunk 1 sits inside the left arm of the U (narrow-phase hits).
        let index = PageSpatialIndex::bulk_load(vec![
            IndexedEntity::new(77, 0, 0, EntityKind::Tape, [40.0, 60.0], [60.0, 80.0]),
            IndexedEntity::new(77, 0, 1, EntityKind::Tape, [5.0, 5.0], [20.0, 20.0]),
        ]);
        let res =
            LassoEngine::select_entities(&index, &u_poly, LassoSelectionConfig::default(), |_| {
                None
            });
        assert_eq!(res.selected_ids, vec![77]);
        assert_eq!(res.selected_entities.len(), 1);
        assert_eq!(res.selected_entities[0].chunk_index, 1);
    }
}
