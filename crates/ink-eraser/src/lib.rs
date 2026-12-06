//! Vector polygon eraser (`i_overlay`) and `rstar` R*-Tree spatial index for hit-testing & lasso.
//!
//! Owned by Dev A (Imran). See `docs/specs/02_brushes_geometry_and_sandbox.md` (`T-011`).

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used)
)]

/// Eraser operating modes supported by the geometry engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EraserMode {
    WholeStroke,
    PrecisionPolygonSlice,
    HighlighterOnly,
}

/// Configuration for a single eraser sweep.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EraserConfig {
    pub mode: EraserMode,
    pub radius_pt: f32,
}

impl Default for EraserConfig {
    fn default() -> Self {
        Self {
            mode: EraserMode::PrecisionPolygonSlice,
            radius_pt: 12.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_eraser_is_precision_polygon_slice() {
        let cfg = EraserConfig::default();
        assert_eq!(cfg.mode, EraserMode::PrecisionPolygonSlice);
        assert!(cfg.radius_pt > 0.0);
    }
}
