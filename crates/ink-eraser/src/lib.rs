//! Vector polygon eraser (`i_overlay`), `rstar` R*-Tree spatial index, and lasso selection /
//! affine transform engine (`T-011`).
//!
//! Owned by Dev A (Imran). See `docs/specs/02_brushes_geometry_and_sandbox.md` (`T-011`) and
//! `docs/CONTRACTS.md` (§2.5 `EraserSplitDescriptorC`, §6 `Affine2D`, §8.3 `EraserPreferences` &
//! `LassoFilterMask`).

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used)
)]
#![deny(clippy::panic)]
#![warn(missing_docs)]

pub mod eraser;
pub mod lasso;
pub mod polygon_slice;
pub mod spatial;

pub use eraser::{
    effective_eraser_radius, prepare_clear_layer, ClearLayerPayload, EraserConfig,
    EraserContentFilter, EraserEngine, EraserMode, PrecisionEraseOutcome, PressureEraserState,
    SplitStrokePiece, SplitStrokeResult, AUTO_DESELECT_HINT_FLAG,
};
pub use lasso::{
    apply_affine_to_stroke_points, boxed_rect_to_polygon, point_in_polygon_even_odd,
    segment_intersects_polygon, AffineTransform2D, LassoEngine, LassoFilterFlags, LassoFilterMask,
    LassoGeometryMode, LassoSelectionConfig, LassoSelectionResult, PartialLassoClip,
    MAX_AFFINE_STROKE_WIDTH_PT, MIN_AFFINE_STROKE_WIDTH_PT,
};
pub use polygon_slice::{
    build_eraser_capsule, clip_stroke_polygon, signed_area_ring, slice_stroke_points_by_capsule,
    slice_stroke_polygon, stroke_points_to_ribbon_polygon, SlicedPolygonShape,
    DEGENERATE_SEGMENT_SQ_PT2, FIXED_POINT_SCALE, INTERSECTION_AREA_EPS_PT2, MIN_SLIVER_AREA_PT2,
};
pub use spatial::{
    index_stroke_chunks, EntityKind, IndexedEntity, PageSpatialIndex, STROKE_CHUNK_SIZE,
};
