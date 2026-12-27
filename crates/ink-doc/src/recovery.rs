//! Post-save recovery snapshot writer and damaged-package page scanner.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::atomic_io::{sync_dir, write_atomic};
use crate::basenote::{basenote_filename, page_filename, parse_page_filename, BaseNoteMeta};
use crate::chunk_store::put_chunk_checked;
use crate::error::DocError;
use crate::manifest::{
    required_min_reader_for_raw_chunk, LnoteManifest, Sha256Hex, CURRENT_FORMAT_VERSION, FORMAT_ID,
    MIN_WRITER_READER_VERSION,
};
use crate::page::PageRecord;

/// Writes a self-contained emergency `.lnote` recovery snapshot into
/// `recovery_dir/<doc_id>_<ulid>.lnote/` so user ink is never silently lost on post-save
/// verification failure.
pub fn write_recovery_snapshot(
    recovery_dir: &Path,
    base: &BaseNoteMeta,
    dirty_pages: &[PageRecord],
    new_chunks: &[(Sha256Hex, Vec<u8>)],
) -> Result<PathBuf, DocError> {
    write_recovery_snapshot_with_min_reader(
        recovery_dir,
        base,
        dirty_pages,
        new_chunks,
        MIN_WRITER_READER_VERSION,
    )
}

/// Writes a self-contained emergency `.lnote` recovery snapshot into
/// `recovery_dir/<doc_id>_<ulid>.lnote/`, preserving a monotonic `minReader` floor across
/// both `min_reader_floor` and any `INKB` v2 payloads in `new_chunks`.
pub fn write_recovery_snapshot_with_min_reader(
    recovery_dir: &Path,
    base: &BaseNoteMeta,
    dirty_pages: &[PageRecord],
    new_chunks: &[(Sha256Hex, Vec<u8>)],
    min_reader_floor: u32,
) -> Result<PathBuf, DocError> {
    fs::create_dir_all(recovery_dir)?;

    let safe_doc_id = sanitize_dir_component(&base.document_id);
    let snapshot_dir = recovery_dir.join(format!("{safe_doc_id}_{}.lnote", ulid::Ulid::new()));
    let mut guard = RecoveryCleanupGuard::new(snapshot_dir.clone());

    let pages_dir = snapshot_dir.join("pages");
    let chunks_dir = snapshot_dir.join("chunks");
    let pdfs_dir = snapshot_dir.join("pdfs");
    let audio_dir = snapshot_dir.join("audio");

    fs::create_dir_all(&pages_dir)?;
    fs::create_dir_all(&chunks_dir)?;
    fs::create_dir_all(&pdfs_dir)?;
    fs::create_dir_all(&audio_dir)?;

    for (hash, payload) in new_chunks {
        put_chunk_checked(&snapshot_dir, hash, payload)?;
    }

    let snapshot_gen = 1u64;
    let mut snapshot_base = base.clone();
    let mut referenced_pdfs = BTreeSet::new();

    for page in dirty_pages {
        let mut locked_page = page.clone();
        locked_page.stroke_count_before_saving = locked_page.total_stroke_count();
        locked_page.validate()?;

        if let Some(ref ptr) = locked_page.pdf_pointer {
            referenced_pdfs.insert(ptr.pdf_hash.clone());
        }

        let page_bytes = serde_json::to_vec_pretty(&locked_page)
            .map_err(|e| DocError::MalformedPage(locked_page.id.clone(), e.to_string()))?;
        let page_path = pages_dir.join(page_filename(&locked_page.id, Some(snapshot_gen)));
        write_atomic(&page_path, &page_bytes)?;

        snapshot_base
            .page_generations
            .insert(locked_page.id.clone(), snapshot_gen);
        if !snapshot_base
            .page_order
            .iter()
            .any(|id| id == &locked_page.id)
        {
            snapshot_base.page_order.push(locked_page.id.clone());
        }
    }

    let base_bytes = serde_json::to_vec_pretty(&snapshot_base)
        .map_err(|e| DocError::MalformedBaseNote(e.to_string()))?;
    let base_path = snapshot_dir.join(basenote_filename(Some(snapshot_gen)));
    write_atomic(&base_path, &base_bytes)?;

    let page_count = u32::try_from(snapshot_base.page_order.len()).unwrap_or(u32::MAX);
    let pdf_count = u32::try_from(referenced_pdfs.len()).unwrap_or(u32::MAX);

    let chunks_min_reader = new_chunks
        .iter()
        .fold(MIN_WRITER_READER_VERSION, |acc, (_, payload)| {
            acc.max(required_min_reader_for_raw_chunk(payload))
        });
    let min_reader = MIN_WRITER_READER_VERSION
        .max(min_reader_floor)
        .max(chunks_min_reader);

    let manifest = LnoteManifest {
        format: FORMAT_ID.to_string(),
        format_version: CURRENT_FORMAT_VERSION,
        min_reader,
        writer_version: format!("inkforge-{}", env!("CARGO_PKG_VERSION")),
        document_id: snapshot_base.document_id.clone(),
        written_at: format_utc_now_iso8601(),
        page_count,
        pdf_count,
        audio_count: 0,
        encrypted_vault: snapshot_base.vault_header_chunk.is_some(),
        schema_checksum: None,
        active_generation: Some(snapshot_gen),
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| DocError::MalformedManifest(e.to_string()))?;
    write_atomic(&snapshot_dir.join("manifest.lnm"), &manifest_bytes)?;

    sync_dir(&pages_dir)?;
    sync_dir(&chunks_dir)?;
    sync_dir(&snapshot_dir)?;
    sync_dir(recovery_dir)?;

    guard.defuse();
    Ok(snapshot_dir)
}

