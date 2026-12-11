//! Folder repository: hierarchical CRUD, `LexoRank` O(1) ordering with transactional rebalance,
//! and recursive locked-note deletion protection (`WITH RECURSIVE folder_tree`).

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::db::MetaDatabase;
use crate::error::StorageError;
use crate::lexorank::LexoRank;

/// Persisted folder metadata row in `meta.sqlite::folders`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderRow {
    pub id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub order_key: String,
    pub color_hex: String,
    pub icon_name: String,
    pub cover_path: Option<String>,
    pub is_pinned: bool,
    pub trashed_at_ms: Option<i64>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

/// Input payload for creating a new folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewFolder {
    pub id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub order_key: Option<String>,
    pub color_hex: String,
    pub icon_name: String,
    pub cover_path: Option<String>,
    pub is_pinned: bool,
}

impl NewFolder {
    /// Creates a new folder input with default blue folder styling and auto-computed `LexoRank`.
    #[must_use]
    pub fn new(id: impl Into<String>, parent_id: Option<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            parent_id,
            name: name.into(),
            order_key: None,
            color_hex: "#3B82F6".to_owned(),
            icon_name: "folder.fill".to_owned(),
            cover_path: None,
            is_pinned: false,
        }
    }
}

fn map_folder_row(row: &Row<'_>) -> rusqlite::Result<FolderRow> {
    let is_pinned_raw: i64 = row.get(7)?;
    Ok(FolderRow {
        id: row.get(0)?,
        parent_id: row.get(1)?,
        name: row.get(2)?,
        order_key: row.get(3)?,
        color_hex: row.get(4)?,
        icon_name: row.get(5)?,
        cover_path: row.get(6)?,
        is_pinned: is_pinned_raw != 0,
        trashed_at_ms: row.get(8)?,
        created_at_ms: row.get(9)?,
        updated_at_ms: row.get(10)?,
    })
}

/// Counts locked (`is_locked = 1`) documents anywhere in `folder_id` or its descendant subtree.
pub(crate) fn count_locked_notes_in_folder_tree(
    conn: &Connection,
    folder_id: &str,
) -> Result<usize, StorageError> {
    let count: i64 = conn.query_row(
        "WITH RECURSIVE folder_tree(id) AS (
             SELECT id FROM folders WHERE id = ?1
             UNION ALL
             SELECT f.id FROM folders f
             INNER JOIN folder_tree ft ON f.parent_id = ft.id
         )
         SELECT COUNT(*)
         FROM documents d
         WHERE d.folder_id IN (SELECT id FROM folder_tree)
           AND d.is_locked = 1",
        params![folder_id],
        |row| row.get(0),
    )?;
    Ok(usize::try_from(count).unwrap_or(0))
}

