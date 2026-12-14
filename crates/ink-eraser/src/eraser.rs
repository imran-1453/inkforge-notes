//! Vector eraser engine: modes, content filters, pressure-modulated radius state,
//! C-ABI split descriptor export, atomic layer clearing, and R*-Tree accelerated erasing.

use ink_contracts::{
    stroke_id_to_u64_pair, EraserSplitDescriptorC, StrokePoint, ERASER_FLAG_SPLIT_REPLACEMENT,
    ERASER_FLAG_WHOLE_REMOVED,
};

use crate::polygon_slice::{
    build_eraser_capsule, slice_stroke_points_by_capsule, slice_stroke_polygon,
    stroke_points_to_ribbon_polygon, SlicedPolygonShape,
};
use crate::spatial::{EntityKind, PageSpatialIndex};

/// Bit 12 (`AUTO_DESELECT_HINT`) on `BrushConfigC::flags` (`CONTRACTS.md` §2.5):
/// hints to the editor UI that the eraser should return to the previous pen after one stroke.
pub const AUTO_DESELECT_HINT_FLAG: u32 = 1 << 12;

/// Operating mode of the vector eraser.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum EraserMode {
    /// Whole-stroke removal on capsule contact.
    Stroke,
    /// Precision `i_overlay` polygon slicing (`OverlayRule::Difference`, `FillRule::NonZero`).
    Precision,
    /// Freehand lasso area eraser.
    Lasso,
}

/// Two-channel content filter matching cold-path `EraserPreferences` (`CONTRACTS.md` §8.3).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct EraserContentFilter {
    /// When `true`, only [`EntityKind::Highlighter`] strokes may be erased.
    pub erase_highlighter_only: bool,
    /// When `true`, [`EntityKind::Tape`] masking tapes may be erased; default `false` protects them.
    pub erase_masking_tapes: bool,
}

impl EraserContentFilter {
    /// Returns `true` if this filter permits erasing an entity of `kind`.
    #[must_use]
    pub const fn allows(self, kind: EntityKind) -> bool {
        if self.erase_highlighter_only {
            return matches!(kind, EntityKind::Highlighter);
        }
        match kind {
            EntityKind::Handwriting | EntityKind::Highlighter => true,
            EntityKind::Tape => self.erase_masking_tapes,
            EntityKind::TextFrame | EntityKind::Image => false,
        }
    }
}

/// Active configuration for [`EraserEngine`] and [`PressureEraserState`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct EraserConfig {
    /// Active eraser operating mode.
    pub mode: EraserMode,
    /// Base eraser radius in page points (`pt`).
    pub radius_pt: f32,
    /// Content filter restricting which [`EntityKind`]s can be erased.
    pub filter: EraserContentFilter,
    /// Whether lifting the eraser hints returning to the previous writing tool.
    pub auto_deselect_after_use: bool,
    /// Whether stylus force dynamically modulates eraser radius.
    pub pressure_sensitive: bool,
}

impl Default for EraserConfig {
    fn default() -> Self {
        Self {
            mode: EraserMode::Precision,
            radius_pt: 12.0,
            filter: EraserContentFilter::default(),
            auto_deselect_after_use: false,
            pressure_sensitive: true,
        }
    }
}

/// Computes pressure-modulated eraser radius: `r_base * clamp(0.60 + 0.90 * force, 0.50, 1.60)`.
///
/// Returns `0.0` if `base_radius_pt` is non-finite or `<= 0.0`. If `force` is `NaN`, falls back
/// to multiplier `1.0` (`base_radius_pt`).
#[must_use]
pub fn effective_eraser_radius(base_radius_pt: f32, force: f32) -> f32 {
    if !base_radius_pt.is_finite() || base_radius_pt <= 0.0 {
        return 0.0;
    }
    let mul = if force.is_nan() {
        1.0
    } else {
        (0.60 + 0.90 * force).clamp(0.50, 1.60)
    };
    let scaled = f64::from(base_radius_pt) * f64::from(mul);
    if scaled >= f64::from(f32::MAX) {
        f32::MAX
    } else {
        let out = scaled as f32;
        if out.is_finite() {
            out
        } else {
            f32::MAX
        }
    }
}

