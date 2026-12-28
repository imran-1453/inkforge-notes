//! Canonical `manifest.lnm` schema, forward-compatibility `minReader` gate, and shared ID aliases.

use serde::{Deserialize, Serialize};

use crate::error::DocError;

/// Canonical `.lnote` package format identifier (`manifest.lnm` `"format"` field).
pub const FORMAT_ID: &str = "lnote-packageV2";

/// Current `.lnote` container schema version.
pub const FORMAT_VERSION: u32 = 2;

/// Current `.lnote` container format version (`Spec 05 §3.1` alias for [`FORMAT_VERSION`]).
pub const CURRENT_FORMAT_VERSION: u32 = 2;

/// Reader floor for authenticated vault packages.
pub const VAULT_READER: u32 = 4;

/// Highest `minReader` version this reader implementation can safely open.
pub const MAX_READABLE_FORMAT_VERSION: u32 = VAULT_READER;

/// Minimum reader version required to open a package without silent data loss.
pub const MIN_READER_VERSION: u32 = 2;

/// Minimum reader version written into new manifests (`Spec 05 §3.1` alias for [`MIN_READER_VERSION`]).
pub const MIN_WRITER_READER_VERSION: u32 = 2;

/// Minimum reader version required to open a package containing `INKB` v2 stroke chunks
/// (`docs/CONTRACTS.md` §5.4).
pub const MIN_READER_VERSION_INKB_V2: u32 = 3;

/// 26-character Crockford Base32 `ULID` document identifier.
pub type DocId = String;

/// 26-character Crockford Base32 `ULID` page identifier.
pub type PageId = String;

/// Layer identifier within a page.
pub type LayerId = String;

/// Stroke identifier.
pub type StrokeId = String;

/// Canonical 64-character lowercase hexadecimal `SHA-256` digest.
pub type Sha256Hex = String;

/// Top-level `manifest.lnm` guard written inside every `.lnote` container.
///
/// Serializes to `camelCase` JSON matching `docs/CONTRACTS.md` §5.2 and `Spec 05 §3.1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageManifest {
    pub format: String,
    pub format_version: u32,
    pub min_reader: u32,
    pub writer_version: String,
    pub document_id: DocId,
    pub written_at: String,
    pub page_count: u32,
    pub pdf_count: u32,
    pub audio_count: u32,
    pub encrypted_vault: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_checksum: Option<Sha256Hex>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_generation: Option<u64>,
}

/// Alias matching the architecture specification name for [`PackageManifest`].
pub type LnoteManifest = PackageManifest;

impl PackageManifest {
    /// Checks whether a reader supporting `reader_version` can safely open this container.
    #[must_use]
    pub const fn is_readable_by(&self, reader_version: u32) -> bool {
        reader_version >= self.min_reader
    }

    /// Enforces the forward-compatibility `minReader` gate against `max_supported` and validates
    /// manifest invariants.
    ///
    /// `min_reader > max_supported` is intentionally checked **first** so future container
    /// revisions always fail deterministically with [`DocError::UnsupportedFormat`] before
    /// inspecting format identifiers or optional fields.
    pub fn validate_reader_gate_with_max(&self, max_supported: u32) -> Result<(), DocError> {
        if self.min_reader > max_supported {
            return Err(DocError::UnsupportedFormat {
                required_reader: self.min_reader,
                max_supported,
            });
        }

        if self.format != FORMAT_ID {
            return Err(DocError::MalformedManifest(format!(
                "unexpected format '{}', expected '{FORMAT_ID}'",
                self.format
            )));
        }

        if self.format_version < 1 {
            return Err(DocError::MalformedManifest(
                "formatVersion must be >= 1".to_string(),
            ));
        }

        if let Some(ref checksum) = self.schema_checksum {
            if !is_valid_sha256_hex(checksum) {
                return Err(DocError::MalformedManifest(format!(
                    "invalid schemaChecksum '{checksum}': expected 64 lowercase hex characters"
                )));
            }
        }

        Ok(())
    }

