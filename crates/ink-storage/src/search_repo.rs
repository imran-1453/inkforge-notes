//! Full-text search (`FTS5` with Turkish diacritic folding) and 2D spatial indexing (`R-Tree`).
//!
//! Enforces strict vault privacy: locked documents (`is_locked = 1`) are neither written into
//! `ocr_fts5` (unless explicitly opted in) nor returned when `SearchQuery::include_locked == false`.

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::error::StorageError;

/// Valid `ocr_fts5.source_kind` values.
const VALID_SOURCE_KINDS: &[&str] = &["title", "handwriting", "pdf", "richtext", "transcript"];

/// Valid `spatial_region_meta.kind` values.
const VALID_SPATIAL_KINDS: &[&str] = &["ocr_word", "bookmark", "hyperlink", "attachment"];

/// Full-text search parameters (`docs/specs/05_document_format_storage_and_undo.md` §3.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchQuery {
    pub text: String,
    pub folder_id: Option<String>,
    /// Default: `false` (vault privacy guard).
    pub include_locked: bool,
    pub limit: u32,
}

impl Default for SearchQuery {
    fn default() -> Self {
        Self {
            text: String::new(),
            folder_id: None,
            include_locked: false,
            limit: 50,
        }
    }
}

impl SearchQuery {
    /// Constructs a search query with `include_locked: false` and `limit: 50`.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }
}

/// A single full-text search hit returned by [`search_fts5`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    pub document_id: String,
    pub page_id: String,
    pub source_kind: String,
    pub snippet: String,
    pub rank_score: f64,
}

/// Input bounding box for inserting a 2D spatial region into SQLite `R-Tree`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpatialRegionInput {
    pub page_id: String,
    pub kind: String,
    pub ref_id: String,
    pub min_x: f64,
    pub max_x: f64,
    pub min_y: f64,
    pub max_y: f64,
}

/// Matched 2D spatial region returned by [`query_spatial_regions`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpatialRegionHit {
    pub region_id: i64,
    pub page_id: String,
    pub kind: String,
    pub ref_id: String,
    pub min_x: f64,
    pub max_x: f64,
    pub min_y: f64,
    pub max_y: f64,
}

/// Normalizes Turkish dotless `ı` (`U+0131`) to ASCII `i` alongside standard FTS5
/// `unicode61 remove_diacritics 2` folding (`İ`/`Ö`/`Ü`/`Ç`/`Ğ`/`Ş`).
fn normalize_turkish_dotless_i(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\u{0131}' => out.push('i'),
            '\u{0130}' => out.push('I'),
            _ => out.push(ch),
        }
    }
    out
}