/// Stateful tracker for a single pressure-sensitive eraser gesture (`begin` -> `move_to`* -> `end`).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PressureEraserState {
    config: EraserConfig,
    active: bool,
    last_pos: Option<[f32; 2]>,
    current_radius: f32,
}

impl PressureEraserState {
    /// Creates a new idle pressure-eraser state from `cfg`.
    #[must_use]
    pub fn new(cfg: EraserConfig) -> Self {
        let base_radius = sanitize_radius(cfg.radius_pt);
        Self {
            config: cfg,
            active: false,
            last_pos: None,
            current_radius: base_radius,
        }
    }

    /// Starts an eraser gesture at `pos` with stylus `force`.
    pub fn begin(&mut self, pos: [f32; 2], force: f32) {
        let [px, py] = pos;
        if !px.is_finite() || !py.is_finite() {
            self.active = false;
            self.last_pos = None;
            return;
        }
        self.current_radius = self.compute_radius(force);
        self.active = true;
        self.last_pos = Some(pos);
    }

    /// Advances the gesture to `pos` with stylus `force`, returning `(p0, p1, effective_radius_pt)`.
    ///
    /// Returns `None` if no gesture is active, `pos` contains non-finite coordinates, or the
    /// computed radius is `<= 0.0`.
    pub fn move_to(&mut self, pos: [f32; 2], force: f32) -> Option<([f32; 2], [f32; 2], f32)> {
        let [px, py] = pos;
        if !self.active || !px.is_finite() || !py.is_finite() {
            return None;
        }
        let radius = self.compute_radius(force);
        self.current_radius = radius;
        let prev = self.last_pos.replace(pos)?;
        (radius.is_finite() && radius > 0.0).then_some((prev, pos, radius))
    }

    /// Ends the eraser gesture and returns `auto_deselect_after_use`.
    pub fn end(&mut self) -> bool {
        self.active = false;
        self.last_pos = None;
        self.config.auto_deselect_after_use
    }

    /// Returns the most recently computed effective eraser radius in page points.
    #[must_use]
    pub const fn current_radius_pt(&self) -> f32 {
        self.current_radius
    }

    /// Resets the gesture state back to idle and restores the base radius.
    pub fn reset(&mut self) {
        self.active = false;
        self.last_pos = None;
        self.current_radius = sanitize_radius(self.config.radius_pt);
    }

    fn compute_radius(&self, force: f32) -> f32 {
        if self.config.pressure_sensitive {
            effective_eraser_radius(self.config.radius_pt, force)
        } else {
            sanitize_radius(self.config.radius_pt)
        }
    }
}

/// Outcome of precision polygon slicing against a single stroke.
#[derive(Clone, Debug, PartialEq)]
pub struct PrecisionEraseOutcome {
    /// Identifier of the tested stroke.
    pub stroke_id: u64,
    /// Whether the eraser actually altered the stroke geometry.
    pub did_intersect: bool,
    /// Surviving vector polygons (empty when the stroke was completely erased).
    pub remaining_shapes: Vec<SlicedPolygonShape>,
}

/// A single replacement sub-stroke generated when precision erasing splits a stroke.
#[derive(Clone, Debug, PartialEq)]
pub struct SplitStrokePiece {
    /// Newly allocated identifier for the surviving sub-stroke.
    pub stroke_id: u64,
    /// Surviving polyline control points for this piece.
    pub points: Vec<StrokePoint>,
    /// Optional closed CCW ribbon polygon synthesized from `points`.
    pub polygon: Option<SlicedPolygonShape>,
}

