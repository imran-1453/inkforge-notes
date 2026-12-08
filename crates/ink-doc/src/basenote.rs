//! Document metadata (`basenote.v{gen}.json` / legacy `basenote.json`) and generation filename helpers.

use std::collections::BTreeMap;

use ink_contracts::HlcTimestamp;
use serde::{Deserialize, Serialize};

use crate::error::DocError;
use crate::manifest::{is_safe_id, is_valid_sha256_hex, DocId, PageId, Sha256Hex};

/// Lightweight document metadata stored in `basenote.v{gen}.json` (or legacy `basenote.json`).
///
/// Matches `docs/CONTRACTS.md` §5.3 and `Spec 05 §3.1`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BaseNoteMeta {
    pub document_id: DocId,
    pub title: String,
    pub doc_kind: DocumentKind,
    pub folder_id: Option<String>,
    pub order_key: String,
    pub cover_id: Option<String>,
    pub tags: Vec<String>,
    /// Document-level persistence integrity guard verified after save.
    pub stroke_count_before_saving: u64,
    pub page_order: Vec<PageId>,
    /// Active generation number per page (untouched pages keep their prior `v{old}` file).
    #[serde(default)]
    pub page_generations: BTreeMap<PageId, u64>,
    pub default_template: serde_json::Value,
    pub thumb_file: Option<String>,
    pub is_locked: bool,
    pub vault_header_chunk: Option<Sha256Hex>,
    pub scroll_bookmark: Option<ScrollState>,
    pub created_at_ms: i64,
    pub updated_hlc: HlcTimestamp,
}

/// Alias matching the module name for [`BaseNoteMeta`].
pub type BaseNote = BaseNoteMeta;

/// High-level document classification stored in [`BaseNoteMeta`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DocumentKind {
    Notebook,
    QuickNote,
    Whiteboard,
    VoiceNote,
    FlashcardDeck,
}

/// Ordered page entry pairing a [`PageId`] with its `LexoRank` key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageOrderEntry {
    pub page_id: PageId,
    pub order_key: String,
}

/// Saved viewport bookmark for reopening a document at the last scroll/zoom position.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrollState {
    pub page_id: PageId,
    pub offset_x: f32,
    pub offset_y: f32,
    pub zoom_scale: f32,
}

impl BaseNoteMeta {
    /// Validates document identifiers, optional vault hash, page IDs, and scroll bookmark values.
    pub fn validate(&self) -> Result<(), DocError> {
        if !is_safe_id(&self.document_id) {
            return Err(DocError::MalformedBaseNote(format!(
                "unsafe documentId '{}'",
                self.document_id
            )));
        }

        for page_id in &self.page_order {
            if !is_safe_id(page_id) {
                return Err(DocError::MalformedBaseNote(format!(
                    "unsafe pageId '{page_id}' in pageOrder"
                )));
            }
        }

        for page_id in self.page_generations.keys() {
            if !is_safe_id(page_id) {
                return Err(DocError::MalformedBaseNote(format!(
                    "unsafe pageId '{page_id}' in pageGenerations"
                )));
            }
        }

        if let Some(ref hash) = self.vault_header_chunk {
            if !is_valid_sha256_hex(hash) {
                return Err(DocError::MalformedBaseNote(format!(
                    "invalid vaultHeaderChunk '{hash}': expected 64 lowercase hex characters"
                )));
            }
        }

        if let Some(ref scroll) = self.scroll_bookmark {
            if !is_safe_id(&scroll.page_id) {
                return Err(DocError::MalformedBaseNote(format!(
                    "unsafe scrollBookmark.pageId '{}'",
                    scroll.page_id
                )));
            }
            if !scroll.offset_x.is_finite()
                || !scroll.offset_y.is_finite()
                || !scroll.zoom_scale.is_finite()
                || scroll.zoom_scale <= 0.0
            {
                return Err(DocError::MalformedBaseNote(
                    "scrollBookmark coordinates must be finite and zoomScale must be > 0"
                        .to_string(),
                ));
            }
        }

        Ok(())
    }
}

