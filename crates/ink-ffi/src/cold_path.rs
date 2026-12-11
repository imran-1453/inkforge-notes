//! Cold-path `UniFFI` bridge for document persistence, `SQLite`, CRDT, cloud sync & study tools.
//!
//! Owned by Dev B (Süleyman). See `docs/CONTRACTS.md` §4 & §8.6 and `docs/specs/05..08`.
//! Never invoke functions in this module from the 240 Hz drawing/render thread.

use std::sync::{Arc, Mutex};

use ink_contracts::InkCoreError;
use ink_storage::{StorageEngine, StorageError};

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

impl From<StorageError> for ColdCoreError {
    fn from(value: StorageError) -> Self {
        Self::from(InkCoreError::from(value))
    }
}

/// Cold-path `UniFFI` store for all `CONTRACTS.md` §8 UI, pen-case, toolbar, eraser,
/// tool-isolated palette, and appearance/eye-care preferences.
///
/// Dev A's editor UI (`T-019`..`T-023`) and Dev B's Settings UI share this zero-SQLite-coupling
/// handle without ever touching `rusqlite` directly.
#[derive(Debug, uniffi::Object)]
pub struct UiPreferencesStore {
    engine: Mutex<StorageEngine>,
}

#[uniffi::export]
impl UiPreferencesStore {
    /// Opens (or initializes) a WAL-enabled `meta.sqlite` database at `db_path` and seeds defaults.
    #[uniffi::constructor]
    pub fn open(db_path: String) -> Result<Arc<Self>, ColdCoreError> {
        let engine = StorageEngine::open(db_path)?;
        Ok(Arc::new(Self {
            engine: Mutex::new(engine),
        }))
    }

    /// Opens an isolated in-memory `meta.sqlite` store seeded with factory-default UI preferences.
    #[uniffi::constructor]
    pub fn open_in_memory() -> Result<Arc<Self>, ColdCoreError> {
        let engine = StorageEngine::open_in_memory()?;
        Ok(Arc::new(Self {
            engine: Mutex::new(engine),
        }))
    }

    /// Reads the canonical JSON payload for a `CONTRACTS.md` §8.6 preference key.
    #[allow(clippy::needless_pass_by_value)]
    pub fn get_ui_preference_json(&self, key: String) -> Result<Option<String>, ColdCoreError> {
        let guard = self
            .engine
            .lock()
            .map_err(|_| ColdCoreError::from(StorageError::LockPoisoned))?;
        Ok(guard.get_ui_preference_json(&key)?)
    }

    /// Validates and atomically persists a canonical `CONTRACTS.md` §8.6 JSON preference payload.
    #[allow(clippy::needless_pass_by_value)]
    pub fn set_ui_preference_json(
        &self,
        key: String,
        schema_version: u16,
        payload_json: String,
    ) -> Result<(), ColdCoreError> {
        let guard = self
            .engine
            .lock()
            .map_err(|_| ColdCoreError::from(StorageError::LockPoisoned))?;
        guard.set_ui_preference_json(&key, schema_version, &payload_json)?;
        Ok(())
    }

    /// Resets all 6 canonical UI preference records back to factory defaults.
    pub fn reset_ui_preferences(&self) -> Result<(), ColdCoreError> {
        let mut guard = self
            .engine
            .lock()
            .map_err(|_| ColdCoreError::from(StorageError::LockPoisoned))?;
        guard.reset_ui_preferences()?;
        Ok(())
    }

    /// Exports a named color palette as canonical `NamedColorPalette` JSON.
    #[allow(clippy::needless_pass_by_value)]
    pub fn export_palette_json(&self, palette_id: String) -> Result<String, ColdCoreError> {
        let guard = self
            .engine
            .lock()
            .map_err(|_| ColdCoreError::from(StorageError::LockPoisoned))?;
        Ok(guard.export_palette_json(&palette_id)?)
    }

    /// Validates and imports a `NamedColorPalette` JSON string, returning its `palette_id`.
    #[allow(clippy::needless_pass_by_value)]
    pub fn import_palette_json(&self, raw_json: String) -> Result<String, ColdCoreError> {
        let guard = self
            .engine
            .lock()
            .map_err(|_| ColdCoreError::from(StorageError::LockPoisoned))?;
        Ok(guard.import_palette_json(&raw_json)?)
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

    #[test]
    fn ui_preferences_store_in_memory_roundtrip_and_reset() {
        let store = UiPreferencesStore::open_in_memory().expect("in-memory store");
        let initial_json = store
            .get_ui_preference_json("appearance_eye_care".to_owned())
            .expect("read seeded appearance")
            .expect("seeded row exists");
        assert!(initial_json.contains("\"accent_theme_id\":\"inkBlue\""));

        let updated = r#"{
            "schema_version": 1,
            "color_scheme": "dark",
            "accent_theme_id": "forestGreen",
            "alternate_app_icon_name": "InkForgeEmerald",
            "smart_dark_paper_enabled": true,
            "paper_warmth": 0.65,
            "export_with_original_light_paper": true,
            "all_masking_tapes_hidden": false
        }"#;
        store
            .set_ui_preference_json("appearance_eye_care".to_owned(), 1, updated.to_owned())
            .expect("save updated appearance");

        let read_back = store
            .get_ui_preference_json("appearance_eye_care".to_owned())
            .expect("read updated")
            .expect("updated row exists");
        assert!(read_back.contains("\"forestGreen\""));
        assert!(read_back.contains("\"smart_dark_paper_enabled\": true"));

        store.reset_ui_preferences().expect("reset defaults");
        let reset_back = store
            .get_ui_preference_json("appearance_eye_care".to_owned())
            .expect("read reset")
            .expect("reset row exists");
        assert!(reset_back.contains("\"accent_theme_id\":\"inkBlue\""));
    }

    #[test]
    fn ui_preferences_store_rejects_empty_pen_case_with_invalid_argument() {
        let store = UiPreferencesStore::open_in_memory().expect("in-memory store");
        let empty_pen_case = r#"{
            "schema_version": 1,
            "max_slots": 16,
            "active_slot_id": "none",
            "previous_writing_slot_id": null,
            "global_stability": 3,
            "slots": []
        }"#;
        let err = store
            .set_ui_preference_json("pen_case".to_owned(), 1, empty_pen_case.to_owned())
            .expect_err("0-pen case must fail");
        assert!(matches!(err, ColdCoreError::InvalidArgument { .. }));
    }

    #[test]
    fn ui_preferences_store_palette_json_export_and_import() {
        let store = UiPreferencesStore::open_in_memory().expect("in-memory store");
        let custom_palette = r#"{
            "palette_id": "custom-autumn-study",
            "name": "Sonbahar Notları",
            "is_builtin": false,
            "swatches_rgba_packed": [4278190080, 4280431576, 4282086364]
        }"#;
        let imported_id = store
            .import_palette_json(custom_palette.to_owned())
            .expect("import custom palette");
        assert_eq!(imported_id, "custom-autumn-study");

        let exported = store
            .export_palette_json("custom-autumn-study".to_owned())
            .expect("export custom palette");
        assert!(exported.contains("\"Sonbahar Notları\""));
        assert!(exported.contains("4282086364"));
    }
}