/// Atomic split outcome for a stroke erased by precision slicing, ready for C-ABI/Undo/CRDT export.
#[derive(Clone, Debug, PartialEq)]
pub struct SplitStrokeResult {
    /// Identifier of the original stroke that was modified or removed.
    pub removed_stroke_id: u64,
    /// Owning page layer identifier.
    pub layer_id: u32,
    /// `true` when the entire stroke was erased with no surviving pieces.
    pub whole_removed: bool,
    /// Remaining `i_overlay` sliced polygons (including holes where applicable).
    pub remaining_polygons: Vec<SlicedPolygonShape>,
    /// Replacement sub-stroke polylines emitted for C-ABI & CRDT `SplitByEraser`.
    pub replacement_strokes: Vec<SplitStrokePiece>,
}

impl SplitStrokeResult {
    /// Serializes this split result into flat C-ABI [`EraserSplitDescriptorC`] descriptors and a
    /// contiguous [`StrokePoint`] buffer matching `docs/CONTRACTS.md` §2.5.
    pub fn to_c_descriptors(
        &self,
        out_descriptors: &mut Vec<EraserSplitDescriptorC>,
        out_points: &mut Vec<StrokePoint>,
    ) {
        let (removed_id_lo, removed_id_hi) =
            stroke_id_to_u64_pair(u128::from(self.removed_stroke_id).to_be_bytes());

        if self.whole_removed
            || (self.replacement_strokes.is_empty() && self.remaining_polygons.is_empty())
        {
            out_descriptors.push(EraserSplitDescriptorC {
                removed_id_lo,
                removed_id_hi,
                replacement_id_lo: 0,
                replacement_id_hi: 0,
                first_point_offset: 0,
                point_count: 0,
                flags: ERASER_FLAG_WHOLE_REMOVED,
                reserved: 0,
            });
            return;
        }

        if self.replacement_strokes.is_empty() {
            // Polygon-only edge shave (`!whole_removed && !remaining_polygons.is_empty()`):
            // do not emit a bogus whole-removed tombstone.
            return;
        }

        for piece in &self.replacement_strokes {
            let (replacement_id_lo, replacement_id_hi) =
                stroke_id_to_u64_pair(u128::from(piece.stroke_id).to_be_bytes());
            let first_point_offset = u32::try_from(out_points.len()).unwrap_or(u32::MAX);
            let point_count = u32::try_from(piece.points.len()).unwrap_or(u32::MAX);
            out_points.extend_from_slice(&piece.points);
            out_descriptors.push(EraserSplitDescriptorC {
                removed_id_lo,
                removed_id_hi,
                replacement_id_lo,
                replacement_id_hi,
                first_point_offset,
                point_count,
                flags: ERASER_FLAG_SPLIT_REPLACEMENT,
                reserved: 0,
            });
        }
    }
}

/// Atomic undo payload produced by [`prepare_clear_layer`] (`T-022` / `T-026`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClearLayerPayload {
    /// Layer identifier that was cleared.
    pub layer_id: u32,
    /// Sorted, deduplicated IDs of removed handwriting and highlighter strokes.
    pub removed_stroke_ids: Vec<u64>,
    /// Sorted, deduplicated IDs of removed masking tapes (non-empty only when `include_tapes`).
    pub removed_tape_ids: Vec<u64>,
}

/// Atomically removes eligible strokes (and optionally masking tapes) on `layer_id` from `index`
/// and returns a deterministic [`ClearLayerPayload`] for single-step Undo/Redo.
pub fn prepare_clear_layer(
    index: &mut PageSpatialIndex,
    layer_id: u32,
    include_tapes: bool,
) -> ClearLayerPayload {
    let removed = index.remove_layer_entities(layer_id, include_tapes);
    let mut removed_stroke_ids = Vec::new();
    let mut removed_tape_ids = Vec::new();

    for entity in removed {
        match entity.kind {
            EntityKind::Handwriting | EntityKind::Highlighter => {
                removed_stroke_ids.push(entity.id);
            }
            EntityKind::Tape => {
                if include_tapes {
                    removed_tape_ids.push(entity.id);
                }
            }
            EntityKind::TextFrame | EntityKind::Image => {}
        }
    }

    removed_stroke_ids.sort_unstable();
    removed_stroke_ids.dedup();
    removed_tape_ids.sort_unstable();
    removed_tape_ids.dedup();

    ClearLayerPayload {
        layer_id,
        removed_stroke_ids,
        removed_tape_ids,
    }
}

