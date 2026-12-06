//! Cold-path `UniFFI` bridge for document persistence, `SQLite`, CRDT, cloud sync & study tools.
//!
//! Owned by Dev B (Süleyman). See `docs/CONTRACTS.md` §4 and `docs/specs/05..08`.
//! Never invoke functions in this module from the 240 Hz drawing/render thread.

use ink_contracts::InkCoreError;

/// Cold-path error contract exported to `Swift` / `Kotlin` via `UniFFI`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum ColdCoreError {
    #[error("Storage I/O failure: {detail}")]
    StorageIo { detail: String },

    #[error("Corrupt .lnote package or chunk checksum mismatch: {detail}")]
    CorruptPackage { detail: String },

    #[error("Document requires newer reader version {required} (current: {current})")]
    UnsupportedMinReader { required: u32, current: u32 },

    #[error(
        "Save integrity guard failed: expected {expected_strokes} strokes, found {actual_strokes}"
    )]
    IntegrityMismatch {
        expected_strokes: u64,
        actual_strokes: u64,
    },

    #[error("Vault authentication or AEAD decryption failed")]
    CryptoAuthFailed,

    #[error("CRDT causal merge failed: {detail}")]
    CrdtMergeError { detail: String },

    #[error("Irreducible cloud sync conflict on document {doc_id} (etag: {remote_etag})")]
    SyncConflict { doc_id: String, remote_etag: String },

    #[error("Memory budget exceeded: requested {requested_bytes} B > ceiling {ceiling_bytes} B")]
    OomBudgetExceeded {
        requested_bytes: u64,
        ceiling_bytes: u64,
    },

    #[error("Invalid argument: {detail}")]
    InvalidArgument { detail: String },
}

impl From<InkCoreError> for ColdCoreError {
    fn from(value: InkCoreError) -> Self {
        match value {
            InkCoreError::StorageIo { detail } => Self::StorageIo { detail },
            InkCoreError::CorruptPackage { detail } => Self::CorruptPackage { detail },
            InkCoreError::UnsupportedMinReader { required, current } => {
                Self::UnsupportedMinReader { required, current }
            }
            InkCoreError::IntegrityMismatch {
                expected_strokes,
                actual_strokes,
            } => Self::IntegrityMismatch {
                expected_strokes,
                actual_strokes,
            },
            InkCoreError::CryptoAuthFailed => Self::CryptoAuthFailed,
            InkCoreError::CrdtMergeError { detail } => Self::CrdtMergeError { detail },
            InkCoreError::SyncConflict {
                doc_id,
                remote_etag,
            } => Self::SyncConflict {
                doc_id,
                remote_etag,
            },
            InkCoreError::OomBudgetExceeded {
                requested_bytes,
                ceiling_bytes,
            } => Self::OomBudgetExceeded {
                requested_bytes,
                ceiling_bytes,
            },
            InkCoreError::InvalidArgument { detail } => Self::InvalidArgument { detail },
        }
    }
}

/// Returns the compiled shared ABI contract version via the `UniFFI` cold path.
#[uniffi::export]
#[must_use]
pub fn cold_path_abi_version() -> u32 {
    ink_contracts::ABI_VERSION
}

/// Returns the `.lnote` (`packageV2`) document container format version via `UniFFI`.
#[uniffi::export]
#[must_use]
pub fn cold_path_format_version() -> u32 {
    ink_doc::FORMAT_VERSION
}

/// Computes the canonical lowercase hex SHA-256 content address for a compressed `.lchunk` blob.
#[uniffi::export]
#[must_use]
pub fn cold_path_chunk_hash(bytes: &[u8]) -> String {
    ink_sync::chunk_content_hash(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cold_path_smoke_exports_match_workspace_contracts() {
        assert_eq!(cold_path_abi_version(), ink_contracts::ABI_VERSION);
        assert_eq!(cold_path_format_version(), ink_doc::FORMAT_VERSION);
        assert_eq!(
            cold_path_chunk_hash(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn ink_core_error_maps_to_cold_core_error() {
        let mapped = ColdCoreError::from(InkCoreError::UnsupportedMinReader {
            required: 3,
            current: 2,
        });
        assert_eq!(
            mapped,
            ColdCoreError::UnsupportedMinReader {
                required: 3,
                current: 2,
            }
        );
    }
}
