//! Forward-only `PRAGMA user_version` schema migrations for `meta.sqlite`.

use rusqlite::{Connection, TransactionBehavior};

use crate::error::StorageError;

/// Latest `meta.sqlite` schema version understood by this build.
pub const CURRENT_SCHEMA_VERSION: i64 = 1;

const SCHEMA_V1_DDL: &str = r"
CREATE TABLE IF NOT EXISTS folders (
    id            TEXT PRIMARY KEY,
    parent_id     TEXT REFERENCES folders(id) ON DELETE RESTRICT,
    name          TEXT NOT NULL,
    order_key     TEXT NOT NULL,
    color_hex     TEXT NOT NULL DEFAULT '#3B82F6',
    icon_name     TEXT NOT NULL DEFAULT 'folder.fill',
    cover_path    TEXT,
    is_pinned     INTEGER NOT NULL DEFAULT 0,
    trashed_at_ms INTEGER,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS documents (
    id               TEXT PRIMARY KEY,
    folder_id        TEXT REFERENCES folders(id) ON DELETE SET NULL,
    title            TEXT NOT NULL,
    doc_kind         INTEGER NOT NULL DEFAULT 0,
    package_rel_path TEXT NOT NULL UNIQUE,
    order_key        TEXT NOT NULL,
    page_count       INTEGER NOT NULL DEFAULT 1,
    cover_ref        TEXT,
    thumb_rel_path   TEXT,
    is_favorite      INTEGER NOT NULL DEFAULT 0,
    is_locked        INTEGER NOT NULL DEFAULT 0,
    vault_key_id     TEXT,
    stamp_mtime_ms   INTEGER NOT NULL,
    stamp_size       INTEGER NOT NULL DEFAULT 0,
    stamp_file_id    INTEGER NOT NULL DEFAULT 0,
    trashed_at_ms    INTEGER,
    created_at_ms    INTEGER NOT NULL,
    updated_at_ms    INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS pages (
    id             TEXT PRIMARY KEY,
    document_id    TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    order_key      TEXT NOT NULL,
    width_pt       REAL NOT NULL,
    height_pt      REAL NOT NULL,
    rotation_deg   INTEGER NOT NULL DEFAULT 0,
    template_json  TEXT,
    pdf_hash       TEXT,
    pdf_page_index INTEGER,
    stroke_count   INTEGER NOT NULL DEFAULT 0,
    ocr_dirty      INTEGER NOT NULL DEFAULT 1,
    updated_at_ms  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS tags (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE COLLATE NOCASE,
    color_hex  TEXT NOT NULL DEFAULT '#64748B'
);

CREATE TABLE IF NOT EXISTS document_tags (
    document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    tag_id      TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (document_id, tag_id)
);

CREATE TABLE IF NOT EXISTS bookmarks (
    id            TEXT PRIMARY KEY,
    document_id   TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    page_id       TEXT NOT NULL REFERENCES pages(id) ON DELETE CASCADE,
    title         TEXT NOT NULL,
    color_hex     TEXT NOT NULL DEFAULT '#F59E0B',
    icon_name     TEXT NOT NULL DEFAULT 'bookmark.fill',
    rel_x         REAL NOT NULL DEFAULT 0.0,
    rel_y         REAL NOT NULL DEFAULT 0.0,
    rel_w         REAL NOT NULL DEFAULT 1.0,
    rel_h         REAL NOT NULL DEFAULT 1.0,
    created_at_ms INTEGER NOT NULL
);

CREATE VIRTUAL TABLE IF NOT EXISTS ocr_fts5 USING fts5(
    document_id UNINDEXED,
    page_id     UNINDEXED,
    source_kind UNINDEXED,
    content,
    tokenize = 'unicode61 remove_diacritics 2'
);

CREATE VIRTUAL TABLE IF NOT EXISTS spatial_regions USING rtree(
    region_id,
    min_x, max_x,
    min_y, max_y
);

CREATE TABLE IF NOT EXISTS spatial_region_meta (
    region_id   INTEGER PRIMARY KEY AUTOINCREMENT,
    page_id     TEXT NOT NULL REFERENCES pages(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL,
    ref_id      TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sync_state (
    document_id       TEXT PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE,
    provider          TEXT NOT NULL,
    remote_id         TEXT,
    remote_etag       TEXT,
    last_synced_hlc   TEXT,
    pending_chunks    TEXT NOT NULL DEFAULT '[]',
    conflict_status   INTEGER NOT NULL DEFAULT 0,
    last_error        TEXT,
    updated_at_ms     INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS ui_preferences (
    pref_key        TEXT PRIMARY KEY NOT NULL,
    schema_version  INTEGER NOT NULL,
    payload_json    TEXT NOT NULL,
    updated_unix_ms INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_folders_parent_order ON folders(parent_id, trashed_at_ms, order_key);
CREATE INDEX IF NOT EXISTS idx_docs_folder_order    ON documents(folder_id, trashed_at_ms, order_key);
CREATE INDEX IF NOT EXISTS idx_docs_updated         ON documents(trashed_at_ms, updated_at_ms DESC);
CREATE INDEX IF NOT EXISTS idx_docs_favorite        ON documents(is_favorite, trashed_at_ms);
CREATE INDEX IF NOT EXISTS idx_pages_doc_order      ON pages(document_id, order_key);
CREATE INDEX IF NOT EXISTS idx_pages_ocr_dirty      ON pages(ocr_dirty) WHERE ocr_dirty = 1;
CREATE INDEX IF NOT EXISTS idx_bookmarks_doc        ON bookmarks(document_id, page_id);
CREATE INDEX IF NOT EXISTS idx_spatial_meta_page    ON spatial_region_meta(page_id, kind);
";

/// Applies any pending forward migrations up to [`CURRENT_SCHEMA_VERSION`].
///
/// Rejects databases whose `PRAGMA user_version` exceeds [`CURRENT_SCHEMA_VERSION`]
/// with [`StorageError::UnsupportedSchemaVersion`] without mutating the database.
pub fn run_migrations(conn: &mut Connection) -> Result<(), StorageError> {
    let version: i64 = conn.query_row("PRAGMA user_version;", [], |row| row.get(0))?;
    if version > CURRENT_SCHEMA_VERSION {
        return Err(StorageError::UnsupportedSchemaVersion {
            found: version,
            max_supported: CURRENT_SCHEMA_VERSION,
        });
    }

    if version < 1 {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(SCHEMA_V1_DDL)?;
        tx.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION)?;
        tx.commit()?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use rusqlite::{params, Connection};

    use super::*;

    fn migrated_in_memory() -> Connection {
        let mut conn = Connection::open_in_memory().expect("in-memory SQLite should open");
        conn.execute_batch("PRAGMA foreign_keys = ON;")
            .expect("foreign_keys pragma should succeed");
        run_migrations(&mut conn).expect("v1 migration should succeed");
        conn
    }

    #[test]
    fn migrations_create_all_tables_and_indexes_idempotently() {
        let mut conn = migrated_in_memory();
        // Second invocation must be a clean no-op.
        run_migrations(&mut conn).expect("idempotent re-run should succeed");

        let version: i64 = conn
            .query_row("PRAGMA user_version;", [], |row| row.get(0))
            .expect("user_version query should succeed");
        assert_eq!(version, CURRENT_SCHEMA_VERSION);

        let mut stmt = conn
            .prepare("SELECT type, name FROM sqlite_master WHERE type IN ('table', 'index')")
            .expect("sqlite_master query should prepare");
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .expect("sqlite_master query should run");

        let mut tables = BTreeSet::new();
        let mut indexes = BTreeSet::new();
        for item in rows {
            let (kind, name) = item.expect("row should decode");
            if kind == "table" {
                tables.insert(name);
            } else {
                indexes.insert(name);
            }
        }

        for expected_table in [
            "folders",
            "documents",
            "pages",
            "tags",
            "document_tags",
            "bookmarks",
            "ocr_fts5",
            "spatial_regions",
            "spatial_region_meta",
            "sync_state",
            "ui_preferences",
        ] {
            assert!(
                tables.contains(expected_table),
                "missing table {expected_table}"
            );
        }

        for expected_index in [
            "idx_folders_parent_order",
            "idx_docs_folder_order",
            "idx_docs_updated",
            "idx_docs_favorite",
            "idx_pages_doc_order",
            "idx_pages_ocr_dirty",
            "idx_bookmarks_doc",
            "idx_spatial_meta_page",
        ] {
            assert!(
                indexes.contains(expected_index),
                "missing index {expected_index}"
            );
        }
    }

    #[test]
    fn migrations_reject_newer_schema_version() {
        let mut conn = Connection::open_in_memory().expect("in-memory SQLite should open");
        conn.pragma_update(None, "user_version", 42_i64)
            .expect("setting user_version should succeed");

        let err = run_migrations(&mut conn).expect_err("newer schema version must fail");
        assert!(matches!(
            err,
            StorageError::UnsupportedSchemaVersion {
                found: 42,
                max_supported: CURRENT_SCHEMA_VERSION,
            }
        ));
    }

    #[test]
    fn migrations_fts5_turkish_diacritic_smoke() {
        let conn = migrated_in_memory();
        conn.execute(
            "INSERT INTO ocr_fts5 (document_id, page_id, source_kind, content) VALUES (?1, ?2, ?3, ?4)",
            params!["doc1", "page1", "handwriting", "İstanbul'da Öğrenci Çözümleri"],
        )
        .expect("FTS5 insert should succeed");

        for query in ["istanbul", "ogrenci", "cozum*"] {
            let hit_count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM ocr_fts5 WHERE ocr_fts5 MATCH ?1",
                    params![query],
                    |row| row.get(0),
                )
                .expect("FTS5 match query should succeed");
            assert_eq!(hit_count, 1, "expected match for query '{query}'");
        }
    }

    #[test]
    fn migrations_rtree_spatial_smoke() {
        let conn = migrated_in_memory();
        conn.execute(
            "INSERT INTO spatial_regions (region_id, min_x, max_x, min_y, max_y) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![1_i64, 10.0_f64, 50.0_f64, 10.0_f64, 40.0_f64],
        )
        .expect("R-Tree insert 1 should succeed");
        conn.execute(
            "INSERT INTO spatial_regions (region_id, min_x, max_x, min_y, max_y) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![2_i64, 200.0_f64, 260.0_f64, 200.0_f64, 240.0_f64],
        )
        .expect("R-Tree insert 2 should succeed");

        let matched_id: i64 = conn
            .query_row(
                "SELECT region_id FROM spatial_regions WHERE max_x >= ?1 AND min_x <= ?2 AND max_y >= ?3 AND min_y <= ?4",
                params![25.0_f64, 60.0_f64, 20.0_f64, 50.0_f64],
                |row| row.get(0),
            )
            .expect("R-Tree range query should succeed");
        assert_eq!(matched_id, 1);
    }

    #[test]
    fn migrations_enforce_foreign_key_constraints() {
        let conn = migrated_in_memory();
        let orphan_page = conn.execute(
            "INSERT INTO pages (id, document_id, order_key, width_pt, height_pt, updated_at_ms) \
             VALUES ('p1', 'missing_doc', '0|hzzzzz:', 595.28, 841.89, 1000)",
            [],
        );
        assert!(
            orphan_page.is_err(),
            "foreign_keys=ON must reject page referencing missing document"
        );
    }
}