/// Safely tokenizes an untrusted user query string into a prefix-matched FTS5 `MATCH` expression.
///
/// All FTS5 syntax operators and punctuation are stripped into alphanumeric terms, each wrapped
/// in double quotes with a trailing prefix `*` (e.g., `"istanbul"* "cozum"*`).
fn build_safe_fts5_match_expr(raw: &str) -> Option<String> {
    let normalized = normalize_turkish_dotless_i(raw);
    let mut terms: Vec<String> = Vec::new();
    let mut current = String::new();

    for ch in normalized.chars() {
        if ch.is_alphanumeric() {
            current.push(ch);
        } else if !current.is_empty() {
            terms.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        terms.push(current);
    }

    if terms.is_empty() {
        return None;
    }

    let expr = terms
        .into_iter()
        .map(|term| format!("\"{term}\"*"))
        .collect::<Vec<_>>()
        .join(" ");
    Some(expr)
}

/// Indexes text into `ocr_fts5` with default vault privacy (`allow_locked_indexing = false`).
///
/// If the target document has `is_locked = 1`, no plaintext is written and any pre-existing rows
/// for `(doc_id, page_id, source_kind)` are removed. Returns `Ok(true)` if indexed, `Ok(false)` if
/// skipped due to lock privacy or blank text.
pub fn index_fts_text(
    conn: &mut Connection,
    doc_id: &str,
    page_id: &str,
    source_kind: &str,
    content: &str,
) -> Result<bool, StorageError> {
    index_fts_text_with_policy(conn, doc_id, page_id, source_kind, content, false)
}

/// Indexes text into `ocr_fts5` with an explicit `allow_locked_indexing` policy flag.
pub fn index_fts_text_with_policy(
    conn: &mut Connection,
    doc_id: &str,
    page_id: &str,
    source_kind: &str,
    content: &str,
    allow_locked_indexing: bool,
) -> Result<bool, StorageError> {
    if !VALID_SOURCE_KINDS.contains(&source_kind) {
        return Err(StorageError::InvalidArgument(format!(
            "invalid FTS5 source_kind '{source_kind}'"
        )));
    }

    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let is_locked: i64 = tx
        .query_row(
            "SELECT is_locked FROM documents WHERE id = ?1",
            params![doc_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| StorageError::NotFound {
            entity: "document",
            id: doc_id.to_owned(),
        })?;

    tx.execute(
        "DELETE FROM ocr_fts5
         WHERE document_id = ?1 AND page_id = ?2 AND source_kind = ?3",
        params![doc_id, page_id, source_kind],
    )?;

    if is_locked != 0 && !allow_locked_indexing {
        tx.commit()?;
        return Ok(false);
    }

    if content.trim().is_empty() {
        tx.commit()?;
        return Ok(false);
    }

    let normalized_content = normalize_turkish_dotless_i(content);
    tx.execute(
        "INSERT INTO ocr_fts5 (document_id, page_id, source_kind, content)
         VALUES (?1, ?2, ?3, ?4)",
        params![doc_id, page_id, source_kind, normalized_content],
    )?;
    tx.commit()?;
    Ok(true)
}

/// Removes all FTS5 rows belonging to `doc_id`.
pub fn remove_document_fts(conn: &Connection, doc_id: &str) -> Result<usize, StorageError> {
    let removed = conn.execute(
        "DELETE FROM ocr_fts5 WHERE document_id = ?1",
        params![doc_id],
    )?;
    Ok(removed)
}

/// Executes a Turkish diacritic-insensitive FTS5 full-text search with trash and vault guards.
pub fn search_fts5(conn: &Connection, query: &SearchQuery) -> Result<Vec<SearchHit>, StorageError> {
    let Some(match_expr) = build_safe_fts5_match_expr(&query.text) else {
        return Ok(Vec::new());
    };

    let limit = i64::from(query.limit.clamp(1, 500));
    let include_locked_flag = i64::from(query.include_locked);

    let mut stmt = conn.prepare(
        "SELECT ocr_fts5.document_id,
                ocr_fts5.page_id,
                ocr_fts5.source_kind,
                snippet(ocr_fts5, 3, '[', ']', '...', 16) AS snippet,
                bm25(ocr_fts5) AS rank_score
         FROM ocr_fts5
         INNER JOIN documents d ON d.id = ocr_fts5.document_id
         WHERE ocr_fts5 MATCH ?1
           AND d.trashed_at_ms IS NULL
           AND (?2 = 1 OR d.is_locked = 0)
           AND (?3 IS NULL OR d.folder_id = ?3)
         ORDER BY rank_score ASC, ocr_fts5.document_id ASC, ocr_fts5.page_id ASC
         LIMIT ?4",
    )?;

    let rows = stmt.query_map(
        params![match_expr, include_locked_flag, query.folder_id, limit],
        |row| {
            Ok(SearchHit {
                document_id: row.get(0)?,
                page_id: row.get(1)?,
                source_kind: row.get(2)?,
                snippet: row.get(3)?,
                rank_score: row.get(4)?,
            })
        },
    )?;

    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn validate_bbox(min_x: f64, max_x: f64, min_y: f64, max_y: f64) -> Result<(), StorageError> {
    if !min_x.is_finite() || !max_x.is_finite() || !min_y.is_finite() || !max_y.is_finite() {
        return Err(StorageError::InvalidArgument(
            "spatial region coordinates must be finite".to_owned(),
        ));
    }
    if min_x > max_x || min_y > max_y {
        return Err(StorageError::InvalidArgument(
            "spatial region requires min_x <= max_x and min_y <= max_y".to_owned(),
        ));
    }
    Ok(())
}

/// Inserts a 2D bounding box into `spatial_region_meta` and the `R-Tree` virtual table
/// `spatial_regions` in one atomic transaction.
pub fn insert_spatial_region(
    conn: &mut Connection,
    input: &SpatialRegionInput,
) -> Result<i64, StorageError> {
    if !VALID_SPATIAL_KINDS.contains(&input.kind.as_str()) {
        return Err(StorageError::InvalidArgument(format!(
            "invalid spatial region kind '{}'",
            input.kind
        )));
    }
    if input.page_id.trim().is_empty() || input.ref_id.trim().is_empty() {
        return Err(StorageError::InvalidArgument(
            "spatial region page_id and ref_id must not be empty".to_owned(),
        ));
    }
    validate_bbox(input.min_x, input.max_x, input.min_y, input.max_y)?;

    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "INSERT INTO spatial_region_meta (page_id, kind, ref_id) VALUES (?1, ?2, ?3)",
        params![input.page_id, input.kind, input.ref_id],
    )?;
    let region_id = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO spatial_regions (region_id, min_x, max_x, min_y, max_y)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            region_id,
            input.min_x,
            input.max_x,
            input.min_y,
            input.max_y
        ],
    )?;
    tx.commit()?;
    Ok(region_id)
}

/// Deletes all R-Tree spatial regions belonging to a page.
pub fn delete_page_spatial_regions(
    conn: &mut Connection,
    page_id: &str,
) -> Result<usize, StorageError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "DELETE FROM spatial_regions
         WHERE region_id IN (SELECT region_id FROM spatial_region_meta WHERE page_id = ?1)",
        params![page_id],
    )?;
    let removed = tx.execute(
        "DELETE FROM spatial_region_meta WHERE page_id = ?1",
        params![page_id],
    )?;
    tx.commit()?;
    Ok(removed)
}

/// Queries all spatial regions on `page_id` intersecting `[min_x, max_x] x [min_y, max_y]`.
pub fn query_spatial_regions(
    conn: &Connection,
    page_id: &str,
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
) -> Result<Vec<SpatialRegionHit>, StorageError> {
    validate_bbox(min_x, max_x, min_y, max_y)?;
    let mut stmt = conn.prepare(
        "SELECT r.region_id, m.page_id, m.kind, m.ref_id,
                r.min_x, r.max_x, r.min_y, r.max_y
         FROM spatial_regions r
         INNER JOIN spatial_region_meta m ON m.region_id = r.region_id
         WHERE m.page_id = ?1
           AND r.max_x >= ?2
           AND r.min_x <= ?3
           AND r.max_y >= ?4
           AND r.min_y <= ?5
         ORDER BY r.region_id ASC",
    )?;
    let rows = stmt.query_map(params![page_id, min_x, max_x, min_y, max_y], |row| {
        Ok(SpatialRegionHit {
            region_id: row.get(0)?,
            page_id: row.get(1)?,
            kind: row.get(2)?,
            ref_id: row.get(3)?,
            min_x: row.get(4)?,
            max_x: row.get(5)?,
            min_y: row.get(6)?,
            max_y: row.get(7)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}