/// High-level R*-Tree accelerated vector eraser engine.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct EraserEngine {
    config: EraserConfig,
}

impl Default for EraserEngine {
    fn default() -> Self {
        Self::new(EraserConfig::default())
    }
}

impl EraserEngine {
    /// Creates an [`EraserEngine`] with the supplied configuration.
    #[must_use]
    pub const fn new(config: EraserConfig) -> Self {
        Self { config }
    }

    /// Returns the active [`EraserConfig`].
    #[must_use]
    pub const fn config(&self) -> EraserConfig {
        self.config
    }

    /// Updates the active [`EraserConfig`].
    pub fn set_config(&mut self, config: EraserConfig) {
        self.config = config;
    }

    /// Erases all whole entities intersecting capsule `(p0, p1, radius_pt)` permitted by
    /// `self.config.filter`, removing all of their chunks from `index` and returning their sorted
    /// unique IDs.
    pub fn erase_whole_stroke_capsule(
        &self,
        index: &mut PageSpatialIndex,
        p0: [f32; 2],
        p1: [f32; 2],
        radius_pt: f32,
    ) -> Vec<u64> {
        let candidates = index.query_capsule(p0, p1, radius_pt);
        let mut ids: Vec<u64> = candidates
            .into_iter()
            .filter(|entity| self.config.filter.allows(entity.kind))
            .map(|entity| entity.id)
            .collect();
        ids.sort_unstable();
        ids.dedup();

        for &id in &ids {
            let _ = index.remove_by_id(id);
        }
        ids
    }

    /// Runs precision `i_overlay` polygon slicing against all filter-matching entities near
    /// capsule `(p0, p1, radius_pt)`.
    ///
    /// Only strokes whose geometry actually changed (`did_intersect == true`) are returned.
    pub fn erase_precision_capsule<F>(
        &self,
        index: &PageSpatialIndex,
        p0: [f32; 2],
        p1: [f32; 2],
        radius_pt: f32,
        mut get_shapes: F,
    ) -> Vec<PrecisionEraseOutcome>
    where
        F: FnMut(u64) -> Option<Vec<SlicedPolygonShape>>,
    {
        let capsule = build_eraser_capsule(p0, p1, radius_pt);
        if capsule.is_empty() {
            return Vec::new();
        }

        let candidates = index.query_capsule(p0, p1, radius_pt);
        let mut ids: Vec<u64> = candidates
            .into_iter()
            .filter(|entity| self.config.filter.allows(entity.kind))
            .map(|entity| entity.id)
            .collect();
        ids.sort_unstable();
        ids.dedup();

        let mut outcomes = Vec::new();
        for stroke_id in ids {
            let Some(shapes) = get_shapes(stroke_id) else {
                continue;
            };
            let (did_intersect, remaining_shapes) = slice_stroke_polygon(&shapes, &capsule);
            if did_intersect {
                outcomes.push(PrecisionEraseOutcome {
                    stroke_id,
                    did_intersect,
                    remaining_shapes,
                });
            }
        }
        outcomes
    }

