//! Unified brush engine, masking tape study brush, and 0-ms geometric shape/scribble detectors.
//!
//! Owned by Dev A (Imran). See `docs/specs/02_brushes_geometry_and_sandbox.md` (`T-007`..`T-010`).

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used)
)]

/// Canonical brush families supported by `InkForge` Notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum BrushKind {
    Fountain = 0,
    Ballpoint = 1,
    Technical = 2,
    Calligraphy = 3,
    GraphitePencil = 4,
    Highlighter = 5,
    Watercolor = 6,
    Dashed = 7,
    LaserPointer = 8,
    MaskingTape = 9,
}

impl BrushKind {
    /// Returns `true` when the brush requires dual-texture Porter-Duff compositing to prevent
    /// translucent alpha buildup on self-overlapping strokes.
    #[must_use]
    pub const fn uses_dual_texture_compositing(self) -> bool {
        matches!(self, Self::Highlighter | Self::Watercolor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlighter_uses_dual_texture_mode() {
        assert!(BrushKind::Highlighter.uses_dual_texture_compositing());
        assert!(!BrushKind::Fountain.uses_dual_texture_compositing());
    }
}
