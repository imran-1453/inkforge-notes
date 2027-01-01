//! Local `SQLite` (`meta.sqlite` WAL + FTS5 + R-Tree + `LexoRank`), UI preferences persistence,
//! procedural paper templates & encrypted vault.
//!
//! Owned by Dev B (Süleyman). See `docs/specs/05_document_format_storage_and_undo.md` (`T-027`..`T-028`).

pub mod assets;
pub mod db;
pub mod doc_repo;
pub mod error;
pub mod folder_repo;
pub mod lexorank;
pub mod migrations;
pub mod page_repo;
pub mod search_repo;
pub mod sync_repo;
pub mod template;
pub mod trash_repo;
pub mod ui_prefs_repo;

use std::path::Path;

use rusqlite::Connection;

pub use db::MetaDatabase;
pub use doc_repo::{DocumentRow, FileStamp, NewDocument, SortBy, TagRow};
pub use error::StorageError;
pub use folder_repo::{FolderRow, NewFolder};
pub use lexorank::{LexoRank, LEXO_ALPHABET, LEXO_INITIAL, LEXO_MAX_LEN};
pub use migrations::CURRENT_SCHEMA_VERSION;
pub use page_repo::{BookmarkRow, PageRow};
pub use search_repo::{SearchHit, SearchQuery, SpatialRegionHit, SpatialRegionInput};
pub use sync_repo::{SyncStateRow, SYNC_STATUS_CLEAN, SYNC_STATUS_CONFLICT, SYNC_STATUS_ERROR};
pub use trash_repo::{TrashPurgeReport, TRASH_RETENTION_MS};
pub use ui_prefs_repo::{
    AppearanceEyeCareConfig, CustomPenCaseConfig, EraserPreferences, LassoFilterMask,
    NamedColorPalette, PenSlotConfig, ToolPaletteLibrary, ToolbarLayoutConfig,
    MAX_PALETTE_SWATCHES, MAX_PEN_SLOTS, MAX_RECENT_COLORS, PREF_KEY_APPEARANCE_EYE_CARE,
    PREF_KEY_ERASER_PREFS, PREF_KEY_LASSO_FILTER, PREF_KEY_PALETTE_LIBRARY, PREF_KEY_PEN_CASE,
    PREF_KEY_TOOLBAR_LAYOUT, UI_PREFS_SCHEMA_VERSION,
};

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

/// High-level facade owning a `meta.sqlite` database handle and exposing all storage repositories.
#[derive(Debug)]
pub struct StorageEngine {
    db: MetaDatabase,
}

/// A separate rollback-journal database gives imports a shared OS lock and recovery
/// an exclusive one, without holding the workspace WAL writer during file I/O.
/// Closing the connection (including process death) releases the transaction.
#[derive(Debug)]
pub struct PackageImportLease {
    _connection: Connection,
}

impl PackageImportLease {
    pub fn acquire(path: &Path, recovery: bool) -> Result<Self, StorageError> {
        let conn = Connection::open(path)?;
        if recovery {
            conn.busy_timeout(std::time::Duration::ZERO)?;
            conn.execute_batch("BEGIN EXCLUSIVE")?;
        } else {
            conn.execute_batch("BEGIN DEFERRED; SELECT count(*) FROM sqlite_master;")?;
        }
        Ok(Self { _connection: conn })
    }
}

impl StorageEngine {
    fn durable_import<T>(
        &mut self,
        write: impl FnOnce(&mut Connection) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let conn = self.conn_mut();
        let previous: i64 = conn.query_row("PRAGMA synchronous", [], |r| r.get(0))?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        let result = write(conn);
        // A successful publication must never be reported as rolled back.
        let _ = conn.pragma_update(None, "synchronous", previous);
        result
    }

