//! Trash Bin repository: soft-delete, restore, locked-folder guard on soft-delete,
//! and 30-day automatic expiration purge (`TRASH_RETENTION_MS = 30 * 86_400_000`).

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::doc_repo::{map_document_row, DocumentRow};
use crate::error::StorageError;
use crate::folder_repo::count_locked_notes_in_folder_tree;

/// Trash retention window: 30 days in milliseconds (`2_592_000_000 ms`).
pub const TRASH_RETENTION_MS: i64 = 30 * 86_400_000;

/// Summary of permanently purged rows from [`purge_expired_trash`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TrashPurgeReport {
    pub purged_documents: usize,
    pub purged_folders: usize,
}

/// Moves a document to the Trash Bin by setting `trashed_at_ms = now_ms`.
pub fn soft_delete_document(
    conn: &Connection,
    doc_id: &str,
    now_ms: i64,
) -> Result<(), StorageError> {
    let affected = conn.execute(
        "UPDATE documents SET trashed_at_ms = ?1, updated_at_ms = ?1 WHERE id = ?2 AND is_locked = 0",
        params![now_ms, doc_id],
    )?;
    if affected == 0 {
        if conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM documents WHERE id = ?1 AND is_locked != 0)",
            [doc_id],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(StorageError::InvalidArgument("protected document".into()));
        }
        return Err(StorageError::NotFound {
            entity: "document",
            id: doc_id.to_owned(),
        });
    }
    Ok(())
}

/// Moves a folder and its descendant subtree (folders and documents) into the Trash Bin.
///
/// Enforces the same recursive locked-note guard as `delete_folder`: if any folder in the
/// subtree contains a document with `is_locked = 1`, fails with
/// [`StorageError::FolderContainsLockedNotes`] and leaves all rows untouched.
pub fn soft_delete_folder(
    conn: &mut Connection,
    folder_id: &str,
    now_ms: i64,
) -> Result<(), StorageError> {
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

    tx.execute(
        "WITH RECURSIVE folder_tree(id) AS (
             SELECT id FROM folders WHERE id = ?1
             UNION ALL
             SELECT f.id FROM folders f
             INNER JOIN folder_tree ft ON f.parent_id = ft.id
         )
         UPDATE folders
         SET trashed_at_ms = COALESCE(trashed_at_ms, ?2), updated_at_ms = ?2
         WHERE id IN (SELECT id FROM folder_tree)",
        params![folder_id, now_ms],
    )?;

    tx.execute(
        "WITH RECURSIVE folder_tree(id) AS (
             SELECT id FROM folders WHERE id = ?1
             UNION ALL
             SELECT f.id FROM folders f
             INNER JOIN folder_tree ft ON f.parent_id = ft.id
         )
         UPDATE documents
         SET trashed_at_ms = COALESCE(trashed_at_ms, ?2), updated_at_ms = ?2
         WHERE folder_id IN (SELECT id FROM folder_tree)",
        params![folder_id, now_ms],
    )?;

    tx.commit()?;
    Ok(())
}

/// Restores a soft-deleted document from the Trash Bin.
///
/// Clears `trashed_at_ms` and sets `updated_at_ms` in a single atomic `UPDATE`. If the
/// document's `folder_id` points to a folder that is still trashed, moves the document to
/// root (`folder_id = NULL`); otherwise preserves `folder_id`.
pub fn restore_document(conn: &Connection, doc_id: &str, now_ms: i64) -> Result<(), StorageError> {
    let affected = conn.execute(
        "UPDATE documents
         SET trashed_at_ms = NULL,
             updated_at_ms = ?1,
             folder_id = CASE
                 WHEN folder_id IS NOT NULL AND EXISTS (
                     SELECT 1 FROM folders f
                     WHERE f.id = documents.folder_id AND f.trashed_at_ms IS NOT NULL
                 ) THEN NULL
                 ELSE folder_id
             END
         WHERE id = ?2",
        params![now_ms, doc_id],
    )?;
    if affected == 0 {
        return Err(StorageError::NotFound {
            entity: "document",
            id: doc_id.to_owned(),
        });
    }
    Ok(())
}

