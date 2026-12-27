//! Page and bookmark repository: page metadata CRUD, O(1) `LexoRank` reordering with rebalance,
//! OCR dirty queue management (`T-039`), and region-aware bookmarks.

use std::collections::HashSet;

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::db::MetaDatabase;
use crate::error::StorageError;
use crate::lexorank::LexoRank;

/// Persisted page metadata row in `meta.sqlite::pages`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageRow {
    pub id: String,
    pub document_id: String,
    pub order_key: String,
    pub width_pt: f64,
    pub height_pt: f64,
    pub rotation_deg: i32,
    pub template_json: Option<String>,
    pub pdf_hash: Option<String>,
    pub pdf_page_index: Option<i32>,
    pub stroke_count: i64,
    pub ocr_dirty: bool,
    pub updated_at_ms: i64,
}

/// Persisted region-aware bookmark row in `meta.sqlite::bookmarks`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BookmarkRow {
    pub id: String,
    pub document_id: String,
    pub page_id: String,
    pub title: String,
    pub color_hex: String,
    pub icon_name: String,
    pub rel_x: f64,
    pub rel_y: f64,
    pub rel_w: f64,
    pub rel_h: f64,
    pub created_at_ms: i64,
}

fn map_page_row(row: &Row<'_>) -> rusqlite::Result<PageRow> {
    let ocr_dirty_raw: i64 = row.get(10)?;
    Ok(PageRow {
        id: row.get(0)?,
        document_id: row.get(1)?,
        order_key: row.get(2)?,
        width_pt: row.get(3)?,
        height_pt: row.get(4)?,
        rotation_deg: row.get(5)?,
        template_json: row.get(6)?,
        pdf_hash: row.get(7)?,
        pdf_page_index: row.get(8)?,
        stroke_count: row.get(9)?,
        ocr_dirty: ocr_dirty_raw != 0,
        updated_at_ms: row.get(11)?,
    })
}

fn map_bookmark_row(row: &Row<'_>) -> rusqlite::Result<BookmarkRow> {
    Ok(BookmarkRow {
        id: row.get(0)?,
        document_id: row.get(1)?,
        page_id: row.get(2)?,
        title: row.get(3)?,
        color_hex: row.get(4)?,
        icon_name: row.get(5)?,
        rel_x: row.get(6)?,
        rel_y: row.get(7)?,
        rel_w: row.get(8)?,
        rel_h: row.get(9)?,
        created_at_ms: row.get(10)?,
    })
}

fn rebalance_document_pages(
    tx: &Transaction<'_>,
    document_id: &str,
    now_ms: i64,
) -> Result<(), StorageError> {
    let page_ids: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT id FROM pages
             WHERE document_id = ?1
             ORDER BY order_key ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![document_id], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<Vec<String>>>()?
    };

    let balanced = LexoRank::generate_balanced(page_ids.len());
    let mut update_stmt =
        tx.prepare("UPDATE pages SET order_key = ?1, updated_at_ms = ?2 WHERE id = ?3")?;
    for (id, rank) in page_ids.iter().zip(balanced.iter()) {
        update_stmt.execute(params![rank.as_str(), now_ms, id])?;
    }
    Ok(())
}

/// Inserts or updates a page metadata row and refreshes its parent document's `page_count`.
pub fn upsert_page(conn: &Connection, page: &PageRow) -> Result<(), StorageError> {
    let updated_at = write_page_row(conn, page)?;
    conn.execute(
        "UPDATE documents
         SET page_count = (SELECT COUNT(*) FROM pages WHERE document_id = ?1),
             updated_at_ms = ?2
         WHERE id = ?1",
        params![page.document_id, updated_at],
    )?;
    Ok(())
}