    /// Opens (or creates) a WAL-enabled `meta.sqlite` database at `path`, runs migrations,
    /// and idempotently seeds factory-default UI preferences.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let mut db = MetaDatabase::open(path)?;
        ui_prefs_repo::seed_default_ui_preferences(db.conn_mut())?;
        Ok(Self { db })
    }

    /// Opens an in-memory `meta.sqlite` database, runs migrations, and seeds default UI preferences.
    pub fn open_in_memory() -> Result<Self, StorageError> {
        let mut db = MetaDatabase::open_in_memory()?;
        ui_prefs_repo::seed_default_ui_preferences(db.conn_mut())?;
        Ok(Self { db })
    }

    /// Returns a shared reference to the underlying [`MetaDatabase`].
    #[must_use]
    pub fn db(&self) -> &MetaDatabase {
        &self.db
    }

    /// Returns a mutable reference to the underlying [`MetaDatabase`].
    #[must_use]
    pub fn db_mut(&mut self) -> &mut MetaDatabase {
        &mut self.db
    }

    /// Returns a shared reference to the underlying `rusqlite::Connection`.
    #[must_use]
    pub fn conn(&self) -> &Connection {
        self.db.conn()
    }

    /// Returns a mutable reference to the underlying `rusqlite::Connection`.
    #[must_use]
    pub fn conn_mut(&mut self) -> &mut Connection {
        self.db.conn_mut()
    }

    // --- Folder operations ---

    pub fn create_folder(&mut self, new_folder: &NewFolder) -> Result<FolderRow, StorageError> {
        folder_repo::create_folder(self.db.conn_mut(), new_folder)
    }

    pub fn get_folder(&self, folder_id: &str) -> Result<Option<FolderRow>, StorageError> {
        folder_repo::get_folder(self.db.conn(), folder_id)
    }

    pub fn list_folders(
        &self,
        parent_id: Option<&str>,
        include_trashed: bool,
    ) -> Result<Vec<FolderRow>, StorageError> {
        folder_repo::list_folders(self.db.conn(), parent_id, include_trashed)
    }

    pub fn update_folder(
        &self,
        folder_id: &str,
        name: &str,
        color_hex: &str,
        icon_name: &str,
        cover_path: Option<&str>,
        is_pinned: bool,
    ) -> Result<FolderRow, StorageError> {
        folder_repo::update_folder(
            self.db.conn(),
            folder_id,
            name,
            color_hex,
            icon_name,
            cover_path,
            is_pinned,
        )
    }

    pub fn reorder_folder(
        &mut self,
        folder_id: &str,
        prev_order_key: Option<&str>,
        next_order_key: Option<&str>,
    ) -> Result<String, StorageError> {
        folder_repo::reorder_folder(
            self.db.conn_mut(),
            folder_id,
            prev_order_key,
            next_order_key,
        )
    }

    pub fn delete_folder(&mut self, folder_id: &str) -> Result<(), StorageError> {
        folder_repo::delete_folder(self.db.conn_mut(), folder_id)
    }

    // --- Document & tag operations ---

    pub fn create_document(&mut self, new_doc: &NewDocument) -> Result<DocumentRow, StorageError> {
        doc_repo::create_document(self.db.conn_mut(), new_doc)
    }

    pub fn create_document_with_page(
        &mut self,
        new_doc: &NewDocument,
        first_page: &PageRow,
    ) -> Result<DocumentRow, StorageError> {
        doc_repo::create_document_with_page(self.db.conn_mut(), new_doc, first_page)
    }

    pub fn create_document_with_pages(
        &mut self,
        new_doc: &NewDocument,
        pages: &[PageRow],
    ) -> Result<DocumentRow, StorageError> {
        self.durable_import(|conn| doc_repo::create_document_with_pages(conn, new_doc, pages))
    }

    pub fn record_pending_package_import(&mut self, doc_id: &str) -> Result<(), StorageError> {
        self.durable_import(|conn| doc_repo::record_pending_package_import(conn, doc_id))
    }

    pub fn clear_pending_package_import(&self, doc_id: &str) -> Result<(), StorageError> {
        doc_repo::clear_pending_package_import(self.db.conn(), doc_id)
    }

    pub fn list_pending_package_imports(&self) -> Result<Vec<String>, StorageError> {
        doc_repo::list_pending_package_imports(self.db.conn())
    }

    pub fn get_document(&self, doc_id: &str) -> Result<Option<DocumentRow>, StorageError> {
        doc_repo::get_document(self.db.conn(), doc_id)
    }

    pub fn list_documents(
        &self,
        folder_id: Option<&str>,
        sort_by: SortBy,
        pin_folders_first_meta: bool,
        favorites_only: bool,
        tag_name: Option<&str>,
    ) -> Result<Vec<DocumentRow>, StorageError> {
        doc_repo::list_documents(
            self.db.conn(),
            folder_id,
            sort_by,
            pin_folders_first_meta,
            favorites_only,
            tag_name,
        )
    }

    pub fn update_title(&self, doc_id: &str, new_title: &str) -> Result<(), StorageError> {
        doc_repo::update_title(self.db.conn(), doc_id, new_title)
    }

    pub fn update_file_stamp(&self, doc_id: &str, stamp: FileStamp) -> Result<(), StorageError> {
        doc_repo::update_file_stamp(self.db.conn(), doc_id, stamp)
    }

    pub fn set_favorite(&self, doc_id: &str, is_favorite: bool) -> Result<(), StorageError> {
        doc_repo::set_favorite(self.db.conn(), doc_id, is_favorite)
    }

    pub fn set_locked(
        &mut self,
        doc_id: &str,
        is_locked: bool,
        vault_key_id: Option<&str>,
    ) -> Result<(), StorageError> {
        doc_repo::set_locked(self.db.conn_mut(), doc_id, is_locked, vault_key_id)
    }

    pub fn move_documents_batch(
        &mut self,
        doc_ids: &[String],
        target_folder_id: Option<&str>,
    ) -> Result<usize, StorageError> {
        doc_repo::move_documents_batch(self.db.conn_mut(), doc_ids, target_folder_id)
    }

    pub fn reorder_document(
        &mut self,
        doc_id: &str,
        prev_order_key: Option<&str>,
        next_order_key: Option<&str>,
    ) -> Result<String, StorageError> {
        doc_repo::reorder_document(self.db.conn_mut(), doc_id, prev_order_key, next_order_key)
    }

    pub fn list_tags(&self) -> Result<Vec<TagRow>, StorageError> {
        doc_repo::list_tags(self.db.conn())
    }

    pub fn add_tag_to_document(
        &mut self,
        doc_id: &str,
        tag_id: &str,
        tag_name: &str,
        color_hex: &str,
    ) -> Result<TagRow, StorageError> {
        doc_repo::add_tag_to_document(self.db.conn_mut(), doc_id, tag_id, tag_name, color_hex)
    }

    pub fn remove_tag_from_document(
        &self,
        doc_id: &str,
        tag_name: &str,
    ) -> Result<bool, StorageError> {
        doc_repo::remove_tag_from_document(self.db.conn(), doc_id, tag_name)
    }

    // --- Page & bookmark operations ---

    pub fn upsert_page(&self, page: &PageRow) -> Result<(), StorageError> {
        page_repo::upsert_page(self.db.conn(), page)
    }

    pub fn sync_document_pages(
        &mut self,
        document_id: &str,
        page_order: &[String],
        changed: &[PageRow],
    ) -> Result<(), StorageError> {
        page_repo::sync_document_pages(self.db.conn_mut(), document_id, page_order, changed)
    }

    pub fn list_pages(&self, document_id: &str) -> Result<Vec<PageRow>, StorageError> {
        page_repo::list_pages(self.db.conn(), document_id)
    }

    pub fn reorder_page(
        &mut self,
        page_id: &str,
        prev_order_key: Option<&str>,
        next_order_key: Option<&str>,
    ) -> Result<String, StorageError> {
        page_repo::reorder_page(self.db.conn_mut(), page_id, prev_order_key, next_order_key)
    }

    pub fn list_ocr_dirty_pages(&self, limit: u32) -> Result<Vec<PageRow>, StorageError> {
        page_repo::list_ocr_dirty_pages(self.db.conn(), limit)
    }

    pub fn mark_ocr_clean(&self, page_id: &str) -> Result<(), StorageError> {
        page_repo::mark_ocr_clean(self.db.conn(), page_id)
    }

    pub fn add_bookmark(&self, bookmark: &BookmarkRow) -> Result<(), StorageError> {
        page_repo::add_bookmark(self.db.conn(), bookmark)
    }

    pub fn list_bookmarks(&self, document_id: &str) -> Result<Vec<BookmarkRow>, StorageError> {
        page_repo::list_bookmarks(self.db.conn(), document_id)
    }

    pub fn delete_bookmark(&self, bookmark_id: &str) -> Result<bool, StorageError> {
        page_repo::delete_bookmark(self.db.conn(), bookmark_id)
    }

    // --- FTS5 search & R-Tree spatial operations ---

    pub fn index_fts_text(
        &mut self,
        doc_id: &str,
        page_id: &str,
        source_kind: &str,
        content: &str,
    ) -> Result<bool, StorageError> {
        search_repo::index_fts_text(self.db.conn_mut(), doc_id, page_id, source_kind, content)
    }

    pub fn index_fts_text_with_policy(
        &mut self,
        doc_id: &str,
        page_id: &str,
        source_kind: &str,
        content: &str,
        allow_locked_indexing: bool,
    ) -> Result<bool, StorageError> {
        search_repo::index_fts_text_with_policy(
            self.db.conn_mut(),
            doc_id,
            page_id,
            source_kind,
            content,
            allow_locked_indexing,
        )
    }

    pub fn search_fts5(&self, query: &SearchQuery) -> Result<Vec<SearchHit>, StorageError> {
        search_repo::search_fts5(self.db.conn(), query)
    }

    pub fn insert_spatial_region(
        &mut self,
        input: &SpatialRegionInput,
    ) -> Result<i64, StorageError> {
        search_repo::insert_spatial_region(self.db.conn_mut(), input)
    }

    pub fn delete_page_spatial_regions(&mut self, page_id: &str) -> Result<usize, StorageError> {
        search_repo::delete_page_spatial_regions(self.db.conn_mut(), page_id)
    }

    pub fn query_spatial_regions(
        &self,
        page_id: &str,
        min_x: f64,
        max_x: f64,
        min_y: f64,
        max_y: f64,
    ) -> Result<Vec<SpatialRegionHit>, StorageError> {
        search_repo::query_spatial_regions(self.db.conn(), page_id, min_x, max_x, min_y, max_y)
    }

    // --- Trash operations ---

    pub fn soft_delete_document(&self, doc_id: &str, now_ms: i64) -> Result<(), StorageError> {
        trash_repo::soft_delete_document(self.db.conn(), doc_id, now_ms)
    }

    pub fn soft_delete_folder(&mut self, folder_id: &str, now_ms: i64) -> Result<(), StorageError> {
        trash_repo::soft_delete_folder(self.db.conn_mut(), folder_id, now_ms)
    }

    pub fn restore_document(&self, doc_id: &str, now_ms: i64) -> Result<(), StorageError> {
        trash_repo::restore_document(self.db.conn(), doc_id, now_ms)
    }

    pub fn restore_folder(&mut self, folder_id: &str, now_ms: i64) -> Result<(), StorageError> {
        trash_repo::restore_folder(self.db.conn_mut(), folder_id, now_ms)
    }

    pub fn list_trashed_documents(&self) -> Result<Vec<DocumentRow>, StorageError> {
        trash_repo::list_trashed_documents(self.db.conn())
    }

    pub fn delete_trashed_documents(
        &mut self,
        ids: &[String],
    ) -> Result<TrashPurgeReport, StorageError> {
        trash_repo::delete_trashed_items(self.db.conn_mut(), ids, &[])
    }

    pub fn purge_expired_trash(&mut self, now_ms: i64) -> Result<TrashPurgeReport, StorageError> {
        trash_repo::purge_expired_trash(self.db.conn_mut(), now_ms)
    }

    // --- Sync state operations ---

    pub fn upsert_sync_state(&self, state: &SyncStateRow) -> Result<(), StorageError> {
        sync_repo::upsert_sync_state(self.db.conn(), state)
    }

    pub fn get_sync_state(&self, document_id: &str) -> Result<Option<SyncStateRow>, StorageError> {
        sync_repo::get_sync_state(self.db.conn(), document_id)
    }

    pub fn list_pending_sync_states(&self) -> Result<Vec<SyncStateRow>, StorageError> {
        sync_repo::list_pending_sync_states(self.db.conn())
    }

    pub fn mark_sync_conflict(
        &self,
        document_id: &str,
        remote_etag: Option<&str>,
        error_message: &str,
    ) -> Result<(), StorageError> {
        sync_repo::mark_sync_conflict(self.db.conn(), document_id, remote_etag, error_message)
    }

    // --- UI preferences operations ---

    pub fn get_ui_preference_json(&self, key: &str) -> Result<Option<String>, StorageError> {
        ui_prefs_repo::get_ui_preference_json(self.db.conn(), key)
    }

    pub fn set_ui_preference_json(
        &self,
        key: &str,
        schema_version: u16,
        payload_json: &str,
    ) -> Result<(), StorageError> {
        ui_prefs_repo::set_ui_preference_json(self.db.conn(), key, schema_version, payload_json)
    }

    pub fn reset_ui_preferences(&mut self) -> Result<(), StorageError> {
        ui_prefs_repo::reset_ui_preferences(self.db.conn_mut())
    }

    pub fn get_pen_case(&self) -> Result<CustomPenCaseConfig, StorageError> {
        ui_prefs_repo::get_pen_case(self.db.conn())
    }

    pub fn save_pen_case(&self, config: &CustomPenCaseConfig) -> Result<(), StorageError> {
        ui_prefs_repo::save_pen_case(self.db.conn(), config)
    }

    pub fn set_active_palette_for_tool(
        &self,
        tool_kind: &str,
        palette_id: &str,
    ) -> Result<ToolPaletteLibrary, StorageError> {
        ui_prefs_repo::set_active_palette_for_tool(self.db.conn(), tool_kind, palette_id)
    }

    pub fn export_palette_json(&self, palette_id: &str) -> Result<String, StorageError> {
        ui_prefs_repo::export_palette_json(self.db.conn(), palette_id)
    }

    pub fn import_palette_json(&self, raw_json: &str) -> Result<String, StorageError> {
        ui_prefs_repo::import_palette_json(self.db.conn(), raw_json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_a4_dimensions_are_exact() {
        assert!((ISO_A4_PT.width_pt - 595.28).abs() < 1e-3);
        assert!((ISO_A4_PT.height_pt - 841.89).abs() < 1e-3);
    }
}

/// Authenticated note storage and workspace vault sessions.
pub mod vault;