/// Scans `package_dir/pages/` for valid readable `.lpage` files (both generation-stamped
/// `p{id}.v{gen}.lpage` and legacy `{id}.lpage`), ignores corrupted files, and retains the
/// highest generation per `page_id`.
pub fn scan_recoverable_pages(package_dir: &Path) -> Result<Vec<PageRecord>, DocError> {
    let pages_dir = package_dir.join("pages");
    if !pages_dir.is_dir() {
        return Ok(Vec::new());
    }

    let mut best_by_id: BTreeMap<String, (Option<u64>, PageRecord)> = BTreeMap::new();

    for entry_res in fs::read_dir(&pages_dir)? {
        let Ok(entry) = entry_res else {
            continue;
        };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }

        let file_name = entry.file_name();
        let Some(name_str) = file_name.to_str() else {
            continue;
        };
        if name_str.contains(".tmp.") {
            continue;
        }

        let Some((parsed_page_id, generation)) = parse_page_filename(name_str) else {
            continue;
        };

        let Ok(bytes) = fs::read(entry.path()) else {
            continue;
        };
        let Ok(page) = serde_json::from_slice::<PageRecord>(&bytes) else {
            continue;
        };

        if page.id != parsed_page_id || page.validate().is_err() {
            continue;
        }

        let replace = match best_by_id.get(&parsed_page_id) {
            None => true,
            Some((existing_gen, _)) => generation > *existing_gen,
        };
        if replace {
            best_by_id.insert(parsed_page_id, (generation, page));
        }
    }

    Ok(best_by_id.into_values().map(|(_, page)| page).collect())
}

/// Lists all `.lnote` recovery snapshot directories inside `recovery_dir` in deterministic order.
pub fn list_recovery_snapshots(recovery_dir: &Path) -> Result<Vec<PathBuf>, DocError> {
    if !recovery_dir.is_dir() {
        return Ok(Vec::new());
    }

    let mut snapshots = Vec::new();
    for entry_res in fs::read_dir(recovery_dir)? {
        let entry = entry_res?;
        let file_type = entry.file_type()?;
        if !file_type.is_dir() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(name_str) = file_name.to_str() else {
            continue;
        };
        if Path::new(name_str)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnote"))
            && !name_str.contains(".tmp.")
            && !name_str.contains(".staging.")
        {
            snapshots.push(entry.path());
        }
    }

    snapshots.sort();
    Ok(snapshots)
}

