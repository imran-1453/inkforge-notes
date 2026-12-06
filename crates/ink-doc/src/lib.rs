//! Clean-room `.lnote` (`packageV2`) document container, compact binary stroke codec & Undo/Redo.
//!
//! Owned by Dev B (Süleyman). See `docs/specs/05_document_format_storage_and_undo.md` (`T-024`..`T-026`).

use serde::{Deserialize, Serialize};

/// Canonical `.lnote` package format identifier (`manifest.lnm` `"format"` field).
pub const FORMAT_ID: &str = "lnote-packageV2";

/// Current `.lnote` container schema version.
pub const FORMAT_VERSION: u32 = 2;

/// Minimum reader version required to open a package without silent data loss.
pub const MIN_READER_VERSION: u32 = 2;

/// Top-level `manifest.lnm` guard written inside every `.lnote` container.
///
/// Serializes to `camelCase` JSON matching `docs/CONTRACTS.md` §5.1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageManifest {
    pub format: String,
    pub format_version: u32,
    pub min_reader: u32,
    pub writer_version: String,
    pub document_id: String,
    pub written_at: String,
    pub page_count: u32,
    pub pdf_count: u32,
    pub audio_count: u32,
    pub encrypted_vault: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_checksum: Option<String>,
}

/// Alias matching the architecture specification name for [`PackageManifest`].
pub type LnoteManifest = PackageManifest;

impl PackageManifest {
    /// Checks whether a reader supporting `reader_version` can safely open this container.
    #[must_use]
    pub const fn is_readable_by(&self, reader_version: u32) -> bool {
        reader_version >= self.min_reader
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest() -> PackageManifest {
        PackageManifest {
            format: FORMAT_ID.to_string(),
            format_version: FORMAT_VERSION,
            min_reader: MIN_READER_VERSION,
            writer_version: "1.0.0".to_string(),
            document_id: "01JABCDEF1234567890ABCDEFG".to_string(),
            written_at: "2026-04-20T12:34:56Z".to_string(),
            page_count: 12,
            pdf_count: 1,
            audio_count: 2,
            encrypted_vault: false,
            schema_checksum: None,
        }
    }

    #[test]
    fn min_reader_gate_blocks_outdated_clients() {
        let manifest = sample_manifest();
        assert!(!manifest.is_readable_by(1));
        assert!(manifest.is_readable_by(2));
    }

    #[test]
    fn manifest_serializes_to_contracts_camel_case_json() {
        let manifest = sample_manifest();
        let value = serde_json::to_value(&manifest).expect("manifest should serialize to JSON");

        assert_eq!(value["format"], FORMAT_ID);
        assert_eq!(value["formatVersion"], 2);
        assert_eq!(value["minReader"], 2);
        assert_eq!(value["writerVersion"], "1.0.0");
        assert_eq!(value["documentId"], "01JABCDEF1234567890ABCDEFG");
        assert_eq!(value["writtenAt"], "2026-04-20T12:34:56Z");
        assert_eq!(value["pageCount"], 12);
        assert_eq!(value["pdfCount"], 1);
        assert_eq!(value["audioCount"], 2);
        assert_eq!(value["encryptedVault"], false);
        assert!(value.get("schemaChecksum").is_none());

        let roundtrip: LnoteManifest =
            serde_json::from_value(value).expect("manifest JSON should round-trip");
        assert_eq!(roundtrip, manifest);
    }
}