    /// Enforces the forward-compatibility `minReader` gate and validates manifest invariants.
    ///
    /// `min_reader > MAX_READABLE_FORMAT_VERSION` is intentionally checked **first** so future
    /// container revisions always fail deterministically with [`DocError::UnsupportedFormat`]
    /// before inspecting format identifiers or optional fields.
    pub fn validate_reader_gate(&self) -> Result<(), DocError> {
        self.validate_reader_gate_with_max(MAX_READABLE_FORMAT_VERSION)
    }
}

/// Zstd frame magic bytes (`0xFD2FB528` little-endian = `[0x28, 0xB5, 0x2F, 0xFD]`).
const ZSTD_FRAME_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];

/// Validates that `raw_payload` starts with a canonical raw (uncompressed) `INKB` v1 or v2
/// header (`docs/CONTRACTS.md` §5.4):
/// - length >= 10 bytes
/// - magic == `b"INKB"` (rejecting Zstd frames and arbitrary bytes)
/// - `batch_version` in `{0x01, 0x02}`
/// - `reserved == 0x00`
/// - `stroke_count <= MAX_STROKES_PER_BLOB` (`250_000`)
///
/// Returns the minimum reader version required for this stroke chunk (`2` for v1, `3` for v2).
pub(crate) fn validate_raw_inkb_stroke_chunk(raw_payload: &[u8]) -> Result<u32, String> {
    if raw_payload.starts_with(&ZSTD_FRAME_MAGIC) {
        return Err(
            "stroke chunk payload is Zstd-compressed; save_dirty_pages expects raw INKB bytes"
                .to_owned(),
        );
    }

    let [m0, m1, m2, m3, batch_version, reserved, s0, s1, s2, s3, ..] = *raw_payload else {
        return Err(format!(
            "stroke chunk too short ({} B); expected at least 10-byte raw INKB header",
            raw_payload.len()
        ));
    };

    if [m0, m1, m2, m3] != crate::codec::INKB_MAGIC {
        return Err(format!(
            "invalid stroke chunk magic [{m0:02x}, {m1:02x}, {m2:02x}, {m3:02x}]; expected raw INKB header"
        ));
    }

    let required_reader = match batch_version {
        0x01 => MIN_WRITER_READER_VERSION,
        0x02 => MIN_READER_VERSION_INKB_V2,
        other => {
            return Err(format!(
                "unsupported INKB batch_version 0x{other:02x}; expected 0x01 or 0x02"
            ));
        }
    };

    if reserved != 0x00 {
        return Err(format!(
            "non-zero INKB reserved byte 0x{reserved:02x}; expected 0x00"
        ));
    }

    let stroke_count = u32::from_le_bytes([s0, s1, s2, s3]);
    if stroke_count > crate::codec::MAX_STROKES_PER_BLOB {
        return Err(format!(
            "INKB stroke_count {stroke_count} exceeds MAX_STROKES_PER_BLOB ({})",
            crate::codec::MAX_STROKES_PER_BLOB
        ));
    }

    Ok(required_reader)
}

/// Inspects raw (uncompressed) chunk bytes and returns the minimum reader version required
/// to decode that chunk (`3` for a valid raw `INKB` v2 header, `2` otherwise).
#[must_use]
pub(crate) fn required_min_reader_for_raw_chunk(raw_payload: &[u8]) -> u32 {
    validate_raw_inkb_stroke_chunk(raw_payload).unwrap_or(MIN_WRITER_READER_VERSION)
}

