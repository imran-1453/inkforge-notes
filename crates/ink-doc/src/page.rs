//! Page record (`pages/p{id}.v{gen}.lpage`), layer schema, canonical [`PdfPagePointer`], and health reports.

use serde::{Deserialize, Serialize};

use crate::error::DocError;
use crate::manifest::{is_safe_id, is_valid_sha256_hex, LayerId, PageId, Sha256Hex};

/// Canonical content-addressed PDF page pointer re-exported directly from `ink-contracts`.
///
/// Serializes strictly in `snake_case` (`pdf_hash`, `page_index`) per `docs/CONTRACTS.md` §5.3.
pub use ink_contracts::PdfPagePointer;

/// Per-page metadata and layer manifest stored under `pages/p{id}.v{gen}.lpage`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageRecord {
    pub id: PageId,
    pub width_pt: f32,
    pub height_pt: f32,
    /// Page rotation in degrees; must be one of `0`, `90`, `180`, or `270`.
    pub rotation_deg: u16,
    pub template_override: Option<serde_json::Value>,
    pub pdf_pointer: Option<PdfPagePointer>,
    /// Extended margins in points: `[left, top, right, bottom]`.
    pub expand_margins_pt: [f32; 4],
    pub layers: Vec<LayerRecord>,
    pub attachment_chunk: Option<Sha256Hex>,
    /// Persistence integrity guard: must equal the sum of layer stroke counts on read-back.
    pub stroke_count_before_saving: u32,
    pub ocr_dirty: bool,
    pub edited_at_ms: i64,
}

/// Single drawing layer inside a [`PageRecord`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerRecord {
    pub id: LayerId,
    pub name: String,
    pub visible: bool,
    pub locked: bool,
    /// Layer opacity in `[0.0, 1.0]`.
    pub opacity: f32,
    pub stroke_chunk: Option<Sha256Hex>,
    pub stroke_count: u32,
}

/// Package-wide integrity verification report returned by `LnotePackager::verify_health`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageHealthReport {
    pub healthy: bool,
    pub missing_pages: Vec<PageId>,
    pub missing_chunks: Vec<Sha256Hex>,
    pub missing_pdfs: Vec<Sha256Hex>,
    /// Mismatches recorded as `(page_id, expected_stroke_count, actual_stroke_count)`.
    pub stroke_count_mismatches: Vec<(PageId, u32, u32)>,
    pub orphan_chunks: Vec<Sha256Hex>,
}

impl PageRecord {
    /// Computes the saturating sum of `stroke_count` across all layers on this page.
    #[must_use]
    pub fn total_stroke_count(&self) -> u32 {
        self.layers
            .iter()
            .fold(0u32, |acc, layer| acc.saturating_add(layer.stroke_count))
    }

