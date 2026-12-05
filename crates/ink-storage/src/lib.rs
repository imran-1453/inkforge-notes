//! Local `SQLite` (`meta.sqlite` WAL + FTS5 + `LexoRank`), procedural paper templates & encrypted vault.
//!
//! Owned by Dev B (Süleyman). See `docs/specs/05_document_format_storage_and_undo.md` (`T-027`..`T-028`).

/// Exact ISO 216 paper dimensions in `PostScript` points (1 pt = 1/72 inch, zero 1-pt `MediaBox` bug).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaperDimensionsPt {
    pub width_pt: f32,
    pub height_pt: f32,
}

/// Standard ISO A4 dimensions in exact `PostScript` points (`595.28 x 841.89 pt`).
pub const ISO_A4_PT: PaperDimensionsPt = PaperDimensionsPt {
    width_pt: 595.28,
    height_pt: 841.89,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_a4_dimensions_are_exact() {
        assert!((ISO_A4_PT.width_pt - 595.28).abs() < 1e-3);
        assert!((ISO_A4_PT.height_pt - 841.89).abs() < 1e-3);
    }
}