/// Returns `true` if `s` is a canonical 64-character lowercase hexadecimal `SHA-256` digest.
#[must_use]
pub fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Returns `true` if `id` is a non-empty identifier safe for use as a single filename component.
#[must_use]
pub fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('.')
        && !id.contains("..")
        && !id
            .bytes()
            .any(|b| matches!(b, b'/' | b'\\' | b':' | 0x00..=0x1F | 0x7F))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest() -> PackageManifest {
        PackageManifest {
            format: FORMAT_ID.to_string(),
            format_version: FORMAT_VERSION,
            min_reader: MIN_READER_VERSION,
            writer_version: "inkforge-0.1.0".to_string(),
            document_id: "01JFX9Q8A2K7M4P3R6V8W0Y2Z4".to_string(),
            written_at: "2026-12-05T13:00:00Z".to_string(),
            page_count: 12,
            pdf_count: 1,
            audio_count: 0,
            encrypted_vault: false,
            schema_checksum: None,
            active_generation: None,
        }
    }

    #[test]
    fn constants_match_spec_05() {
        assert_eq!(FORMAT_ID, "lnote-packageV2");
        assert_eq!(FORMAT_VERSION, 2);
        assert_eq!(CURRENT_FORMAT_VERSION, 2);
        assert_eq!(MAX_READABLE_FORMAT_VERSION, 4);
        assert_eq!(MIN_READER_VERSION, 2);
        assert_eq!(MIN_WRITER_READER_VERSION, 2);
        assert_eq!(MIN_READER_VERSION_INKB_V2, 3);
    }

    #[test]
    fn reader_gate_with_max_enforces_inkb_v2_level_3() {
        let mut manifest = sample_manifest();
        manifest.min_reader = MIN_READER_VERSION_INKB_V2;

        assert!(!manifest.is_readable_by(2));
        assert!(manifest.is_readable_by(3));
        assert!(manifest.validate_reader_gate().is_ok());

        let err = manifest
            .validate_reader_gate_with_max(2)
            .expect_err("level-2 reader must reject minReader 3");
        assert!(matches!(
            err,
            DocError::UnsupportedFormat {
                required_reader: 3,
                max_supported: 2,
            }
        ));

        manifest.min_reader = 4;
        let err_future = manifest
            .validate_reader_gate_with_max(3)
            .expect_err("level-3 reader must reject minReader 4");
        assert!(matches!(
            err_future,
            DocError::UnsupportedFormat {
                required_reader: 4,
                max_supported: 3,
            }
        ));
    }

    #[test]
    fn required_min_reader_detects_inkb_v2_raw_chunks() {
        let mut v2 = b"INKB".to_vec();
        v2.extend_from_slice(&[0x02, 0x00]);
        v2.extend_from_slice(&1u32.to_le_bytes());
        assert_eq!(
            required_min_reader_for_raw_chunk(&v2),
            MIN_READER_VERSION_INKB_V2
        );

        let mut v1 = b"INKB".to_vec();
        v1.extend_from_slice(&[0x01, 0x00]);
        v1.extend_from_slice(&1u32.to_le_bytes());
        assert_eq!(
            required_min_reader_for_raw_chunk(&v1),
            MIN_WRITER_READER_VERSION
        );

        assert_eq!(
            required_min_reader_for_raw_chunk(b"INKB\x02\x00\x01"),
            MIN_WRITER_READER_VERSION
        );
        assert_eq!(
            required_min_reader_for_raw_chunk(b"INKS\x02\x00\x01\x00\x00\x00"),
            MIN_WRITER_READER_VERSION
        );
        assert_eq!(
            required_min_reader_for_raw_chunk(b""),
            MIN_WRITER_READER_VERSION
        );
    }

    #[test]
    fn required_min_reader_rejects_nonzero_reserved_and_excessive_stroke_count() {
        let mut bad_reserved = b"INKB".to_vec();
        bad_reserved.extend_from_slice(&[0x02, 0x01]);
        bad_reserved.extend_from_slice(&1u32.to_le_bytes());
        assert_eq!(
            required_min_reader_for_raw_chunk(&bad_reserved),
            MIN_WRITER_READER_VERSION
        );

        let mut too_many = b"INKB".to_vec();
        too_many.extend_from_slice(&[0x02, 0x00]);
        too_many.extend_from_slice(&(crate::codec::MAX_STROKES_PER_BLOB + 1).to_le_bytes());
        assert_eq!(
            required_min_reader_for_raw_chunk(&too_many),
            MIN_WRITER_READER_VERSION
        );
    }

    #[test]
    fn min_reader_gate_checks_version_before_format_fields() {
        let mut manifest = sample_manifest();
        manifest.min_reader = 99;
        manifest.format = "lnote-packageV99".to_string();
        manifest.format_version = 0;

        let err = manifest
            .validate_reader_gate()
            .expect_err("future minReader must be rejected");
        assert!(matches!(
            err,
            DocError::UnsupportedFormat {
                required_reader: 99,
                max_supported: MAX_READABLE_FORMAT_VERSION,
            }
        ));
    }

    #[test]
    fn reader_gate_rejects_malformed_format_version_and_checksum() {
        let mut bad_format = sample_manifest();
        bad_format.format = "other-format".to_string();
        assert!(matches!(
            bad_format.validate_reader_gate(),
            Err(DocError::MalformedManifest(_))
        ));

        let mut bad_version = sample_manifest();
        bad_version.format_version = 0;
        assert!(matches!(
            bad_version.validate_reader_gate(),
            Err(DocError::MalformedManifest(_))
        ));

        let mut bad_checksum = sample_manifest();
        bad_checksum.schema_checksum = Some("NOT_A_SHA256".to_string());
        assert!(matches!(
            bad_checksum.validate_reader_gate(),
            Err(DocError::MalformedManifest(_))
        ));
    }

    #[test]
    fn canonical_contracts_json_roundtrips_with_optional_fields_omitted() {
        let canonical = r#"{
            "format": "lnote-packageV2",
            "formatVersion": 2,
            "minReader": 2,
            "writerVersion": "inkforge-0.1.0",
            "documentId": "01JFX9Q8A2K7M4P3R6V8W0Y2Z4",
            "writtenAt": "2026-12-05T13:00:00Z",
            "pageCount": 12,
            "pdfCount": 1,
            "audioCount": 0,
            "encryptedVault": false
        }"#;

        let parsed: LnoteManifest =
            serde_json::from_str(canonical).expect("canonical manifest JSON should parse");
        assert_eq!(parsed, sample_manifest());
        assert!(parsed.validate_reader_gate().is_ok());
        assert!(!parsed.is_readable_by(1));
        assert!(parsed.is_readable_by(2));

        let serialized = serde_json::to_value(&parsed).expect("manifest should serialize");
        assert!(serialized.get("schemaChecksum").is_none());
        assert!(serialized.get("activeGeneration").is_none());
    }

    #[test]
    fn active_generation_and_schema_checksum_roundtrip_when_present() {
        let mut manifest = sample_manifest();
        manifest.schema_checksum =
            Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_string());
        manifest.active_generation = Some(7);

        assert!(manifest.validate_reader_gate().is_ok());
        let value = serde_json::to_value(&manifest).expect("serialize");
        assert_eq!(value["activeGeneration"], 7);
        assert_eq!(
            value["schemaChecksum"],
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let roundtrip: PackageManifest = serde_json::from_value(value).expect("deserialize");
        assert_eq!(roundtrip, manifest);
    }

    #[test]
    fn sha256_hex_validation_requires_64_lowercase_hex_chars() {
        let valid = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert!(is_valid_sha256_hex(valid));
        assert!(!is_valid_sha256_hex(&valid.to_ascii_uppercase()));
        assert!(!is_valid_sha256_hex(&valid[..63]));
        assert!(!is_valid_sha256_hex(&format!("{valid}0")));
        assert!(!is_valid_sha256_hex(&"g".repeat(64)));
    }

    #[test]
    fn safe_id_rejects_traversal_and_separators() {
        assert!(is_safe_id("01JFX9Q8A2K7M4P3R6V8W0Y2Z4"));
        assert!(is_safe_id("page-1_alpha"));
        assert!(!is_safe_id(""));
        assert!(!is_safe_id("."));
        assert!(!is_safe_id(".."));
        assert!(!is_safe_id(".hidden"));
        assert!(!is_safe_id("a/b"));
        assert!(!is_safe_id("a\\b"));
        assert!(!is_safe_id("a..b"));
        assert!(!is_safe_id("C:evil"));
        assert!(!is_safe_id("null\0byte"));
    }
}