    /// Validates page geometry, rotation, layer opacities, content-addressed hashes, and safe `id`.
    pub fn validate(&self) -> Result<(), DocError> {
        if !is_safe_id(&self.id) {
            return Err(DocError::MalformedPage(
                self.id.clone(),
                "page id must be non-empty and free of path separators or '..'".to_string(),
            ));
        }

        if !self.width_pt.is_finite() || self.width_pt <= 0.0 {
            return Err(DocError::MalformedPage(
                self.id.clone(),
                format!("widthPt must be finite and > 0, got {}", self.width_pt),
            ));
        }

        if !self.height_pt.is_finite() || self.height_pt <= 0.0 {
            return Err(DocError::MalformedPage(
                self.id.clone(),
                format!("heightPt must be finite and > 0, got {}", self.height_pt),
            ));
        }

        if !matches!(self.rotation_deg, 0 | 90 | 180 | 270) {
            return Err(DocError::MalformedPage(
                self.id.clone(),
                format!(
                    "rotationDeg must be one of {{0, 90, 180, 270}}, got {}",
                    self.rotation_deg
                ),
            ));
        }

        if !self.expand_margins_pt.iter().all(|m| m.is_finite()) {
            return Err(DocError::MalformedPage(
                self.id.clone(),
                "expandMarginsPt must contain only finite values".to_string(),
            ));
        }

        if let Some(ref ptr) = self.pdf_pointer {
            if !is_valid_sha256_hex(&ptr.pdf_hash) {
                return Err(DocError::MalformedPage(
                    self.id.clone(),
                    format!("invalid pdfPointer.pdf_hash '{}'", ptr.pdf_hash),
                ));
            }
        }

        if let Some(ref hash) = self.attachment_chunk {
            if !is_valid_sha256_hex(hash) {
                return Err(DocError::MalformedPage(
                    self.id.clone(),
                    format!("invalid attachmentChunk '{hash}'"),
                ));
            }
        }

        let mut checked_strokes: u32 = 0;
        for layer in &self.layers {
            if !layer.opacity.is_finite() || !(0.0..=1.0).contains(&layer.opacity) {
                return Err(DocError::MalformedPage(
                    self.id.clone(),
                    format!(
                        "layer '{}' opacity must be in [0.0, 1.0], got {}",
                        layer.id, layer.opacity
                    ),
                ));
            }
            if let Some(ref hash) = layer.stroke_chunk {
                if !is_valid_sha256_hex(hash) {
                    return Err(DocError::MalformedPage(
                        self.id.clone(),
                        format!("layer '{}' has invalid strokeChunk '{hash}'", layer.id),
                    ));
                }
            }
            checked_strokes = checked_strokes
                .checked_add(layer.stroke_count)
                .ok_or_else(|| {
                    DocError::MalformedPage(
                        self.id.clone(),
                        "total layer stroke count overflows u32".to_string(),
                    )
                })?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_HASH: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    fn sample_page() -> PageRecord {
        PageRecord {
            id: "01JPAGE0000000000000000001".to_string(),
            width_pt: 595.0,
            height_pt: 842.0,
            rotation_deg: 0,
            template_override: None,
            pdf_pointer: Some(PdfPagePointer {
                pdf_hash: SAMPLE_HASH.to_string(),
                page_index: 0,
            }),
            expand_margins_pt: [0.0, 0.0, 0.0, 0.0],
            layers: vec![
                LayerRecord {
                    id: "layer-1".to_string(),
                    name: "Ink".to_string(),
                    visible: true,
                    locked: false,
                    opacity: 1.0,
                    stroke_chunk: Some(SAMPLE_HASH.to_string()),
                    stroke_count: 15,
                },
                LayerRecord {
                    id: "layer-2".to_string(),
                    name: "Highlights".to_string(),
                    visible: true,
                    locked: false,
                    opacity: 0.4,
                    stroke_chunk: None,
                    stroke_count: 5,
                },
            ],
            attachment_chunk: None,
            stroke_count_before_saving: 20,
            ocr_dirty: true,
            edited_at_ms: 1_765_000_002_000,
        }
    }

    #[test]
    fn page_record_roundtrips_with_canonical_snake_case_pdf_pointer() {
        let page = sample_page();
        assert!(page.validate().is_ok());
        assert_eq!(page.total_stroke_count(), 20);

        let value = serde_json::to_value(&page).expect("serialize page");
        assert_eq!(value["widthPt"], 595.0);
        assert_eq!(value["rotationDeg"], 0);
        assert_eq!(value["strokeCountBeforeSaving"], 20);
        assert_eq!(value["pdfPointer"]["pdf_hash"], SAMPLE_HASH);
        assert_eq!(value["pdfPointer"]["page_index"], 0);
        assert!(value["pdfPointer"].get("pdfHash").is_none());
        assert!(value["pdfPointer"].get("pageIndex").is_none());

        let roundtrip: PageRecord = serde_json::from_value(value).expect("deserialize page");
        assert_eq!(roundtrip, page);
    }

    #[test]
    fn validate_accepts_all_orthogonal_rotations() {
        for rot in [0u16, 90, 180, 270] {
            let mut page = sample_page();
            page.rotation_deg = rot;
            assert!(page.validate().is_ok(), "rotation {rot} should be valid");
        }
    }

    #[test]
    fn validate_rejects_invalid_rotation_dimensions_margins_and_opacity() {
        let mut bad_rot = sample_page();
        bad_rot.rotation_deg = 45;
        assert!(matches!(
            bad_rot.validate(),
            Err(DocError::MalformedPage(..))
        ));

        let mut bad_width = sample_page();
        bad_width.width_pt = 0.0;
        assert!(matches!(
            bad_width.validate(),
            Err(DocError::MalformedPage(..))
        ));

        let mut bad_height = sample_page();
        bad_height.height_pt = f32::INFINITY;
        assert!(matches!(
            bad_height.validate(),
            Err(DocError::MalformedPage(..))
        ));

        let mut bad_margin = sample_page();
        bad_margin.expand_margins_pt[2] = f32::NAN;
        assert!(matches!(
            bad_margin.validate(),
            Err(DocError::MalformedPage(..))
        ));

        let mut bad_opacity = sample_page();
        bad_opacity.layers[0].opacity = 1.25;
        assert!(matches!(
            bad_opacity.validate(),
            Err(DocError::MalformedPage(..))
        ));

        let mut neg_opacity = sample_page();
        neg_opacity.layers[0].opacity = -0.1;
        assert!(matches!(
            neg_opacity.validate(),
            Err(DocError::MalformedPage(..))
        ));
    }

    #[test]
    fn validate_rejects_unsafe_page_id_and_bad_sha256_hashes() {
        let mut bad_id = sample_page();
        bad_id.id = "../escape".to_string();
        assert!(matches!(
            bad_id.validate(),
            Err(DocError::MalformedPage(..))
        ));

        let mut bad_pdf_hash = sample_page();
        bad_pdf_hash.pdf_pointer = Some(PdfPagePointer {
            pdf_hash: "UPPERCASE_INVALID".to_string(),
            page_index: 0,
        });
        assert!(matches!(
            bad_pdf_hash.validate(),
            Err(DocError::MalformedPage(..))
        ));

        let mut bad_attach = sample_page();
        bad_attach.attachment_chunk = Some("1234".to_string());
        assert!(matches!(
            bad_attach.validate(),
            Err(DocError::MalformedPage(..))
        ));

        let mut bad_layer_chunk = sample_page();
        bad_layer_chunk.layers[0].stroke_chunk = Some("z".repeat(64));
        assert!(matches!(
            bad_layer_chunk.validate(),
            Err(DocError::MalformedPage(..))
        ));
    }

    #[test]
    fn total_stroke_count_saturates_and_validate_catches_overflow() {
        let mut page = sample_page();
        page.layers[0].stroke_count = u32::MAX;
        page.layers[1].stroke_count = 10;
        assert_eq!(page.total_stroke_count(), u32::MAX);
        assert!(matches!(page.validate(), Err(DocError::MalformedPage(..))));
    }
}
