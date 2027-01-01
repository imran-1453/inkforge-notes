//! Trash Bin repository: soft-delete, restore, locked-folder guard on soft-delete,
//! and 30-day automatic expiration purge (`TRASH_RETENTION_MS = 30 * 86_400_000`).

use std::fs;
use std::path::{Path, PathBuf};

use ink_doc::{path_guard::metadata_without_links, DocError, LnotePackager};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::doc_repo::{map_document_row, DocumentRow};
use crate::error::StorageError;
use crate::folder_repo::count_locked_notes_in_folder_tree;

/// Trash retention window: 30 days in milliseconds (`2_592_000_000 ms`).
pub const TRASH_RETENTION_MS: i64 = 30 * 86_400_000;

/// Summary of permanently purged rows from [`purge_expired_trash`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TrashPurgeReport {
    pub deleted_ids: Vec<String>,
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
    // Below a parent that is still in the Trash, no list would reach the folder.
    tx.execute(
        "UPDATE folders SET parent_id = NULL
         WHERE id = ?1 AND parent_id IN (SELECT id FROM folders WHERE trashed_at_ms IS NOT NULL)",
        params![folder_id],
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
    remove(
        conn,
        &[],
        &[],
        Some(now_ms.saturating_sub(TRASH_RETENTION_MS)),
    )
}

/// Only explicitly selected folders are eligible. Parents must be empty after removing children.
pub fn delete_trashed_items(
    conn: &mut Connection,
    documents: &[String],
    folders: &[String],
) -> Result<TrashPurgeReport, StorageError> {
    remove(conn, documents, folders, None)
}

fn remove(
    conn: &mut Connection,
    documents: &[String],
    folders: &[String],
    cutoff: Option<i64>,
) -> Result<TrashPurgeReport, StorageError> {
    // A WAL commit must reach disk before a package can disappear, even on power loss.
    let previous: i64 = conn.query_row("PRAGMA synchronous", [], |r| r.get(0))?;
    conn.pragma_update(None, "synchronous", "FULL")?;
    let result =
        finish_cleanup(conn).and_then(|()| commit_removals(conn, documents, folders, cutoff));
    if conn.pragma_update(None, "synchronous", previous).is_err() {
        eprintln!("Could not restore the database sync setting.");
    }
    let report = result?;
    // After commit we cannot report a rollback to the UI. Keep failed jobs for the next run.
    if let Err(error) = finish_cleanup(conn) {
        eprintln!("Trash cleanup deferred: {error}");
    }
    Ok(report)
}

fn commit_removals(
    conn: &mut Connection,
    documents: &[String],
    folders: &[String],
    cutoff: Option<i64>,
) -> Result<TrashPurgeReport, StorageError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let candidates = if let Some(ms) = cutoff {
        let mut stmt = tx.prepare(
            "SELECT id FROM documents WHERE trashed_at_ms < ?1
            AND is_locked = 0 AND vault_key_id IS NULL",
        )?;
        let rows = stmt.query_map([ms], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<Vec<String>>>()?
    } else {
        documents.to_vec()
    };
    let mut deleted_ids = Vec::with_capacity(candidates.len());
    for doc_id in &candidates {
        let exists = match eligible_package(&tx, doc_id, cutoff.is_none()) {
            Ok(exists) => exists,
            Err(StorageError::InvalidArgument(_)) if cutoff.is_some() => {
                eprintln!("Skipped an expired note with an unsafe or mismatched package.");
                continue;
            }
            Err(error) => return Err(error),
        };
        deleted_ids.push(doc_id.clone());
        if exists {
            tx.execute(
                "INSERT INTO pending_package_deletes(id) VALUES (?1)",
                [doc_id],
            )?;
        }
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
        tx.execute("DELETE FROM documents WHERE id = ?1", [doc_id])?;
    }

    let mut purged_folders = 0;
    if cutoff.is_some() || !folders.is_empty() {
        let mut stmt = tx.prepare(
            "WITH RECURSIVE tree(id, depth) AS (
                 SELECT id, 0 FROM folders WHERE parent_id IS NULL
                 UNION ALL
                 SELECT f.id, t.depth + 1 FROM folders f JOIN tree t ON f.parent_id = t.id
             )
             SELECT f.id FROM folders f JOIN tree t ON t.id = f.id
             WHERE f.trashed_at_ms IS NOT NULL AND (?1 IS NULL OR f.trashed_at_ms < ?1)
             ORDER BY t.depth DESC",
        )?;
        let rows = stmt.query_map([cutoff], |r| r.get(0))?;
        for id in rows.collect::<rusqlite::Result<Vec<String>>>()? {
            if cutoff.is_some() || folders.contains(&id) {
                purged_folders += tx.execute(
                    "DELETE FROM folders WHERE id = ?1
                     AND NOT EXISTS (SELECT 1 FROM folders WHERE parent_id = ?1)
                     AND NOT EXISTS (SELECT 1 FROM documents WHERE folder_id = ?1)",
                    [&id],
                )?;
            }
        }
        if cutoff.is_none() && purged_folders != folders.len() {
            return Err(StorageError::InvalidArgument(
                "Not an empty trashed folder".into(),
            ));
        }
    }
    tx.commit()?;
    Ok(TrashPurgeReport {
        purged_documents: deleted_ids.len(),
        deleted_ids,
        purged_folders,
    })
}