fn sanitize_dir_component(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "unknown".to_string()
    } else {
        cleaned
    }
}

fn format_utc_now_iso8601() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format_unix_secs_iso8601(secs)
}

fn format_unix_secs_iso8601(secs: u64) -> String {
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;

    // Howard Hinnant's civil-from-days algorithm (days since 1970-01-01).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = i64::try_from(yoe).unwrap_or(0) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };

    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z")
}

struct RecoveryCleanupGuard {
    path: PathBuf,
    armed: bool,
}

impl RecoveryCleanupGuard {
    const fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn defuse(&mut self) {
        self.armed = false;
    }
}

impl Drop for RecoveryCleanupGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_epoch_and_known_date_format_to_iso8601_utc() {
        assert_eq!(format_unix_secs_iso8601(0), "1970-01-01T00:00:00Z");
        // 2026-12-05T13:00:00Z = 1796475600
        assert_eq!(
            format_unix_secs_iso8601(1_796_475_600),
            "2026-12-05T13:00:00Z"
        );
    }

    #[test]
    fn sanitize_dir_component_strips_separators() {
        assert_eq!(sanitize_dir_component("01JABC-123_X"), "01JABC-123_X");
        assert_eq!(sanitize_dir_component("../evil/doc"), "___evil_doc");
        assert_eq!(sanitize_dir_component(""), "unknown");
    }

    #[test]
    fn recovery_snapshot_requires_zero_reserved_for_inkb_v2_min_reader() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let rec_dir = dir.path().join("recovery");
        let base = BaseNoteMeta {
            document_id: "01JRECDOC00000000000000001".to_string(),
            title: "Recovery Header Check".to_string(),
            doc_kind: crate::basenote::DocumentKind::Notebook,
            folder_id: None,
            order_key: "a0".to_string(),
            cover_id: None,
            tags: Vec::new(),
            stroke_count_before_saving: 0,
            page_order: vec!["01JRECPAGE0000000000000001".to_string()],
            page_generations: BTreeMap::new(),
            default_template: serde_json::json!({ "kind": "blank" }),
            thumb_file: None,
            is_locked: false,
            vault_header_chunk: None,
            scroll_bookmark: None,
            created_at_ms: 1_765_000_000_000,
            updated_hlc: ink_contracts::HlcTimestamp {
                wall_ms: 1_765_000_000_000,
                logical: 0,
                replica_id: 1,
            },
        };

        let mut bad_reserved = b"INKB".to_vec();
        bad_reserved.extend_from_slice(&[0x02, 0x01]);
        bad_reserved.extend_from_slice(&1u32.to_le_bytes());
        let bad_hash = crate::chunk_store::sha256_hex(&bad_reserved);

        let snap_bad = write_recovery_snapshot(&rec_dir, &base, &[], &[(bad_hash, bad_reserved)])
            .expect("write recovery snapshot");
        let manifest_bad =
            crate::packager::LnotePackager::open_manifest(&snap_bad).expect("open manifest");
        assert_eq!(manifest_bad.min_reader, MIN_WRITER_READER_VERSION);

        let mut valid_v2 = b"INKB".to_vec();
        valid_v2.extend_from_slice(&[0x02, 0x00]);
        valid_v2.extend_from_slice(&1u32.to_le_bytes());
        let valid_hash = crate::chunk_store::sha256_hex(&valid_v2);

        let snap_valid = write_recovery_snapshot(&rec_dir, &base, &[], &[(valid_hash, valid_v2)])
            .expect("write recovery snapshot v2");
        let manifest_valid =
            crate::packager::LnotePackager::open_manifest(&snap_valid).expect("open manifest v2");
        assert_eq!(
            manifest_valid.min_reader,
            crate::manifest::MIN_READER_VERSION_INKB_V2
        );
    }
}