/// Returns the basenote filename for `generation`: `basenote.v{g}.json` or legacy `basenote.json`.
#[must_use]
pub fn basenote_filename(generation: Option<u64>) -> String {
    match generation {
        Some(g) => format!("basenote.v{g}.json"),
        None => "basenote.json".to_string(),
    }
}

/// Returns the page filename under `pages/` for `page_id` and `generation`:
/// `p{page_id}.v{g}.lpage` when generation-stamped, or legacy `{page_id}.lpage` when `None`.
#[must_use]
pub fn page_filename(page_id: &str, generation: Option<u64>) -> String {
    match generation {
        Some(g) => format!("p{page_id}.v{g}.lpage"),
        None => format!("{page_id}.lpage"),
    }
}

/// Parses a page filename under `pages/` into `(page_id, Option<generation>)`.
///
/// Recognizes both generation-stamped `p{page_id}.v{gen}.lpage` and legacy `{page_id}.lpage`
/// filenames, returning `None` for temporary files, non-`.lpage` files, or unsafe names.
#[must_use]
pub fn parse_page_filename(file_name: &str) -> Option<(String, Option<u64>)> {
    let stem = file_name.strip_suffix(".lpage")?;
    if !is_safe_id(stem) {
        return None;
    }

    if let Some((prefix, gen_str)) = stem.rsplit_once(".v") {
        if let Some(page_id) = prefix.strip_prefix('p') {
            if gen_str.is_empty() || !gen_str.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let generation = gen_str.parse::<u64>().ok()?;
            if !is_safe_id(page_id) {
                return None;
            }
            return Some((page_id.to_string(), Some(generation)));
        }
    }

    Some((stem.to_string(), None))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_basenote() -> BaseNoteMeta {
        let mut page_generations = BTreeMap::new();
        page_generations.insert("01JPAGE0000000000000000001".to_string(), 2);

        BaseNoteMeta {
            document_id: "01JDOC00000000000000000001".to_string(),
            title: "Calculus Lecture 4".to_string(),
            doc_kind: DocumentKind::Notebook,
            folder_id: Some("01JFOLDER00000000000000001".to_string()),
            order_key: "0|hzzzzz:".to_string(),
            cover_id: Some("classic-blue".to_string()),
            tags: vec!["math".to_string(), "exam".to_string()],
            stroke_count_before_saving: 128,
            page_order: vec!["01JPAGE0000000000000000001".to_string()],
            page_generations,
            default_template: serde_json::json!({"kind": "dotted", "spacingPt": 18.0}),
            thumb_file: Some("thumb.webp".to_string()),
            is_locked: false,
            vault_header_chunk: None,
            scroll_bookmark: Some(ScrollState {
                page_id: "01JPAGE0000000000000000001".to_string(),
                offset_x: 0.0,
                offset_y: 240.5,
                zoom_scale: 1.5,
            }),
            created_at_ms: 1_765_000_000_000,
            updated_hlc: HlcTimestamp {
                wall_ms: 1_765_000_001_000,
                logical: 3,
                replica_id: 42,
            },
        }
    }

    #[test]
    fn basenote_roundtrips_camel_case_json_and_defaults_page_generations() {
        let base: BaseNote = sample_basenote();
        assert!(base.validate().is_ok());

        let mut value = serde_json::to_value(&base).expect("serialize basenote");
        assert_eq!(value["documentId"], "01JDOC00000000000000000001");
        assert_eq!(value["docKind"], "notebook");
        assert_eq!(value["strokeCountBeforeSaving"], 128);
        assert_eq!(value["pageGenerations"]["01JPAGE0000000000000000001"], 2);
        assert_eq!(value["scrollBookmark"]["zoomScale"], 1.5);

        let roundtrip: BaseNoteMeta =
            serde_json::from_value(value.clone()).expect("deserialize basenote");
        assert_eq!(roundtrip, base);

        // Legacy basenote JSON without pageGenerations must default to an empty BTreeMap.
        value
            .as_object_mut()
            .expect("json object")
            .remove("pageGenerations");
        let legacy: BaseNoteMeta =
            serde_json::from_value(value).expect("legacy basenote without pageGenerations");
        assert!(legacy.page_generations.is_empty());
    }

    #[test]
    fn basenote_and_page_filename_helpers_match_spec() {
        assert_eq!(basenote_filename(None), "basenote.json");
        assert_eq!(basenote_filename(Some(1)), "basenote.v1.json");
        assert_eq!(basenote_filename(Some(42)), "basenote.v42.json");

        assert_eq!(page_filename("01JPAGE", None), "01JPAGE.lpage");
        assert_eq!(page_filename("01JPAGE", Some(3)), "p01JPAGE.v3.lpage");
    }

    #[test]
    fn parse_page_filename_handles_generation_legacy_and_invalid_names() {
        assert_eq!(
            parse_page_filename("p01JFX9Q8A2K7M4P3R6V8W0Y2Z4.v3.lpage"),
            Some(("01JFX9Q8A2K7M4P3R6V8W0Y2Z4".to_string(), Some(3)))
        );
        assert_eq!(
            parse_page_filename("ppage_1.v12.lpage"),
            Some(("page_1".to_string(), Some(12)))
        );
        assert_eq!(
            parse_page_filename("01JFX9Q8A2K7M4P3R6V8W0Y2Z4.lpage"),
            Some(("01JFX9Q8A2K7M4P3R6V8W0Y2Z4".to_string(), None))
        );
        assert_eq!(
            parse_page_filename("page1.lpage"),
            Some(("page1".to_string(), None))
        );

        assert_eq!(parse_page_filename(".p01J.v1.lpage.tmp.01K"), None);
        assert_eq!(parse_page_filename(".hidden.lpage"), None);
        assert_eq!(parse_page_filename(".lpage"), None);
        assert_eq!(parse_page_filename("p.v1.lpage"), None);
        assert_eq!(parse_page_filename("p01J.v.lpage"), None);
        assert_eq!(parse_page_filename("p01J.vabc.lpage"), None);
        assert_eq!(
            parse_page_filename("p01J.v999999999999999999999.lpage"),
            None
        );
        assert_eq!(parse_page_filename("../evil.lpage"), None);
        assert_eq!(parse_page_filename("readme.txt"), None);
    }

    #[test]
    fn basenote_validate_rejects_bad_ids_hashes_and_scroll_state() {
        let mut bad_doc = sample_basenote();
        bad_doc.document_id = "../escape".to_string();
        assert!(matches!(
            bad_doc.validate(),
            Err(DocError::MalformedBaseNote(_))
        ));

        let mut bad_vault = sample_basenote();
        bad_vault.vault_header_chunk = Some("short".to_string());
        assert!(matches!(
            bad_vault.validate(),
            Err(DocError::MalformedBaseNote(_))
        ));

        let mut bad_scroll = sample_basenote();
        bad_scroll.scroll_bookmark = Some(ScrollState {
            page_id: "01JPAGE".to_string(),
            offset_x: f32::NAN,
            offset_y: 0.0,
            zoom_scale: 1.0,
        });
        assert!(matches!(
            bad_scroll.validate(),
            Err(DocError::MalformedBaseNote(_))
        ));

        let mut bad_zoom = sample_basenote();
        bad_zoom.scroll_bookmark = Some(ScrollState {
            page_id: "01JPAGE".to_string(),
            offset_x: 0.0,
            offset_y: 0.0,
            zoom_scale: 0.0,
        });
        assert!(matches!(
            bad_zoom.validate(),
            Err(DocError::MalformedBaseNote(_))
        ));
    }

    #[test]
    fn page_order_entry_serializes_camel_case() {
        let entry = PageOrderEntry {
            page_id: "01JPAGE".to_string(),
            order_key: "0|a00000:".to_string(),
        };
        let value = serde_json::to_value(&entry).expect("serialize");
        assert_eq!(value["pageId"], "01JPAGE");
        assert_eq!(value["orderKey"], "0|a00000:");
    }
}