/// Brings the page rows of a document in line with its package in one transaction: writes
/// `changed`, removes every page that is not in `page_order` and refreshes `page_count`.
pub fn sync_document_pages(
    conn: &mut Connection,
    document_id: &str,
    page_order: &[String],
    changed: &[PageRow],
) -> Result<(), StorageError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut updated_at = 0;
    for page in changed {
        if page.document_id != document_id {
            return Err(StorageError::InvalidArgument(format!(
                "page '{}' does not belong to document '{document_id}'",
                page.id
            )));
        }
        updated_at = write_page_row(&tx, page)?.max(updated_at);
    }

    let keep: HashSet<&str> = page_order.iter().map(String::as_str).collect();
    for page in list_pages(&tx, document_id)? {
        if keep.contains(page.id.as_str()) {
            continue;
        }
        // The two virtual tables have no foreign keys; bookmarks and region rows cascade.
        tx.execute(
            "DELETE FROM ocr_fts5 WHERE document_id = ?1 AND page_id = ?2",
            params![document_id, page.id],
        )?;
        tx.execute(
            "DELETE FROM spatial_regions
             WHERE region_id IN (SELECT region_id FROM spatial_region_meta WHERE page_id = ?1)",
            params![page.id],
        )?;
        tx.execute("DELETE FROM pages WHERE id = ?1", params![page.id])?;
    }

    tx.execute(
        "UPDATE documents
         SET page_count = (SELECT COUNT(*) FROM pages WHERE document_id = ?1),
             updated_at_ms = MAX(updated_at_ms, ?2)
         WHERE id = ?1",
        params![document_id, updated_at],
    )?;
    tx.commit()?;
    Ok(())
}

/// Validates and writes one page row. Returns the `updated_at_ms` it was stored with.
pub(crate) fn write_page_row(conn: &Connection, page: &PageRow) -> Result<i64, StorageError> {
    if page.id.trim().is_empty() || page.document_id.trim().is_empty() {
        return Err(StorageError::InvalidArgument(
            "page id and document_id must not be empty".to_owned(),
        ));
    }
    let _ = LexoRank::parse(&page.order_key)?;
    if !page.width_pt.is_finite()
        || !page.height_pt.is_finite()
        || page.width_pt <= 0.0
        || page.height_pt <= 0.0
    {
        return Err(StorageError::InvalidArgument(
            "page width_pt and height_pt must be finite and positive".to_owned(),
        ));
    }
    if !matches!(page.rotation_deg, 0 | 90 | 180 | 270) {
        return Err(StorageError::InvalidArgument(format!(
            "invalid rotation_deg {}; expected 0, 90, 180, or 270",
            page.rotation_deg
        )));
    }
    if page.stroke_count < 0 {
        return Err(StorageError::InvalidArgument(
            "stroke_count must be non-negative".to_owned(),
        ));
    }

    let updated_at = if page.updated_at_ms > 0 {
        page.updated_at_ms
    } else {
        MetaDatabase::now_unix_ms()
    };

    conn.execute(
        "INSERT INTO pages (
             id, document_id, order_key, width_pt, height_pt, rotation_deg,
             template_json, pdf_hash, pdf_page_index, stroke_count, ocr_dirty, updated_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
         ON CONFLICT(id) DO UPDATE SET
             document_id = excluded.document_id,
             order_key = excluded.order_key,
             width_pt = excluded.width_pt,
             height_pt = excluded.height_pt,
             rotation_deg = excluded.rotation_deg,
             template_json = excluded.template_json,
             pdf_hash = excluded.pdf_hash,
             pdf_page_index = excluded.pdf_page_index,
             stroke_count = excluded.stroke_count,
             ocr_dirty = excluded.ocr_dirty,
             updated_at_ms = excluded.updated_at_ms",
        params![
            page.id,
            page.document_id,
            page.order_key,
            page.width_pt,
            page.height_pt,
            page.rotation_deg,
            page.template_json,
            page.pdf_hash,
            page.pdf_page_index,
            page.stroke_count,
            i64::from(page.ocr_dirty),
            updated_at,
        ],
    )?;
    Ok(updated_at)
}

