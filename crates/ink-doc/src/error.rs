//! Deterministic error types for `.lnote` (`packageV2`) document containers.

use ink_contracts::InkCoreError;

use crate::manifest::{PageId, Sha256Hex};

/// Deterministic error catalog for `.lnote` container operations (`Spec 05 §3.1`).
#[derive(Debug, thiserror::Error)]
pub enum DocError {
    #[error("vault authentication failed")]
    CryptoAuthFailed,
    #[error("inconsistent or malformed vault package")]
    CorruptPackage,
    /// Package requires a newer `minReader` than this reader supports.
    #[error(
        "unsupported format: package requires minReader >= {required_reader}, supported <= {max_supported}"
    )]
    UnsupportedFormat {
        required_reader: u32,
        max_supported: u32,
    },

    /// `manifest.lnm` is missing from the package directory.
    #[error("missing manifest.lnm")]
    MissingManifest,

    /// `manifest.lnm` failed JSON parsing or schema validation.
    #[error("malformed manifest: {0}")]
    MalformedManifest(String),

    /// Active `basenote.v{gen}.json` or legacy `basenote.json` is missing.
    #[error("missing basenote.json")]
    MissingBaseNote,

    /// Active basenote file failed JSON parsing or schema validation.
    #[error("malformed basenote: {0}")]
    MalformedBaseNote(String),

    /// Expected page file under `pages/` is missing.
    #[error("missing page file: {0}")]
    MissingPage(PageId),

    /// Page file failed JSON parsing or invariant validation.
    #[error("malformed page {0}: {1}")]
    MalformedPage(PageId, String),

    /// Content-addressed chunk under `chunks/<sha256>.zst` is missing.
    #[error("missing content-addressed chunk: {0}")]
    MissingChunk(Sha256Hex),

    /// Decompressed chunk payload did not match its content-addressed `SHA-256` digest or frame checksum.
    #[error("chunk integrity mismatch for {hash}: expected sha256 did not match payload")]
    ChunkChecksumMismatch { hash: Sha256Hex },

    /// Deduplicated PDF blob under `pdfs/<sha256>.pdf` is missing.
    #[error("missing deduplicated PDF blob: {0}")]
    MissingPdf(Sha256Hex),

    /// Page `strokeCountBeforeSaving` guard did not match the sum of layer stroke counts.
    #[error("stroke count mismatch on page {page_id}: expected {expected}, decoded {actual}")]
    StrokeCountMismatch {
        page_id: PageId,
        expected: u32,
        actual: u32,
    },

    /// Target volume does not have enough free bytes to complete a safe atomic write.
    #[error("insufficient disk space: free={free_bytes} B, required={required_bytes} B")]
    InsufficientDiskSpace {
        free_bytes: u64,
        required_bytes: u64,
    },

    /// Untrusted `ZIP` archive violated path-traversal, entry-count, or expansion-ratio guards.
    #[error("zip security violation: {0}")]
    ZipSecurityViolation(String),

    /// A package path is a link, a reparse point or not the kind of file it should be.
    #[error("unsafe path in package: {0}")]
    UnsafePath(String),

    /// Post-save read-back verification failed; a spare recovery copy was written.
    #[error(
        "post-save verification failed ({reason}); spare recovery copy written to {recovery_path}"
    )]
    PostSaveVerificationFailed {
        recovery_path: String,
        reason: String,
    },

    /// Underlying filesystem I/O failure.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl From<DocError> for InkCoreError {
    fn from(err: DocError) -> Self {
        match err {
            DocError::CryptoAuthFailed => Self::CryptoAuthFailed,
            DocError::CorruptPackage => Self::CorruptPackage {
                detail: err.to_string(),
            },
            DocError::UnsupportedFormat {
                required_reader,
                max_supported,
            } => Self::UnsupportedMinReader {
                required: required_reader,
                current: max_supported,
            },
            DocError::StrokeCountMismatch {
                expected, actual, ..
            } => Self::IntegrityMismatch {
                expected_strokes: u64::from(expected),
                actual_strokes: u64::from(actual),
            },
            DocError::MissingManifest
            | DocError::MalformedManifest(_)
            | DocError::MissingBaseNote
            | DocError::MalformedBaseNote(_)
            | DocError::MissingPage(_)
            | DocError::MalformedPage(_, _)
            | DocError::MissingChunk(_)
            | DocError::ChunkChecksumMismatch { .. }
            | DocError::MissingPdf(_)
            | DocError::ZipSecurityViolation(_)
            | DocError::UnsafePath(_)
            | DocError::PostSaveVerificationFailed { .. } => Self::CorruptPackage {
                detail: err.to_string(),
            },
            DocError::InsufficientDiskSpace { .. } | DocError::Io(_) => Self::StorageIo {
                detail: err.to_string(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use ink_contracts::InkCoreError;

    use super::DocError;

    #[test]
    fn unsupported_format_maps_to_unsupported_min_reader() {
        let mapped = InkCoreError::from(DocError::UnsupportedFormat {
            required_reader: 99,
            max_supported: 2,
        });
        assert_eq!(
            mapped,
            InkCoreError::UnsupportedMinReader {
                required: 99,
                current: 2,
            }
        );
    }

    #[test]
    fn stroke_count_mismatch_maps_to_integrity_mismatch() {
        let mapped = InkCoreError::from(DocError::StrokeCountMismatch {
            page_id: "01JPAGE".to_string(),
            expected: 42,
            actual: 40,
        });
        assert_eq!(
            mapped,
            InkCoreError::IntegrityMismatch {
                expected_strokes: 42,
                actual_strokes: 40,
            }
        );
    }

    #[test]
    fn corrupt_and_missing_variants_map_to_corrupt_package() {
        let cases = [
            DocError::MissingManifest,
            DocError::MalformedManifest("bad json".to_string()),
            DocError::MissingBaseNote,
            DocError::MalformedBaseNote("missing field".to_string()),
            DocError::MissingPage("p1".to_string()),
            DocError::MalformedPage("p1".to_string(), "bad rotation".to_string()),
            DocError::MissingChunk("a".repeat(64)),
            DocError::ChunkChecksumMismatch {
                hash: "b".repeat(64),
            },
            DocError::MissingPdf("c".repeat(64)),
            DocError::ZipSecurityViolation("zip-slip".to_string()),
            DocError::UnsafePath("link at pages".to_string()),
            DocError::PostSaveVerificationFailed {
                recovery_path: "/tmp/rec.lnote".to_string(),
                reason: "count mismatch".to_string(),
            },
        ];

        for err in cases {
            let expected_detail = err.to_string();
            let mapped = InkCoreError::from(err);
            assert_eq!(
                mapped,
                InkCoreError::CorruptPackage {
                    detail: expected_detail,
                }
            );
        }
    }

    #[test]
    fn io_and_disk_space_variants_map_to_storage_io() {
        let disk_err = DocError::InsufficientDiskSpace {
            free_bytes: 1024,
            required_bytes: 52_428_800,
        };
        let disk_detail = disk_err.to_string();
        assert_eq!(
            InkCoreError::from(disk_err),
            InkCoreError::StorageIo {
                detail: disk_detail,
            }
        );

        let io_err = DocError::from(io::Error::new(io::ErrorKind::PermissionDenied, "denied"));
        let io_detail = io_err.to_string();
        assert_eq!(
            InkCoreError::from(io_err),
            InkCoreError::StorageIo { detail: io_detail }
        );
    }
}
