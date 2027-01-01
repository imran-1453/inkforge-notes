//! Document repository: CRUD, APFS/filesystem stamp cache updates, multi-criteria sorting,
//! batch moves, O(1) `LexoRank` reordering, tags, favorites, and lock-state transitions.

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::db::MetaDatabase;
use crate::error::StorageError;
use crate::lexorank::LexoRank;
use crate::page_repo::{write_page_row, PageRow};

/// Workspace document sort order (`docs/specs/05_document_format_storage_and_undo.md` §3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SortBy {
    ModifiedDesc,
    ModifiedAsc,
    CreatedDesc,
    CreatedAsc,
    TitleAsc,
    TitleDesc,
    CustomOrderKey,
}

/// APFS / filesystem staleness fingerprint stored alongside each document row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct FileStamp {
    pub mtime_ms: i64,
    pub size: i64,
    pub file_id: i64,
}

/// Persisted document metadata row in `meta.sqlite::documents`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentRow {
    pub id: String,
    pub folder_id: Option<String>,
    pub title: String,
    pub doc_kind: i32,
    pub package_rel_path: String,
    pub order_key: String,
    pub page_count: i32,
    pub cover_ref: Option<String>,
    pub thumb_rel_path: Option<String>,
    pub is_favorite: bool,
    pub is_locked: bool,
    pub vault_key_id: Option<String>,
    pub file_stamp: FileStamp,
    pub trashed_at_ms: Option<i64>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Input payload for creating a new document metadata row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewDocument {
    pub id: String,
    pub folder_id: Option<String>,
    pub title: String,
    pub doc_kind: i32,
    pub package_rel_path: String,
    pub order_key: Option<String>,
    pub page_count: i32,
    pub cover_ref: Option<String>,
    pub thumb_rel_path: Option<String>,
    pub is_favorite: bool,
    pub is_locked: bool,
    pub vault_key_id: Option<String>,
    pub file_stamp: FileStamp,
}

impl NewDocument {
    /// Creates a notebook document descriptor with standard defaults and auto-computed `LexoRank`.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        folder_id: Option<String>,
        title: impl Into<String>,
        package_rel_path: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            folder_id,
            title: title.into(),
            doc_kind: 0,
            package_rel_path: package_rel_path.into(),
            order_key: None,
            page_count: 1,
            cover_ref: None,
            thumb_rel_path: None,
            is_favorite: false,
            is_locked: false,
            vault_key_id: None,
            file_stamp: FileStamp::default(),
        }
    }
}

/// Tag row in `meta.sqlite::tags`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagRow {
    pub id: String,
    pub name: String,
    pub color_hex: String,
}

pub(crate) fn map_document_row(row: &Row<'_>) -> rusqlite::Result<DocumentRow> {
    let is_favorite_raw: i64 = row.get(9)?;
    let is_locked_raw: i64 = row.get(10)?;
    Ok(DocumentRow {
        id: row.get(0)?,
        folder_id: row.get(1)?,
        title: row.get(2)?,
        doc_kind: row.get(3)?,
        package_rel_path: row.get(4)?,
        order_key: row.get(5)?,
        page_count: row.get(6)?,
        cover_ref: row.get(7)?,
        thumb_rel_path: row.get(8)?,
        is_favorite: is_favorite_raw != 0,
        is_locked: is_locked_raw != 0,
        vault_key_id: row.get(11)?,
        file_stamp: FileStamp {
            mtime_ms: row.get(12)?,
            size: row.get(13)?,
            file_id: row.get(14)?,
        },
        trashed_at_ms: row.get(15)?,
        created_at_ms: row.get(16)?,
        updated_at_ms: row.get(17)?,
    })
}