    /// Runs precision capsule erasing on `StrokePoint` polylines and ribbon polygons, returning
    /// C-ABI / CRDT-ready [`SplitStrokeResult`] entries for all intersecting strokes.
    pub fn erase_precision_stroke_points<F, G>(
        &self,
        index: &PageSpatialIndex,
        p0: [f32; 2],
        p1: [f32; 2],
        radius_pt: f32,
        mut get_points: F,
        mut alloc_stroke_id: G,
    ) -> Vec<SplitStrokeResult>
    where
        F: FnMut(u64) -> Option<Vec<StrokePoint>>,
        G: FnMut() -> u64,
    {
        let capsule = build_eraser_capsule(p0, p1, radius_pt);
        if capsule.is_empty() {
            return Vec::new();
        }

        let candidates = index.query_capsule(p0, p1, radius_pt);
        let mut targets: Vec<(u64, u32)> = candidates
            .into_iter()
            .filter(|entity| self.config.filter.allows(entity.kind))
            .map(|entity| (entity.id, entity.layer_id))
            .collect();
        targets.sort_unstable_by_key(|&(id, _)| id);
        targets.dedup_by_key(|item| item.0);

        let mut results = Vec::new();
        for (stroke_id, layer_id) in targets {
            let Some(points) = get_points(stroke_id) else {
                continue;
            };
            let (points_hit, piece_lists) =
                slice_stroke_points_by_capsule(&points, p0, p1, radius_pt);
            let (poly_hit, remaining_polygons) = match stroke_points_to_ribbon_polygon(&points) {
                Some(ribbon) => slice_stroke_polygon(&[ribbon], &capsule),
                None => (false, Vec::new()),
            };
            if !points_hit && !poly_hit {
                continue;
            }

            let mut replacement_strokes = Vec::new();
            if points_hit {
                for piece_pts in piece_lists {
                    let new_id = alloc_stroke_id();
                    let polygon = stroke_points_to_ribbon_polygon(&piece_pts);
                    replacement_strokes.push(SplitStrokePiece {
                        stroke_id: new_id,
                        points: piece_pts,
                        polygon,
                    });
                }
            }

            let whole_removed = replacement_strokes.is_empty() && remaining_polygons.is_empty();
            results.push(SplitStrokeResult {
                removed_stroke_id: stroke_id,
                layer_id,
                whole_removed,
                remaining_polygons,
                replacement_strokes,
            });
        }

        results
    }

    /// Erases the interior of `lasso_polygon` from all filter-matching candidate shapes in `index`.
    ///
    /// Uses `index.query_aabb` as the R*-Tree broad-phase before running `slice_stroke_polygon`.
    pub fn erase_lasso_area<F>(
        &self,
        index: &PageSpatialIndex,
        lasso_polygon: &[[f32; 2]],
        mut get_shapes: F,
    ) -> Vec<PrecisionEraseOutcome>
    where
        F: FnMut(u64) -> Option<Vec<SlicedPolygonShape>>,
    {
        let Some((min_pt, max_pt)) = polygon_aabb(lasso_polygon) else {
            return Vec::new();
        };

        let candidates = index.query_aabb(min_pt, max_pt);
        let mut ids: Vec<u64> = candidates
            .into_iter()
            .filter(|entity| self.config.filter.allows(entity.kind))
            .map(|entity| entity.id)
            .collect();
        ids.sort_unstable();
        ids.dedup();

        let mut outcomes = Vec::new();
        for stroke_id in ids {
            let Some(shapes) = get_shapes(stroke_id) else {
                continue;
            };
            let (did_intersect, remaining_shapes) = slice_stroke_polygon(&shapes, lasso_polygon);
            if did_intersect {
                outcomes.push(PrecisionEraseOutcome {
                    stroke_id,
                    did_intersect,
                    remaining_shapes,
                });
            }
        }
        outcomes
    }
}

fn sanitize_radius(radius_pt: f32) -> f32 {
    if radius_pt.is_finite() && radius_pt > 0.0 {
        radius_pt
    } else {
        0.0
    }
}