fn rebalance_sibling_folders(
    tx: &Transaction<'_>,
    parent_id: Option<&str>,
    now_ms: i64,
) -> Result<(), StorageError> {
    let sibling_ids: Vec<String> = if let Some(pid) = parent_id {
        let mut stmt = tx.prepare(
            "SELECT id FROM folders
             WHERE parent_id = ?1 AND trashed_at_ms IS NULL
             ORDER BY order_key ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![pid], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<Vec<String>>>()?
    } else {
        let mut stmt = tx.prepare(
            "SELECT id FROM folders
             WHERE parent_id IS NULL AND trashed_at_ms IS NULL
             ORDER BY order_key ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<Vec<String>>>()?
    };

    let balanced = LexoRank::generate_balanced(sibling_ids.len());
    let mut update_stmt =
        tx.prepare("UPDATE folders SET order_key = ?1, updated_at_ms = ?2 WHERE id = ?3")?;
    for (id, rank) in sibling_ids.iter().zip(balanced.iter()) {
        update_stmt.execute(params![rank.as_str(), now_ms, id])?;
    }
    Ok(())
}

/// Inserts a new folder, automatically generating a tail `LexoRank` if `order_key` is omitted.
pub fn create_folder(
    conn: &mut Connection,
    new_folder: &NewFolder,
) -> Result<FolderRow, StorageError> {
    if new_folder.id.trim().is_empty() {
        return Err(StorageError::InvalidArgument(
            "folder id must not be empty".to_owned(),
        ));
    }
    if new_folder.name.trim().is_empty() {
        return Err(StorageError::InvalidArgument(
            "folder name must not be empty".to_owned(),
        ));
    }

    let now_ms = MetaDatabase::now_unix_ms();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    let rank = if let Some(ref raw_key) = new_folder.order_key {
        LexoRank::parse(raw_key)?
    } else {
        let last_key: Option<String> = if let Some(ref pid) = new_folder.parent_id {
            tx.query_row(
                "SELECT MAX(order_key) FROM folders WHERE parent_id = ?1 AND trashed_at_ms IS NULL",
                params![pid],
                |row| row.get(0),
            )?
        } else {
            tx.query_row(
                "SELECT MAX(order_key) FROM folders WHERE parent_id IS NULL AND trashed_at_ms IS NULL",
                [],
                |row| row.get(0),
            )?
        };
        LexoRank::between(last_key.as_deref(), None)?
    };

    tx.execute(
        "INSERT INTO folders (
             id, parent_id, name, order_key, color_hex, icon_name,
             cover_path, is_pinned, trashed_at_ms, created_at_ms, updated_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?9, ?9)",
        params![
            new_folder.id,
            new_folder.parent_id,
            new_folder.name,
            rank.as_str(),
            new_folder.color_hex,
            new_folder.icon_name,
            new_folder.cover_path,
            i64::from(new_folder.is_pinned),
            now_ms,
        ],
    )?;

    if rank.needs_rebalance() {
        rebalance_sibling_folders(&tx, new_folder.parent_id.as_deref(), now_ms)?;
    }

    let created = get_folder(&tx, &new_folder.id)?.ok_or_else(|| StorageError::NotFound {
        entity: "folder",
        id: new_folder.id.clone(),
    })?;
    tx.commit()?;
    Ok(created)
}

/// Fetches a single folder by its ULID.
pub fn get_folder(conn: &Connection, folder_id: &str) -> Result<Option<FolderRow>, StorageError> {
    let row = conn
        .query_row(
            "SELECT id, parent_id, name, order_key, color_hex, icon_name,
                    cover_path, is_pinned, trashed_at_ms, created_at_ms, updated_at_ms
             FROM folders
             WHERE id = ?1",
            params![folder_id],
            map_folder_row,
        )
        .optional()?;
    Ok(row)
}

/// Lists child folders of `parent_id` (`None` for root folders), ordered by pinned status then `LexoRank`.
pub fn list_folders(
    conn: &Connection,
    parent_id: Option<&str>,
    include_trashed: bool,
) -> Result<Vec<FolderRow>, StorageError> {
    let trash_clause = if include_trashed {
        ""
    } else {
        " AND trashed_at_ms IS NULL"
    };

    if let Some(pid) = parent_id {
        let sql = format!(
            "SELECT id, parent_id, name, order_key, color_hex, icon_name,
                    cover_path, is_pinned, trashed_at_ms, created_at_ms, updated_at_ms
             FROM folders
             WHERE parent_id = ?1{trash_clause}
             ORDER BY is_pinned DESC, order_key ASC, id ASC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![pid], map_folder_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    } else {
        let sql = format!(
            "SELECT id, parent_id, name, order_key, color_hex, icon_name,
                    cover_path, is_pinned, trashed_at_ms, created_at_ms, updated_at_ms
             FROM folders
             WHERE parent_id IS NULL{trash_clause}
             ORDER BY is_pinned DESC, order_key ASC, id ASC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], map_folder_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

/// Updates mutable folder display properties.
pub fn update_folder(
    conn: &Connection,
    folder_id: &str,
    name: &str,
    color_hex: &str,
    icon_name: &str,
    cover_path: Option<&str>,
    is_pinned: bool,
) -> Result<FolderRow, StorageError> {
    if name.trim().is_empty() {
        return Err(StorageError::InvalidArgument(
            "folder name must not be empty".to_owned(),
        ));
    }
    let now_ms = MetaDatabase::now_unix_ms();
    let updated = conn.execute(
        "UPDATE folders
         SET name = ?1, color_hex = ?2, icon_name = ?3, cover_path = ?4,
             is_pinned = ?5, updated_at_ms = ?6
         WHERE id = ?7",
        params![
            name,
            color_hex,
            icon_name,
            cover_path,
            i64::from(is_pinned),
            now_ms,
            folder_id,
        ],
    )?;
    if updated == 0 {
        return Err(StorageError::NotFound {
            entity: "folder",
            id: folder_id.to_owned(),
        });
    }
    get_folder(conn, folder_id)?.ok_or_else(|| StorageError::NotFound {
        entity: "folder",
        id: folder_id.to_owned(),
    })
}

/// Reorders a folder in O(1) using `LexoRank::between`, automatically rebalancing siblings
/// inside `BEGIN IMMEDIATE` when `needs_rebalance()` is triggered.
pub fn reorder_folder(
    conn: &mut Connection,
    folder_id: &str,
    prev_order_key: Option<&str>,
    next_order_key: Option<&str>,
) -> Result<String, StorageError> {
    let now_ms = MetaDatabase::now_unix_ms();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    let parent_id: Option<String> = tx
        .query_row(
            "SELECT parent_id FROM folders WHERE id = ?1",
            params![folder_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| StorageError::NotFound {
            entity: "folder",
            id: folder_id.to_owned(),
        })?;

    let rank = LexoRank::between(prev_order_key, next_order_key)?;
    tx.execute(
        "UPDATE folders SET order_key = ?1, updated_at_ms = ?2 WHERE id = ?3",
        params![rank.as_str(), now_ms, folder_id],
    )?;

    let final_key = if rank.needs_rebalance() {
        rebalance_sibling_folders(&tx, parent_id.as_deref(), now_ms)?;
        tx.query_row(
            "SELECT order_key FROM folders WHERE id = ?1",
            params![folder_id],
            |row| row.get(0),
        )?
    } else {
        rank.into_string()
    };

    tx.commit()?;
    Ok(final_key)
}

/// Permanently deletes `folder_id` and its subfolder subtree, refusing with
/// [`StorageError::FolderContainsLockedNotes`] if any descendant folder contains a locked document.
pub fn delete_folder(conn: &mut Connection, folder_id: &str) -> Result<(), StorageError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    let exists: Option<i64> = tx
        .query_row(
            "SELECT 1 FROM folders WHERE id = ?1",
            params![folder_id],
            |row| row.get(0),
        )
        .optional()?;
    if exists.is_none() {
        return Err(StorageError::NotFound {
            entity: "folder",
            id: folder_id.to_owned(),
        });
    }

    let locked_count = count_locked_notes_in_folder_tree(&tx, folder_id)?;
    if locked_count > 0 {
        return Err(StorageError::FolderContainsLockedNotes {
            folder_id: folder_id.to_owned(),
            locked_count,
        });
    }

    let subtree_bottom_up: Vec<String> = {
        let mut stmt = tx.prepare(
            "WITH RECURSIVE folder_tree(id, depth) AS (
                 SELECT id, 0 FROM folders WHERE id = ?1
                 UNION ALL
                 SELECT f.id, ft.depth + 1 FROM folders f
                 INNER JOIN folder_tree ft ON f.parent_id = ft.id
             )
             SELECT id FROM folder_tree ORDER BY depth DESC",
        )?;
        let rows = stmt.query_map(params![folder_id], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<Vec<String>>>()?
    };

    let mut del_stmt = tx.prepare("DELETE FROM folders WHERE id = ?1")?;
    for id in &subtree_bottom_up {
        del_stmt.execute(params![id])?;
    }
    drop(del_stmt);

    tx.commit()?;
    Ok(())
}