fn rebalance_folder_documents(
    tx: &Transaction<'_>,
    folder_id: Option<&str>,
    now_ms: i64,
) -> Result<(), StorageError> {
    let doc_ids: Vec<String> = if let Some(fid) = folder_id {
        let mut stmt = tx.prepare(
            "SELECT id FROM documents
             WHERE folder_id = ?1 AND trashed_at_ms IS NULL
             ORDER BY order_key ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![fid], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<Vec<String>>>()?
    } else {
        let mut stmt = tx.prepare(
            "SELECT id FROM documents
             WHERE folder_id IS NULL AND trashed_at_ms IS NULL
             ORDER BY order_key ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<Vec<String>>>()?
    };

    let balanced = LexoRank::generate_balanced(doc_ids.len());
    let mut update_stmt =
        tx.prepare("UPDATE documents SET order_key = ?1, updated_at_ms = ?2 WHERE id = ?3")?;
    for (id, rank) in doc_ids.iter().zip(balanced.iter()) {
        update_stmt.execute(params![rank.as_str(), now_ms, id])?;
    }
    Ok(())
}

/// Creates a new document row, computing a tail `LexoRank` if `order_key` is omitted.
pub fn create_document(
    conn: &mut Connection,
    new_doc: &NewDocument,
) -> Result<DocumentRow, StorageError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let created = insert_document(&tx, new_doc)?;
    tx.commit()?;
    Ok(created)
}

/// Creates a document row and the row of its first page in one transaction, so a failure leaves
/// neither behind.
pub fn create_document_with_page(
    conn: &mut Connection,
    new_doc: &NewDocument,
    first_page: &PageRow,
) -> Result<DocumentRow, StorageError> {
    create_document_with_pages(conn, new_doc, std::slice::from_ref(first_page))
}

/// Creates a document row and all of its initial page rows in one `BEGIN IMMEDIATE` transaction,
/// clearing any matching `pending_package_imports` journal row atomically on commit.
pub fn create_document_with_pages(
    conn: &mut Connection,
    new_doc: &NewDocument,
    pages: &[PageRow],
) -> Result<DocumentRow, StorageError> {
    let expected_count = i32::try_from(pages.len())
        .map_err(|_| StorageError::InvalidArgument("page count overflows i32".to_owned()))?;
    if pages.is_empty()
        || new_doc.page_count != expected_count
        || pages.iter().any(|p| p.document_id != new_doc.id)
    {
        return Err(StorageError::InvalidArgument(
            "pages must be non-empty, match page_count, and belong to the document".to_owned(),
        ));
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let created = insert_document(&tx, new_doc)?;
    for page in pages {
        write_page_row(&tx, page)?;
    }
    if pending_imports_table_exists(&tx)? {
        tx.execute(
            "DELETE FROM pending_package_imports WHERE id = ?1",
            params![new_doc.id],
        )?;
    }
    tx.commit()?;
    Ok(created)
}

fn pending_imports_table_exists(conn: &Connection) -> Result<bool, StorageError> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'pending_package_imports')",
        [],
        |r| r.get(0),
    )?;
    Ok(exists)
}