fn eligible_package(conn: &Connection, id: &str, explicit: bool) -> Result<bool, StorageError> {
    let eligible: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM documents WHERE id = ?1 AND trashed_at_ms IS NOT NULL
         AND is_locked = 0 AND vault_key_id IS NULL AND package_rel_path = ?2)",
        params![id, format!("{id}.lnote")],
        |r| r.get(0),
    )?;
    if !eligible {
        return Err(StorageError::InvalidArgument(
            "Not a deletable trashed note".into(),
        ));
    }
    let shared: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM documents WHERE id != ?1 AND package_rel_path = ?2 COLLATE NOCASE)",
        params![id, format!("{id}.lnote")], |row| row.get(0))?;
    if shared {
        return Err(unsafe_package());
    }
    Ok(package(conn, id, explicit)?.is_some())
}

fn unsafe_package() -> StorageError {
    StorageError::InvalidArgument("Unsafe or mismatched note package".into())
}

// Neither a caller nor a stored relative path gets to choose a filesystem location.
fn package(
    conn: &Connection,
    id: &str,
    allow_damaged: bool,
) -> Result<Option<PathBuf>, StorageError> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(unsafe_package());
    }
    let Some(root) = conn.path().and_then(|db| Path::new(db).parent()) else {
        return Ok(None); // In-memory database.
    };
    metadata_without_links(root).map_err(|_| unsafe_package())?;
    let path = root.join(format!("{id}.lnote"));
    let Some(meta) = metadata_without_links(&path).map_err(|_| unsafe_package())? else {
        return Ok(None);
    };
    if !meta.is_dir()
        || metadata_without_links(&path.join("note.inkd"))
            .map_err(|_| unsafe_package())?
            .is_some()
    {
        return Err(unsafe_package());
    }
    match LnotePackager::open_manifest(&path) {
        Ok(manifest) if manifest.document_id == id && !manifest.encrypted_vault => {}
        // Only explicit deletion or its journaled retry may rely on the unique database path.
        Err(DocError::MissingManifest | DocError::MalformedManifest(_)) if allow_damaged => {}
        _ => return Err(unsafe_package()),
    }
    Ok(Some(path))
}

fn finish_cleanup(conn: &mut Connection) -> Result<(), StorageError> {
    // Keep other writers out between the ownership check and the rename.
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Private cleanup journal, also created for existing workspaces on the first purge.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS pending_package_deletes (
        id TEXT PRIMARY KEY, token TEXT NOT NULL DEFAULT (hex(randomblob(16))))",
    )?;
    let jobs = {
        let mut stmt = tx.prepare("SELECT id, token FROM pending_package_deletes")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (id, token) in jobs {
        match remove_package(&tx, &id, &token) {
            Ok(()) => {
                tx.execute("DELETE FROM pending_package_deletes WHERE id = ?1", [&id])?;
            }
            Err(error) => eprintln!("Trash package cleanup deferred: {error}"),
        }
    }
    tx.commit()?;
    Ok(())
}

fn remove_package(conn: &Connection, id: &str, token: &str) -> Result<(), StorageError> {
    let root = conn
        .path()
        .and_then(|db| Path::new(db).parent())
        .ok_or_else(unsafe_package)?;
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(unsafe_package());
    }
    metadata_without_links(root).map_err(|_| unsafe_package())?;
    // A crash halfway through recursive removal can leave a package without its manifest.
    // Only the private name from the committed job may be retried without that proof.
    let staged = root.join(format!(".trash-{token}"));
    if metadata_without_links(&staged)
        .map_err(|_| unsafe_package())?
        .is_none()
    {
        let claimed: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM documents WHERE id = ?1
             OR package_rel_path = ?2 COLLATE NOCASE)",
            params![id, format!("{id}.lnote")],
            |r| r.get(0),
        )?;
        if claimed {
            return Ok(());
        }
        let Some(path) = package(conn, id, true)? else {
            return Ok(());
        };
        fs::rename(path, &staged)?;
    }
    // remove_dir_all does not follow symlinks inside the directory.
    fs::remove_dir_all(staged)?;
    Ok(())
}