/// Restores a soft-deleted folder and its trashed descendants (folders and documents).
pub fn restore_folder(
    conn: &mut Connection,
    folder_id: &str,
    now_ms: i64,
) -> Result<(), StorageError> {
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

    tx.execute(
        "WITH RECURSIVE folder_tree(id) AS (
             SELECT id FROM folders WHERE id = ?1
             UNION ALL
             SELECT f.id FROM folders f
             INNER JOIN folder_tree ft ON f.parent_id = ft.id
         )
         UPDATE folders
         SET trashed_at_ms = NULL, updated_at_ms = ?2
         WHERE id IN (SELECT id FROM folder_tree)",
        params![folder_id, now_ms],
    )?;

    tx.execute(
        "WITH RECURSIVE folder_tree(id) AS (
             SELECT id FROM folders WHERE id = ?1
             UNION ALL
             SELECT f.id FROM folders f
             INNER JOIN folder_tree ft ON f.parent_id = ft.id
         )
         UPDATE documents
         SET trashed_at_ms = NULL, updated_at_ms = ?2
         WHERE folder_id IN (SELECT id FROM folder_tree)",
        params![folder_id, now_ms],
    )?;

    tx.commit()?;
    Ok(())
}

/// Lists all documents currently in the Trash Bin, most recently trashed first.
pub fn list_trashed_documents(conn: &Connection) -> Result<Vec<DocumentRow>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT id, folder_id, title, doc_kind, package_rel_path, order_key,
                page_count, cover_ref, thumb_rel_path, is_favorite, is_locked,
                vault_key_id, stamp_mtime_ms, stamp_size, stamp_file_id,
                trashed_at_ms, created_at_ms, updated_at_ms
         FROM documents
         WHERE trashed_at_ms IS NOT NULL
         ORDER BY trashed_at_ms DESC, id ASC",
    )?;
    let rows = stmt.query_map([], map_document_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Permanently deletes all trashed documents and folders older than `now_ms - TRASH_RETENTION_MS`.
pub fn purge_expired_trash(
    conn: &mut Connection,
    now_ms: i64,
) -> Result<TrashPurgeReport, StorageError> {
    let cutoff_ms = now_ms.saturating_sub(TRASH_RETENTION_MS);
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    let expired_doc_ids: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT id FROM documents
             WHERE trashed_at_ms IS NOT NULL AND trashed_at_ms < ?1",
        )?;
        let rows = stmt.query_map(params![cutoff_ms], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<Vec<String>>>()?
    };

    for doc_id in &expired_doc_ids {
        tx.execute(
            "DELETE FROM ocr_fts5 WHERE document_id = ?1",
            params![doc_id],
        )?;
        tx.execute(
            "DELETE FROM spatial_regions
             WHERE region_id IN (
                 SELECT m.region_id
                 FROM spatial_region_meta m
                 INNER JOIN pages p ON p.id = m.page_id
                 WHERE p.document_id = ?1
             )",
            params![doc_id],
        )?;
    }

    let purged_documents = tx.execute(
        "DELETE FROM documents WHERE trashed_at_ms IS NOT NULL AND trashed_at_ms < ?1",
        params![cutoff_ms],
    )?;

    // Delete expired folders deepest-first to satisfy `parent_id ON DELETE RESTRICT`.
    let expired_folder_ids: Vec<String> = {
        let mut stmt = tx.prepare(
            "WITH RECURSIVE folder_depth(id, depth) AS (
                 SELECT id, 0 FROM folders WHERE parent_id IS NULL
                 UNION ALL
                 SELECT f.id, fd.depth + 1 FROM folders f
                 INNER JOIN folder_depth fd ON f.parent_id = fd.id
             )
             SELECT f.id
             FROM folders f
             INNER JOIN folder_depth fd ON fd.id = f.id
             WHERE f.trashed_at_ms IS NOT NULL AND f.trashed_at_ms < ?1
             ORDER BY fd.depth DESC",
        )?;
        let rows = stmt.query_map(params![cutoff_ms], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<Vec<String>>>()?
    };

    let mut purged_folders = 0_usize;
    for folder_id in &expired_folder_ids {
        let has_children: i64 = tx.query_row(
            "SELECT COUNT(*) FROM folders WHERE parent_id = ?1",
            params![folder_id],
            |row| row.get(0),
        )?;
        if has_children > 0 {
            continue;
        }
        let locked_count = count_locked_notes_in_folder_tree(&tx, folder_id)?;
        if locked_count > 0 {
            continue;
        }
        purged_folders += tx.execute("DELETE FROM folders WHERE id = ?1", params![folder_id])?;
    }

    tx.commit()?;
    Ok(TrashPurgeReport {
        purged_documents,
        purged_folders,
    })
}