/// Lists all pages belonging to a document ordered by `LexoRank`.
pub fn list_pages(conn: &Connection, document_id: &str) -> Result<Vec<PageRow>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT id, document_id, order_key, width_pt, height_pt, rotation_deg,
                template_json, pdf_hash, pdf_page_index, stroke_count, ocr_dirty, updated_at_ms
         FROM pages
         WHERE document_id = ?1
         ORDER BY order_key ASC, id ASC",
    )?;
    let rows = stmt.query_map(params![document_id], map_page_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Reorders a page in O(1) using `LexoRank::between`, automatically rebalancing all pages
/// of its parent document inside `BEGIN IMMEDIATE` when `needs_rebalance()` is triggered.
pub fn reorder_page(
    conn: &mut Connection,
    page_id: &str,
    prev_order_key: Option<&str>,
    next_order_key: Option<&str>,
) -> Result<String, StorageError> {
    let now_ms = MetaDatabase::now_unix_ms();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

    let document_id: String = tx
        .query_row(
            "SELECT document_id FROM pages WHERE id = ?1",
            params![page_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| StorageError::NotFound {
            entity: "page",
            id: page_id.to_owned(),
        })?;

    let rank = LexoRank::between(prev_order_key, next_order_key)?;
    tx.execute(
        "UPDATE pages SET order_key = ?1, updated_at_ms = ?2 WHERE id = ?3",
        params![rank.as_str(), now_ms, page_id],
    )?;

    let final_key = if rank.needs_rebalance() {
        rebalance_document_pages(&tx, &document_id, now_ms)?;
        tx.query_row(
            "SELECT order_key FROM pages WHERE id = ?1",
            params![page_id],
            |row| row.get(0),
        )?
    } else {
        rank.into_string()
    };

    tx.commit()?;
    Ok(final_key)
}

/// Lists pages waiting in the background OCR queue (`ocr_dirty = 1` on non-trashed documents).
pub fn list_ocr_dirty_pages(conn: &Connection, limit: u32) -> Result<Vec<PageRow>, StorageError> {
    let clamped_limit = i64::from(limit.clamp(1, 1000));
    let mut stmt = conn.prepare(
        "SELECT p.id, p.document_id, p.order_key, p.width_pt, p.height_pt, p.rotation_deg,
                p.template_json, p.pdf_hash, p.pdf_page_index, p.stroke_count, p.ocr_dirty,
                p.updated_at_ms
         FROM pages p
         INNER JOIN documents d ON d.id = p.document_id
         WHERE p.ocr_dirty = 1
           AND d.trashed_at_ms IS NULL
         ORDER BY p.updated_at_ms ASC, p.id ASC
         LIMIT ?1",
    )?;
    let rows = stmt.query_map(params![clamped_limit], map_page_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Marks a page as OCR-indexed (`ocr_dirty = 0`).
pub fn mark_ocr_clean(conn: &Connection, page_id: &str) -> Result<(), StorageError> {
    let now_ms = MetaDatabase::now_unix_ms();
    let affected = conn.execute(
        "UPDATE pages SET ocr_dirty = 0, updated_at_ms = ?1 WHERE id = ?2",
        params![now_ms, page_id],
    )?;
    if affected == 0 {
        return Err(StorageError::NotFound {
            entity: "page",
            id: page_id.to_owned(),
        });
    }
    Ok(())
}

/// Adds a region-aware bookmark (`rel_x/y/w/h` in `[0.0, 1.0]`).
pub fn add_bookmark(conn: &Connection, bookmark: &BookmarkRow) -> Result<(), StorageError> {
    if bookmark.id.trim().is_empty() || bookmark.title.trim().is_empty() {
        return Err(StorageError::InvalidArgument(
            "bookmark id and title must not be empty".to_owned(),
        ));
    }
    for (label, val) in [
        ("rel_x", bookmark.rel_x),
        ("rel_y", bookmark.rel_y),
        ("rel_w", bookmark.rel_w),
        ("rel_h", bookmark.rel_h),
    ] {
        if !val.is_finite() || !(0.0..=1.0).contains(&val) {
            return Err(StorageError::InvalidArgument(format!(
                "bookmark {label} must be finite within 0.0..=1.0"
            )));
        }
    }

    let created_at = if bookmark.created_at_ms > 0 {
        bookmark.created_at_ms
    } else {
        MetaDatabase::now_unix_ms()
    };

    conn.execute(
        "INSERT INTO bookmarks (
             id, document_id, page_id, title, color_hex, icon_name,
             rel_x, rel_y, rel_w, rel_h, created_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            bookmark.id,
            bookmark.document_id,
            bookmark.page_id,
            bookmark.title,
            bookmark.color_hex,
            bookmark.icon_name,
            bookmark.rel_x,
            bookmark.rel_y,
            bookmark.rel_w,
            bookmark.rel_h,
            created_at,
        ],
    )?;
    Ok(())
}

/// Lists all bookmarks for a document ordered by creation time.
pub fn list_bookmarks(
    conn: &Connection,
    document_id: &str,
) -> Result<Vec<BookmarkRow>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT id, document_id, page_id, title, color_hex, icon_name,
                rel_x, rel_y, rel_w, rel_h, created_at_ms
         FROM bookmarks
         WHERE document_id = ?1
         ORDER BY created_at_ms ASC, id ASC",
    )?;
    let rows = stmt.query_map(params![document_id], map_bookmark_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Deletes a bookmark by ID. Returns `true` if a row was removed.
pub fn delete_bookmark(conn: &Connection, bookmark_id: &str) -> Result<bool, StorageError> {
    let removed = conn.execute("DELETE FROM bookmarks WHERE id = ?1", params![bookmark_id])?;
    Ok(removed > 0)
}
