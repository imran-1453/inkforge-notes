//! Storage error types and conversion into the shared cold-path [`InkCoreError`] contract.

use ink_contracts::InkCoreError;
use thiserror::Error;

/// Errors returned by `ink-storage` (`meta.sqlite`, migrations, repositories, and `LexoRank`).
#[derive(Debug, Error)]
pub enum StorageError {
    /// Underlying `SQLite` driver error.
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    /// Filesystem I/O error (e.g., creating parent directories for `meta.sqlite`).
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// JSON serialization or deserialization error.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    /// `LexoRank` bounds violated (`prev >= next` or no strictly intermediate rank exists).
    #[error("Invalid LexoRank order: prev '{prev}' must be strictly less than next '{next}'")]
    InvalidRankOrder { prev: String, next: String },

    /// Malformed `LexoRank` string (expected `<bucket>|<base36>:<optional-base36>`).
    #[error("Invalid LexoRank format: '{0}'")]
    InvalidRankFormat(String),

    /// Deletion of a folder was rejected because it or a descendant contains locked notes.
    #[error(
        "Folder '{folder_id}' cannot be deleted because it contains {locked_count} locked note(s)"
    )]
    FolderContainsLockedNotes {
        folder_id: String,
        locked_count: usize,
    },

    /// Requested entity does not exist in `meta.sqlite`.
    #[error("{entity} not found: '{id}'")]
    NotFound { entity: &'static str, id: String },

    /// Caller passed an invalid argument or violated a domain invariant.
    #[error("Invalid argument: {0}")]
    InvalidArgument(String),

    /// `meta.sqlite` `PRAGMA user_version` is newer than this binary supports.
    #[error("Unsupported meta.sqlite schema version {found} (max supported: {max_supported})")]
    UnsupportedSchemaVersion { found: i64, max_supported: i64 },

    /// Internal synchronization lock protecting a database handle was poisoned.
    #[error("Storage mutex lock poisoned")]
    LockPoisoned,
}

impl From<StorageError> for InkCoreError {
    fn from(err: StorageError) -> Self {
        match err {
            StorageError::InvalidArgument(_)
            | StorageError::InvalidRankOrder { .. }
            | StorageError::InvalidRankFormat(_)
            | StorageError::FolderContainsLockedNotes { .. }
            | StorageError::NotFound { .. } => Self::InvalidArgument {
                detail: err.to_string(),
            },
            StorageError::UnsupportedSchemaVersion {
                found,
                max_supported,
            } => Self::UnsupportedMinReader {
                required: u32::try_from(found).unwrap_or(u32::MAX),
                current: u32::try_from(max_supported).unwrap_or(0),
            },
            StorageError::Sqlite(_)
            | StorageError::Io(_)
            | StorageError::Json(_)
            | StorageError::LockPoisoned => Self::StorageIo {
                detail: err.to_string(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_errors_map_to_invalid_argument() {
        let cases: Vec<StorageError> = vec![
            StorageError::InvalidArgument("bad value".to_string()),
            StorageError::InvalidRankOrder {
                prev: "0|b:".to_string(),
                next: "0|a:".to_string(),
            },
            StorageError::InvalidRankFormat("bad".to_string()),
            StorageError::FolderContainsLockedNotes {
                folder_id: "fld_1".to_string(),
                locked_count: 2,
            },
            StorageError::NotFound {
                entity: "document",
                id: "doc_1".to_string(),
            },
        ];

        for err in cases {
            let core_err: InkCoreError = err.into();
            assert!(
                matches!(core_err, InkCoreError::InvalidArgument { .. }),
                "expected InvalidArgument, got {core_err:?}"
            );
        }
    }

    #[test]
    fn unsupported_schema_version_maps_to_unsupported_min_reader() {
        let err = StorageError::UnsupportedSchemaVersion {
            found: 5,
            max_supported: 1,
        };
        let core_err: InkCoreError = err.into();
        assert_eq!(
            core_err,
            InkCoreError::UnsupportedMinReader {
                required: 5,
                current: 1,
            }
        );

        let negative = StorageError::UnsupportedSchemaVersion {
            found: -1,
            max_supported: 1,
        };
        let core_neg: InkCoreError = negative.into();
        assert_eq!(
            core_neg,
            InkCoreError::UnsupportedMinReader {
                required: u32::MAX,
                current: 1,
            }
        );
    }

    #[test]
    fn io_sqlite_json_and_lock_errors_map_to_storage_io() {
        let io_err = StorageError::Io(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "denied",
        ));
        assert!(matches!(
            InkCoreError::from(io_err),
            InkCoreError::StorageIo { .. }
        ));

        let sqlite_err = StorageError::Sqlite(rusqlite::Error::InvalidQuery);
        assert!(matches!(
            InkCoreError::from(sqlite_err),
            InkCoreError::StorageIo { .. }
        ));

        let json_parse_err = serde_json::from_str::<serde_json::Value>("{invalid")
            .expect_err("malformed JSON must error");
        let json_err = StorageError::Json(json_parse_err);
        assert!(matches!(
            InkCoreError::from(json_err),
            InkCoreError::StorageIo { .. }
        ));

        assert!(matches!(
            InkCoreError::from(StorageError::LockPoisoned),
            InkCoreError::StorageIo { .. }
        ));
    }
}