/// Records `doc_id` in the private `pending_package_imports` crash-recovery journal before
/// writing a new package to disk.
pub fn record_pending_package_import(
    conn: &mut Connection,
    doc_id: &str,
) -> Result<(), StorageError> {
    if doc_id.trim().is_empty() {
        return Err(StorageError::InvalidArgument(
            "document id must not be empty".to_owned(),
        ));
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS pending_package_imports (id TEXT PRIMARY KEY)")?;
    tx.execute(
        "INSERT OR REPLACE INTO pending_package_imports(id) VALUES (?1)",
        params![doc_id],
    )?;
    tx.commit()?;
    Ok(())
}

/// Removes `doc_id` from the private `pending_package_imports` journal if the table exists.
pub fn clear_pending_package_import(conn: &Connection, doc_id: &str) -> Result<(), StorageError> {
    if pending_imports_table_exists(conn)? {
        conn.execute(
            "DELETE FROM pending_package_imports WHERE id = ?1",
            params![doc_id],
        )?;
    }
    Ok(())
}

/// Lists all document IDs still recorded in `pending_package_imports` (returns empty if the
/// journal table has never been created).
pub fn list_pending_package_imports(conn: &Connection) -> Result<Vec<String>, StorageError> {
    if !pending_imports_table_exists(conn)? {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare("SELECT id FROM pending_package_imports ORDER BY id ASC")?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
}

fn insert_document(
    tx: &Transaction<'_>,
    new_doc: &NewDocument,
) -> Result<DocumentRow, StorageError> {
    if new_doc.id.trim().is_empty() {
        return Err(StorageError::InvalidArgument(
            "document id must not be empty".to_owned(),
        ));
    }
    if new_doc.title.trim().is_empty() {
        return Err(StorageError::InvalidArgument(
            "document title must not be empty".to_owned(),
        ));
    }
    if new_doc.package_rel_path.trim().is_empty() {
        return Err(StorageError::InvalidArgument(
            "document package_rel_path must not be empty".to_owned(),
        ));
    }
    if !(0..=4).contains(&new_doc.doc_kind) {
        return Err(StorageError::InvalidArgument(format!(
            "invalid doc_kind {}; expected 0..=4",
            new_doc.doc_kind
        )));
    }
    if new_doc.page_count < 0 {
        return Err(StorageError::InvalidArgument(
            "page_count must be non-negative".to_owned(),
        ));
    }

    let now_ms = MetaDatabase::now_unix_ms();

    let rank = if let Some(ref raw_key) = new_doc.order_key {
        LexoRank::parse(raw_key)?
    } else {
        let last_key: Option<String> = if let Some(ref fid) = new_doc.folder_id {
            tx.query_row(
                "SELECT MAX(order_key) FROM documents WHERE folder_id = ?1 AND trashed_at_ms IS NULL",
                params![fid],
                |row| row.get(0),
            )?
        } else {
            tx.query_row(
                "SELECT MAX(order_key) FROM documents WHERE folder_id IS NULL AND trashed_at_ms IS NULL",
                [],
                |row| row.get(0),
            )?
        };
        LexoRank::between(last_key.as_deref(), None)?
    };

    tx.execute(
        "INSERT INTO documents (
             id, folder_id, title, doc_kind, package_rel_path, order_key,
             page_count, cover_ref, thumb_rel_path, is_favorite, is_locked,
             vault_key_id, stamp_mtime_ms, stamp_size, stamp_file_id,
             trashed_at_ms, created_at_ms, updated_at_ms
         ) VALUES (
             ?1, ?2, ?3, ?4, ?5, ?6,
             ?7, ?8, ?9, ?10, ?11,
             ?12, ?13, ?14, ?15,
             NULL, ?16, ?16
         )",
        params![
            new_doc.id,
            new_doc.folder_id,
            new_doc.title,
            new_doc.doc_kind,
            new_doc.package_rel_path,
            rank.as_str(),
            new_doc.page_count,
            new_doc.cover_ref,
            new_doc.thumb_rel_path,
            i64::from(new_doc.is_favorite),
            i64::from(new_doc.is_locked),
            new_doc.vault_key_id,
            new_doc.file_stamp.mtime_ms,
            new_doc.file_stamp.size,
            new_doc.file_stamp.file_id,
            now_ms,
        ],
    )?;

    if rank.needs_rebalance() {
        rebalance_folder_documents(tx, new_doc.folder_id.as_deref(), now_ms)?;
    }

    get_document(tx, &new_doc.id)?.ok_or_else(|| StorageError::NotFound {
        entity: "document",
        id: new_doc.id.clone(),
    })
}

/// Fetches a single document by its ULID.
pub fn get_document(conn: &Connection, doc_id: &str) -> Result<Option<DocumentRow>, StorageError> {
    let row = conn
        .query_row(
            "SELECT id, folder_id, title, doc_kind, package_rel_path, order_key,
                    page_count, cover_ref, thumb_rel_path, is_favorite, is_locked,
                    vault_key_id, stamp_mtime_ms, stamp_size, stamp_file_id,
                    trashed_at_ms, created_at_ms, updated_at_ms
             FROM documents
             WHERE id = ?1",
            params![doc_id],
            map_document_row,
        )
        .optional()?;
    Ok(row)
}

/// Lists active (non-trashed) documents with optional folder, favorites, and tag filters.
pub fn list_documents(
    conn: &Connection,
    folder_id: Option<&str>,
    sort_by: SortBy,
    pin_folders_first_meta: bool,
    favorites_only: bool,
    tag_name: Option<&str>,
) -> Result<Vec<DocumentRow>, StorageError> {
    let sort_clause = match sort_by {
        SortBy::ModifiedDesc => "d.updated_at_ms DESC, d.id ASC",
        SortBy::ModifiedAsc => "d.updated_at_ms ASC, d.id ASC",
        SortBy::CreatedDesc => "d.created_at_ms DESC, d.id ASC",
        SortBy::CreatedAsc => "d.created_at_ms ASC, d.id ASC",
        SortBy::TitleAsc => "d.title COLLATE NOCASE ASC, d.id ASC",
        SortBy::TitleDesc => "d.title COLLATE NOCASE DESC, d.id ASC",
        SortBy::CustomOrderKey => "d.order_key ASC, d.id ASC",
    };

    let pin_prefix = if pin_folders_first_meta {
        "CASE WHEN d.folder_id IS NOT NULL THEN 0 ELSE 1 END ASC, "
    } else {
        ""
    };

    let fav_clause = if favorites_only {
        " AND d.is_favorite = 1"
    } else {
        ""
    };

    let join_clause = if tag_name.is_some() {
        " INNER JOIN document_tags dt ON dt.document_id = d.id
          INNER JOIN tags t ON t.id = dt.tag_id"
    } else {
        ""
    };

    let sql = format!(
        "SELECT d.id, d.folder_id, d.title, d.doc_kind, d.package_rel_path, d.order_key,
                d.page_count, d.cover_ref, d.thumb_rel_path, d.is_favorite, d.is_locked,
                d.vault_key_id, d.stamp_mtime_ms, d.stamp_size, d.stamp_file_id,
                d.trashed_at_ms, d.created_at_ms, d.updated_at_ms
         FROM documents d{join_clause}
         WHERE d.trashed_at_ms IS NULL{fav_clause}
           AND (?1 IS NULL OR d.folder_id = ?1)
           AND (?2 IS NULL OR t.name = ?2 COLLATE NOCASE)
         ORDER BY {pin_prefix}{sort_clause}"
    );

    if tag_name.is_some() {
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![folder_id, tag_name], map_document_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    } else {
        let sql_no_tag = format!(
            "SELECT d.id, d.folder_id, d.title, d.doc_kind, d.package_rel_path, d.order_key,
                    d.page_count, d.cover_ref, d.thumb_rel_path, d.is_favorite, d.is_locked,
                    d.vault_key_id, d.stamp_mtime_ms, d.stamp_size, d.stamp_file_id,
                    d.trashed_at_ms, d.created_at_ms, d.updated_at_ms
             FROM documents d
             WHERE d.trashed_at_ms IS NULL{fav_clause}
               AND (?1 IS NULL OR d.folder_id = ?1)
             ORDER BY {pin_prefix}{sort_clause}"
        );
        let mut stmt = conn.prepare(&sql_no_tag)?;
        let rows = stmt.query_map(params![folder_id], map_document_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

/// Renames a document and bumps `updated_at_ms`.
pub fn update_title(conn: &Connection, doc_id: &str, new_title: &str) -> Result<(), StorageError> {
    if new_title.trim().is_empty() {
        return Err(StorageError::InvalidArgument(
            "document title must not be empty".to_owned(),
        ));
    }
    let now_ms = MetaDatabase::now_unix_ms();
    let affected = conn.execute(
        "UPDATE documents SET title = ?1, updated_at_ms = ?2 WHERE id = ?3",
        params![new_title, now_ms, doc_id],
    )?;
    if affected == 0 {
        return Err(StorageError::NotFound {
            entity: "document",
            id: doc_id.to_owned(),
        });
    }
    Ok(())
}

/// Updates the APFS/filesystem cache validation stamp (`mtime_ms`, `size`, `file_id`).
pub fn update_file_stamp(
    conn: &Connection,
    doc_id: &str,
    stamp: FileStamp,
) -> Result<(), StorageError> {
    let now_ms = MetaDatabase::now_unix_ms();
    let affected = conn.execute(
        "UPDATE documents
         SET stamp_mtime_ms = ?1, stamp_size = ?2, stamp_file_id = ?3, updated_at_ms = ?4
         WHERE id = ?5",
        params![stamp.mtime_ms, stamp.size, stamp.file_id, now_ms, doc_id],
    )?;
    if affected == 0 {
        return Err(StorageError::NotFound {
            entity: "document",
            id: doc_id.to_owned(),
        });
    }
    Ok(())
}

/// Toggles the favorite flag on a document.
pub fn set_favorite(
    conn: &Connection,
    doc_id: &str,
    is_favorite: bool,
) -> Result<(), StorageError> {
    let now_ms = MetaDatabase::now_unix_ms();
    let affected = conn.execute(
        "UPDATE documents SET is_favorite = ?1, updated_at_ms = ?2 WHERE id = ?3",
        params![i64::from(is_favorite), now_ms, doc_id],
    )?;
    if affected == 0 {
        return Err(StorageError::NotFound {
            entity: "document",
            id: doc_id.to_owned(),
        });
    }
    Ok(())
}

/// Sets the vault lock state of a document.
///
/// Privacy guard: when locking a document (`is_locked == true`), any existing plaintext rows
/// for `doc_id` in `ocr_fts5` are immediately purged in the same transaction.
pub fn set_locked(
    conn: &mut Connection,
    doc_id: &str,
    is_locked: bool,
    vault_key_id: Option<&str>,
) -> Result<(), StorageError> {
    let now_ms = MetaDatabase::now_unix_ms();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let affected = tx.execute(
        "UPDATE documents
         SET is_locked = ?1, vault_key_id = ?2, updated_at_ms = ?3
         WHERE id = ?4",
        params![i64::from(is_locked), vault_key_id, now_ms, doc_id],
    )?;
    if affected == 0 {
        return Err(StorageError::NotFound {
            entity: "document",
            id: doc_id.to_owned(),
        });
    }
    if is_locked {
        tx.execute(
            "DELETE FROM ocr_fts5 WHERE document_id = ?1",
            params![doc_id],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Moves a batch of documents into `target_folder_id` (`None` = root) inside one atomic transaction.
pub fn move_documents_batch(
    conn: &mut Connection,
    doc_ids: &[String],
    target_folder_id: Option<&str>,
) -> Result<usize, StorageError> {
    if doc_ids.is_empty() {
        return Ok(0);
    }
    let now_ms = MetaDatabase::now_unix_ms();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    if let Some(fid) = target_folder_id {
        let exists: Option<i64> = tx
            .query_row("SELECT 1 FROM folders WHERE id = ?1", params![fid], |r| {
                r.get(0)
            })
            .optional()?;
        if exists.is_none() {
            return Err(StorageError::NotFound {
                entity: "folder",
                id: fid.to_owned(),
            });
        }
    }

    let mut moved = 0_usize;
    {
        let mut stmt =
            tx.prepare("UPDATE documents SET folder_id = ?1, updated_at_ms = ?2 WHERE id = ?3")?;
        for doc_id in doc_ids {
            moved += stmt.execute(params![target_folder_id, now_ms, doc_id])?;
        }
    }
    tx.commit()?;
    Ok(moved)
}

/// Reorders a document in O(1) using `LexoRank::between`, automatically rebalancing its folder
/// inside `BEGIN IMMEDIATE` when `needs_rebalance()` is true.
pub fn reorder_document(
    conn: &mut Connection,
    doc_id: &str,
    prev_order_key: Option<&str>,
    next_order_key: Option<&str>,
) -> Result<String, StorageError> {
    let now_ms = MetaDatabase::now_unix_ms();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    let folder_id: Option<String> = tx
        .query_row(
            "SELECT folder_id FROM documents WHERE id = ?1",
            params![doc_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| StorageError::NotFound {
            entity: "document",
            id: doc_id.to_owned(),
        })?;

    let rank = LexoRank::between(prev_order_key, next_order_key)?;
    tx.execute(
        "UPDATE documents SET order_key = ?1, updated_at_ms = ?2 WHERE id = ?3",
        params![rank.as_str(), now_ms, doc_id],
    )?;

    let final_key = if rank.needs_rebalance() {
        rebalance_folder_documents(&tx, folder_id.as_deref(), now_ms)?;
        tx.query_row(
            "SELECT order_key FROM documents WHERE id = ?1",
            params![doc_id],
            |row| row.get(0),
        )?
    } else {
        rank.into_string()
    };

    tx.commit()?;
    Ok(final_key)
}

/// Lists all workspace tags sorted case-insensitively by name.
pub fn list_tags(conn: &Connection) -> Result<Vec<TagRow>, StorageError> {
    let mut stmt = conn
        .prepare("SELECT id, name, color_hex FROM tags ORDER BY name COLLATE NOCASE ASC, id ASC")?;
    let rows = stmt.query_map([], |row| {
        Ok(TagRow {
            id: row.get(0)?,
            name: row.get(1)?,
            color_hex: row.get(2)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Attaches a tag (creating it if no case-insensitive match exists) to a document.
pub fn add_tag_to_document(
    conn: &mut Connection,
    doc_id: &str,
    tag_id: &str,
    tag_name: &str,
    color_hex: &str,
) -> Result<TagRow, StorageError> {
    let trimmed_name = tag_name.trim();
    if trimmed_name.is_empty() {
        return Err(StorageError::InvalidArgument(
            "tag name must not be empty".to_owned(),
        ));
    }
    if tag_id.trim().is_empty() {
        return Err(StorageError::InvalidArgument(
            "tag id must not be empty".to_owned(),
        ));
    }

    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let doc_exists: Option<i64> = tx
        .query_row(
            "SELECT 1 FROM documents WHERE id = ?1",
            params![doc_id],
            |r| r.get(0),
        )
        .optional()?;
    if doc_exists.is_none() {
        return Err(StorageError::NotFound {
            entity: "document",
            id: doc_id.to_owned(),
        });
    }

    let existing_tag: Option<TagRow> = tx
        .query_row(
            "SELECT id, name, color_hex FROM tags WHERE name = ?1 COLLATE NOCASE",
            params![trimmed_name],
            |row| {
                Ok(TagRow {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    color_hex: row.get(2)?,
                })
            },
        )
        .optional()?;

    let tag = if let Some(tag) = existing_tag {
        tag
    } else {
        tx.execute(
            "INSERT INTO tags (id, name, color_hex) VALUES (?1, ?2, ?3)",
            params![tag_id, trimmed_name, color_hex],
        )?;
        TagRow {
            id: tag_id.to_owned(),
            name: trimmed_name.to_owned(),
            color_hex: color_hex.to_owned(),
        }
    };

    tx.execute(
        "INSERT OR IGNORE INTO document_tags (document_id, tag_id) VALUES (?1, ?2)",
        params![doc_id, tag.id],
    )?;

    tx.commit()?;
    Ok(tag)
}

/// Detaches a tag from a document by case-insensitive tag name.
pub fn remove_tag_from_document(
    conn: &Connection,
    doc_id: &str,
    tag_name: &str,
) -> Result<bool, StorageError> {
    let removed = conn.execute(
        "DELETE FROM document_tags
         WHERE document_id = ?1
           AND tag_id IN (SELECT id FROM tags WHERE name = ?2 COLLATE NOCASE)",
        params![doc_id, tag_name.trim()],
    )?;
    Ok(removed > 0)
}
