//! Cloud synchronization metadata repository (`meta.sqlite::sync_state`) for `T-034`/`T-035`.

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use crate::db::MetaDatabase;
use crate::error::StorageError;

/// Valid cloud sync provider identifiers.
const VALID_PROVIDERS: &[&str] = &["cloudkit", "webdav", "gdrive", "onedrive", "s3"];

/// `conflict_status` constant: synchronized cleanly.
pub const SYNC_STATUS_CLEAN: i32 = 0;

/// `conflict_status` constant: irreducible cloud conflict requiring user resolution.
pub const SYNC_STATUS_CONFLICT: i32 = 1;

/// `conflict_status` constant: transient or persistent sync error.
pub const SYNC_STATUS_ERROR: i32 = 2;

/// Persisted per-document synchronization state row in `meta.sqlite::sync_state`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncStateRow {
    pub document_id: String,
    pub provider: String,
    pub remote_id: Option<String>,
    pub remote_etag: Option<String>,
    pub last_synced_hlc: Option<String>,
    pub pending_chunks: Vec<String>,
    pub conflict_status: i32,
    pub last_error: Option<String>,
    pub updated_at_ms: i64,
}

fn map_sync_state_row(row: &Row<'_>) -> Result<SyncStateRow, StorageError> {
    let pending_json: String = row.get(5)?;
    let pending_chunks: Vec<String> = serde_json::from_str(&pending_json)?;
    Ok(SyncStateRow {
        document_id: row.get(0)?,
        provider: row.get(1)?,
        remote_id: row.get(2)?,
        remote_etag: row.get(3)?,
        last_synced_hlc: row.get(4)?,
        pending_chunks,
        conflict_status: row.get(6)?,
        last_error: row.get(7)?,
        updated_at_ms: row.get(8)?,
    })
}

/// Inserts or updates the synchronization state for a document.
pub fn upsert_sync_state(conn: &Connection, state: &SyncStateRow) -> Result<(), StorageError> {
    if state.document_id.trim().is_empty() {
        return Err(StorageError::InvalidArgument(
            "sync_state document_id must not be empty".to_owned(),
        ));
    }
    if !VALID_PROVIDERS.contains(&state.provider.as_str()) {
        return Err(StorageError::InvalidArgument(format!(
            "unsupported sync provider '{}'",
            state.provider
        )));
    }
    if !(SYNC_STATUS_CLEAN..=SYNC_STATUS_ERROR).contains(&state.conflict_status) {
        return Err(StorageError::InvalidArgument(format!(
            "invalid conflict_status {}; expected 0..=2",
            state.conflict_status
        )));
    }

    let pending_json = serde_json::to_string(&state.pending_chunks)?;
    let updated_at = if state.updated_at_ms > 0 {
        state.updated_at_ms
    } else {
        MetaDatabase::now_unix_ms()
    };

    conn.execute(
        "INSERT INTO sync_state (
             document_id, provider, remote_id, remote_etag, last_synced_hlc,
             pending_chunks, conflict_status, last_error, updated_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(document_id) DO UPDATE SET
             provider = excluded.provider,
             remote_id = excluded.remote_id,
             remote_etag = excluded.remote_etag,
             last_synced_hlc = excluded.last_synced_hlc,
             pending_chunks = excluded.pending_chunks,
             conflict_status = excluded.conflict_status,
             last_error = excluded.last_error,
             updated_at_ms = excluded.updated_at_ms",
        params![
            state.document_id,
            state.provider,
            state.remote_id,
            state.remote_etag,
            state.last_synced_hlc,
            pending_json,
            state.conflict_status,
            state.last_error,
            updated_at,
        ],
    )?;
    Ok(())
}

/// Fetches the synchronization state for a single document.
pub fn get_sync_state(
    conn: &Connection,
    document_id: &str,
) -> Result<Option<SyncStateRow>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT document_id, provider, remote_id, remote_etag, last_synced_hlc,
                pending_chunks, conflict_status, last_error, updated_at_ms
         FROM sync_state
         WHERE document_id = ?1",
    )?;
    let mut rows = stmt.query(params![document_id])?;
    if let Some(row) = rows.next()? {
        Ok(Some(map_sync_state_row(row)?))
    } else {
        Ok(None)
    }
}

/// Lists all sync records that either have pending chunks to upload or a non-zero conflict/error status.
pub fn list_pending_sync_states(conn: &Connection) -> Result<Vec<SyncStateRow>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT document_id, provider, remote_id, remote_etag, last_synced_hlc,
                pending_chunks, conflict_status, last_error, updated_at_ms
         FROM sync_state
         WHERE pending_chunks != '[]' OR conflict_status != 0
         ORDER BY updated_at_ms ASC, document_id ASC",
    )?;
    let mut rows = stmt.query([])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        result.push(map_sync_state_row(row)?);
    }
    Ok(result)
}

/// Marks an existing sync record as conflicted (`conflict_status = 1`), recording the remote etag and error.
pub fn mark_sync_conflict(
    conn: &Connection,
    document_id: &str,
    remote_etag: Option<&str>,
    error_message: &str,
) -> Result<(), StorageError> {
    let now_ms = MetaDatabase::now_unix_ms();
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sync_state WHERE document_id = ?1",
            params![document_id],
            |row| row.get(0),
        )
        .optional()?;
    if exists.is_none() {
        return Err(StorageError::NotFound {
            entity: "sync_state",
            id: document_id.to_owned(),
        });
    }

    conn.execute(
        "UPDATE sync_state
         SET conflict_status = ?1,
             remote_etag = COALESCE(?2, remote_etag),
             last_error = ?3,
             updated_at_ms = ?4
         WHERE document_id = ?5",
        params![
            SYNC_STATUS_CONFLICT,
            remote_etag,
            error_message,
            now_ms,
            document_id
        ],
    )?;
    Ok(())
}