fn polygon_aabb(poly: &[[f32; 2]]) -> Option<([f32; 2], [f32; 2])> {
    if poly.len() < 3 {
        return None;
    }
    let (&[x0, y0], rest) = poly.split_first()?;
    if !x0.is_finite() || !y0.is_finite() {
        return None;
    }
    let mut min_x = x0;
    let mut min_y = y0;
    let mut max_x = x0;
    let mut max_y = y0;
    for &[px, py] in rest {
        if !px.is_finite() || !py.is_finite() {
            return None;
        }
        min_x = min_x.min(px);
        min_y = min_y.min(py);
        max_x = max_x.max(px);
        max_y = max_y.max(py);
    }
    Some(([min_x, min_y], [max_x, max_y]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spatial::{index_stroke_chunks, IndexedEntity};

    fn pt(x: f32, y: f32, width: f32) -> StrokePoint {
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
    fn content_filter_isolates_highlighter_and_tapes() {
        let default_f = EraserContentFilter::default();
        assert!(default_f.allows(EntityKind::Handwriting));
        assert!(default_f.allows(EntityKind::Highlighter));
        assert!(!default_f.allows(EntityKind::Tape));
        assert!(!default_f.allows(EntityKind::TextFrame));
        assert!(!default_f.allows(EntityKind::Image));

        let hl_only = EraserContentFilter {
            erase_highlighter_only: true,
            erase_masking_tapes: true,
        };
        assert!(!hl_only.allows(EntityKind::Handwriting));
        assert!(hl_only.allows(EntityKind::Highlighter));
        assert!(!hl_only.allows(EntityKind::Tape));
        assert!(!hl_only.allows(EntityKind::TextFrame));
        assert!(!hl_only.allows(EntityKind::Image));

        let with_tapes = EraserContentFilter {
            erase_highlighter_only: false,
            erase_masking_tapes: true,
        };
        assert!(with_tapes.allows(EntityKind::Handwriting));
        assert!(with_tapes.allows(EntityKind::Highlighter));
        assert!(with_tapes.allows(EntityKind::Tape));
        assert!(!with_tapes.allows(EntityKind::TextFrame));
        assert!(!with_tapes.allows(EntityKind::Image));
    }

    #[test]
    fn pressure_radius_and_auto_deselect_state_machine() {
        assert_eq!(AUTO_DESELECT_HINT_FLAG, 1 << 12);
        assert!((effective_eraser_radius(10.0, 0.0) - 6.0).abs() < 1e-5);
        assert!((effective_eraser_radius(10.0, 1.0) - 15.0).abs() < 1e-5);
        assert!((effective_eraser_radius(10.0, 2.0) - 16.0).abs() < 1e-5);
        assert!((effective_eraser_radius(10.0, -1.0) - 5.0).abs() < 1e-5);
        assert!((effective_eraser_radius(10.0, f32::NAN) - 10.0).abs() < 1e-5);
        assert_eq!(effective_eraser_radius(-4.0, 0.5), 0.0);
        let max_r = effective_eraser_radius(f32::MAX, 1.0);
        assert!(max_r.is_finite());
        assert_eq!(max_r, f32::MAX);

        let max_cfg = EraserConfig {
            radius_pt: f32::MAX,
            pressure_sensitive: true,
            ..EraserConfig::default()
        };
        let mut max_st = PressureEraserState::new(max_cfg);
        max_st.begin([0.0, 0.0], 1.0);
        let (_, _, moved_r) = max_st
            .move_to([10.0, 0.0], 1.0)
            .expect("finite clamped radius");
        assert!(moved_r.is_finite());
        assert_eq!(moved_r, f32::MAX);

        let cfg = EraserConfig {
            auto_deselect_after_use: true,
            pressure_sensitive: true,
            radius_pt: 10.0,
            ..EraserConfig::default()
        };
        let mut st = PressureEraserState::new(cfg);
        assert!(st.move_to([5.0, 5.0], 0.5).is_none());
        st.begin([0.0, 0.0], 0.0);
        assert!((st.current_radius_pt() - 6.0).abs() < 1e-5);
        let seg = st.move_to([20.0, 0.0], 1.0).expect("active move");
        assert_eq!(seg.0, [0.0, 0.0]);
        assert_eq!(seg.1, [20.0, 0.0]);
        assert!((seg.2 - 15.0).abs() < 1e-5);
        assert!(st.end());
        assert!(st.move_to([30.0, 0.0], 0.5).is_none());

        st.begin([1.0, 1.0], 1.0);
        st.reset();
        assert!((st.current_radius_pt() - 10.0).abs() < 1e-5);
        assert!(st.move_to([2.0, 2.0], 0.5).is_none());
    }

    #[test]
    fn prepare_clear_layer_is_atomic_and_layer_isolated() {
        let mut idx = PageSpatialIndex::bulk_load(vec![
            IndexedEntity::new(10, 1, 0, EntityKind::Handwriting, [0.0, 0.0], [10.0, 10.0]),
            IndexedEntity::new(10, 1, 1, EntityKind::Handwriting, [10.0, 0.0], [20.0, 10.0]),
            IndexedEntity::new(11, 1, 0, EntityKind::Highlighter, [0.0, 20.0], [20.0, 30.0]),
            IndexedEntity::new(12, 1, 0, EntityKind::Tape, [0.0, 40.0], [20.0, 50.0]),
            IndexedEntity::new(13, 1, 0, EntityKind::TextFrame, [0.0, 60.0], [20.0, 70.0]),
            IndexedEntity::new(14, 1, 0, EntityKind::Image, [0.0, 80.0], [20.0, 90.0]),
            IndexedEntity::new(20, 2, 0, EntityKind::Handwriting, [0.0, 0.0], [20.0, 20.0]),
        ]);

        let payload_no_tapes = prepare_clear_layer(&mut idx, 1, false);
        assert_eq!(payload_no_tapes.layer_id, 1);
        assert_eq!(payload_no_tapes.removed_stroke_ids, vec![10, 11]);
        assert_eq!(payload_no_tapes.removed_tape_ids.len(), 0);
        assert_eq!(idx.len(), 4);

        let payload_tapes = prepare_clear_layer(&mut idx, 1, true);
        assert_eq!(payload_tapes.removed_stroke_ids.len(), 0);
        assert_eq!(payload_tapes.removed_tape_ids, vec![12]);
        assert_eq!(idx.len(), 3);
    }

    #[test]
    fn whole_stroke_and_precision_and_lasso_erasing() {
        let pts = vec![pt(0.0, 50.0, 8.0), pt(100.0, 50.0, 8.0)];
        let poly = stroke_points_to_ribbon_polygon(&pts).expect("ribbon");
        let mut idx =
            PageSpatialIndex::bulk_load(index_stroke_chunks(42, 3, EntityKind::Handwriting, &pts));
        idx.insert(IndexedEntity::new(
            99,
            3,
            0,
            EntityKind::Tape,
            [45.0, 45.0],
            [55.0, 55.0],
        ));

        let engine = EraserEngine::default();
        let outcomes =
            engine.erase_precision_capsule(&idx, [50.0, 0.0], [50.0, 100.0], 10.0, |id| {
                (id == 42).then(|| vec![poly.clone()])
            });
        assert_eq!(outcomes.len(), 1);
        assert_eq!(outcomes[0].stroke_id, 42);
        assert!(outcomes[0].did_intersect);
        assert_eq!(outcomes[0].remaining_shapes.len(), 2);

        let mut next_id = 1_000_u64;
        let splits = engine.erase_precision_stroke_points(
            &idx,
            [50.0, 0.0],
            [50.0, 100.0],
            10.0,
            |id| (id == 42).then(|| pts.clone()),
            || {
                let id = next_id;
                next_id += 1;
                id
            },
        );
        assert_eq!(splits.len(), 1);
        assert_eq!(splits[0].removed_stroke_id, 42);
        assert_eq!(splits[0].layer_id, 3);
        assert!(!splits[0].whole_removed);
        assert_eq!(splits[0].replacement_strokes.len(), 2);

        let mut descs = Vec::new();
        let mut flat_pts = Vec::new();
        splits[0].to_c_descriptors(&mut descs, &mut flat_pts);
        assert_eq!(descs.len(), 2);
        assert_eq!(descs[0].removed_id_lo, 42);
        assert_eq!(descs[0].removed_id_hi, 0);
        assert_eq!(descs[0].replacement_id_lo, 1_000);
        assert_eq!(descs[0].flags, ERASER_FLAG_SPLIT_REPLACEMENT);
        assert_eq!(descs[1].replacement_id_lo, 1_001);
        assert_eq!(
            flat_pts.len(),
            (descs[0].point_count + descs[1].point_count) as usize
        );

        let whole_splits = engine.erase_precision_stroke_points(
            &idx,
            [50.0, 50.0],
            [50.0, 50.0],
            100.0,
            |id| (id == 42).then(|| pts.clone()),
            || 9_999,
        );
        assert_eq!(whole_splits.len(), 1);
        assert!(whole_splits[0].whole_removed);
        let mut whole_descs = Vec::new();
        let mut whole_pts = Vec::new();
        whole_splits[0].to_c_descriptors(&mut whole_descs, &mut whole_pts);
        assert_eq!(whole_descs.len(), 1);
        assert_eq!(whole_descs[0].flags, ERASER_FLAG_WHOLE_REMOVED);
        assert_eq!(whole_descs[0].replacement_id_lo, 0);
        assert_eq!(whole_descs[0].point_count, 0);
        assert_eq!(whole_pts.len(), 0);

        let lasso_poly = vec![[20.0, 0.0], [80.0, 0.0], [80.0, 100.0], [20.0, 100.0]];
        let lasso_out = engine.erase_lasso_area(&idx, &lasso_poly, |id| {
            (id == 42).then(|| vec![poly.clone()])
        });
        assert_eq!(lasso_out.len(), 1);
        assert_eq!(lasso_out[0].remaining_shapes.len(), 2);

        let removed = engine.erase_whole_stroke_capsule(&mut idx, [50.0, 0.0], [50.0, 100.0], 10.0);
        assert_eq!(removed, vec![42]);
        assert_eq!(idx.len(), 1);
    }

    #[test]
    fn wide_stroke_edge_shave_does_not_emit_bogus_whole_removed_tombstone() {
        let wide_pts = vec![pt(0.0, 50.0, 40.0), pt(100.0, 50.0, 40.0)];
        let idx = PageSpatialIndex::bulk_load(index_stroke_chunks(
            77,
            2,
            EntityKind::Handwriting,
            &wide_pts,
        ));
        let engine = EraserEngine::default();
        // Eraser at y=62 with r=6 reaches y=[56, 68], shaving the top edge of w=40 (y=[30, 70])
        // without intersecting the centerline at y=50.
        let splits = engine.erase_precision_stroke_points(
            &idx,
            [50.0, 62.0],
            [50.0, 62.0],
            6.0,
            |id| (id == 77).then(|| wide_pts.clone()),
            || 5_000,
        );
        assert_eq!(splits.len(), 1);
        assert!(!splits[0].whole_removed);
        assert_ne!(splits[0].remaining_polygons.len(), 0);
        assert_eq!(splits[0].replacement_strokes.len(), 0);

        let mut descs = Vec::new();
        let mut flat_pts = Vec::new();
        splits[0].to_c_descriptors(&mut descs, &mut flat_pts);
        assert_eq!(
            descs.len(),
            0,
            "polygon-only edge shave must not emit ERASER_FLAG_WHOLE_REMOVED"
        );
        assert_eq!(flat_pts.len(), 0);
    }
}
