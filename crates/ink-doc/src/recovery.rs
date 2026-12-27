//! Post-save recovery snapshot writer and damaged-package page scanner.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::atomic_io::{sync_dir, write_atomic};
use crate::basenote::{basenote_filename, page_filename, parse_page_filename, BaseNoteMeta};
use crate::chunk_store::{pdf_path, put_chunk_checked, read_chunk};
use crate::error::DocError;
use crate::manifest::{
    required_min_reader_for_raw_chunk, LnoteManifest, Sha256Hex, CURRENT_FORMAT_VERSION, FORMAT_ID,
    MIN_WRITER_READER_VERSION,
};
use crate::packager::{collect_page_blob_refs, read_page_raw};
use crate::page::PageRecord;
use crate::path_guard;

const SNAPSHOT_GENERATION: u64 = 1;

/// Combines in-memory edits with readable data from the committed generations.
pub(crate) fn write_package_snapshot(
    package_dir: &Path,
    recovery_dir: &Path,
    base: &BaseNoteMeta,
    dirty_pages: &[PageRecord],
    new_chunks: &[(Sha256Hex, Vec<u8>)],
    min_reader_floor: u32,
) -> Result<PathBuf, DocError> {
    write_snapshot(
        Some(package_dir),
        recovery_dir,
        base,
        dirty_pages,
        new_chunks,
        min_reader_floor,
    )
}

/// Writes an emergency snapshot from memory. References missing from the supplied
/// data are listed in `recovery-missing.json` alongside the recovery manifest.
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

/// Like [`write_recovery_snapshot`], preserving the document's existing reader floor.
pub fn write_recovery_snapshot_with_min_reader(
    recovery_dir: &Path,
    base: &BaseNoteMeta,
    dirty_pages: &[PageRecord],
    new_chunks: &[(Sha256Hex, Vec<u8>)],
    min_reader_floor: u32,
) -> Result<PathBuf, DocError> {
    write_snapshot(
        None,
        recovery_dir,
        base,
        dirty_pages,
        new_chunks,
        min_reader_floor,
    )
}

#[derive(Default, serde::Serialize)]
struct MissingItems {
    #[serde(rename = "missingPages")]
    pages: BTreeSet<String>,
    #[serde(rename = "missingChunks")]
    chunks: BTreeSet<Sha256Hex>,
    #[serde(rename = "missingPdfs")]
    pdfs: BTreeSet<Sha256Hex>,
}

fn write_snapshot(
    source: Option<&Path>,
    recovery_dir: &Path,
    base: &BaseNoteMeta,
    dirty_pages: &[PageRecord],
    new_chunks: &[(Sha256Hex, Vec<u8>)],
    min_reader_floor: u32,
) -> Result<PathBuf, DocError> {
    base.validate()?;
    fs::create_dir_all(recovery_dir)?;

    let safe_doc_id = sanitize_dir_component(&base.document_id);
    let snapshot_dir = recovery_dir.join(format!("{safe_doc_id}_{}.lnote", ulid::Ulid::new()));
    fs::create_dir(&snapshot_dir)?;
    let mut guard = RecoveryCleanupGuard::new(snapshot_dir.clone());

    let pages_dir = snapshot_dir.join("pages");
    let chunks_dir = snapshot_dir.join("chunks");
    let pdfs_dir = snapshot_dir.join("pdfs");
    let audio_dir = snapshot_dir.join("audio");

    fs::create_dir_all(&pages_dir)?;
    fs::create_dir_all(&chunks_dir)?;
    fs::create_dir_all(&pdfs_dir)?;
    fs::create_dir_all(&audio_dir)?;

    let mut missing = MissingItems::default();
    let snapshot_base = recover_pages(source, &pages_dir, base, dirty_pages, &mut missing)?;
    let mut min_reader = MIN_WRITER_READER_VERSION.max(min_reader_floor);
    for (hash, payload) in new_chunks {
        put_chunk_checked(&snapshot_dir, hash, payload)?;
        missing.chunks.remove(hash);
        min_reader = min_reader.max(required_min_reader_for_raw_chunk(payload));
    }

    let mut pdf_count = 0u32;
    if let Some(pkg) = source {
        for hash in std::mem::take(&mut missing.chunks) {
            if let Ok(payload) = read_chunk(pkg, &hash) {
                put_chunk_checked(&snapshot_dir, &hash, &payload)?;
                min_reader = min_reader.max(required_min_reader_for_raw_chunk(&payload));
            } else {
                missing.chunks.insert(hash);
            }
        }
        for hash in std::mem::take(&mut missing.pdfs) {
            if recover_pdf(pkg, &snapshot_dir, &hash)? {
                pdf_count = pdf_count.saturating_add(1);
            } else {
                missing.pdfs.insert(hash);
            }
        }
    }
    if !missing.pages.is_empty() || !missing.chunks.is_empty() || !missing.pdfs.is_empty() {
        let bytes = serde_json::to_vec_pretty(&missing)
            .map_err(|err| DocError::MalformedManifest(err.to_string()))?;
        write_atomic(&snapshot_dir.join("recovery-missing.json"), &bytes)?;
    }

    let base_bytes = serde_json::to_vec_pretty(&snapshot_base)
        .map_err(|e| DocError::MalformedBaseNote(e.to_string()))?;
    let base_path = snapshot_dir.join(basenote_filename(Some(SNAPSHOT_GENERATION)));
    write_atomic(&base_path, &base_bytes)?;

    let page_count = u32::try_from(snapshot_base.page_order.len()).unwrap_or(u32::MAX);
    sync_dir(&pdfs_dir)?;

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
        active_generation: Some(SNAPSHOT_GENERATION),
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

fn recover_pages(
    source: Option<&Path>,
    pages_dir: &Path,
    base: &BaseNoteMeta,
    dirty_pages: &[PageRecord],
    missing: &mut MissingItems,
) -> Result<BaseNoteMeta, DocError> {
    let mut snapshot = base.clone();
    snapshot.page_generations.clear();
    missing.chunks.extend(base.vault_header_chunk.clone());
    let mut dirty = BTreeMap::new();
    for page in dirty_pages {
        page.validate()?;
        dirty.insert(&page.id, page);
        if !snapshot.page_order.contains(&page.id) {
            snapshot.page_order.push(page.id.clone());
        }
    }
    let mut stroke_count = 0u64;
    for id in &snapshot.page_order {
        let page = if let Some(edited) = dirty.get(id) {
            let mut page = (*edited).clone();
            page.stroke_count_before_saving = page.total_stroke_count();
            page
        } else {
            // The source manifest may be damaged. Never guess a generation by scanning.
            let generation = base.page_generations.get(id).copied();
            let Some(page) = source
                .and_then(|pkg| read_page_raw(pkg, id, generation).ok())
                .filter(|p| p.stroke_count_before_saving == p.total_stroke_count())
            else {
                missing.pages.insert(id.clone());
                continue;
            };
            page
        };
        collect_page_blob_refs(&page, &mut missing.chunks, &mut missing.pdfs);
        let bytes = serde_json::to_vec_pretty(&page)
            .map_err(|err| DocError::MalformedPage(id.clone(), err.to_string()))?;
        write_atomic(
            &pages_dir.join(page_filename(id, Some(SNAPSHOT_GENERATION))),
            &bytes,
        )?;
        snapshot
            .page_generations
            .insert(id.clone(), SNAPSHOT_GENERATION);
        stroke_count = stroke_count.saturating_add(u64::from(page.stroke_count_before_saving));
    }
    if missing.pages.is_empty() {
        snapshot.stroke_count_before_saving = stroke_count;
    }
    Ok(snapshot)
}

/// Stream the PDF to avoid allocating an entire external document during recovery.
fn recover_pdf(source: &Path, snapshot: &Path, hash: &str) -> Result<bool, DocError> {
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};

    let from = pdf_path(source, hash)?;
    if path_guard::check_package_dir(source, "pdfs").is_err()
        || !matches!(path_guard::metadata_without_links(&from), Ok(Some(meta)) if meta.is_file())
    {
        return Ok(false);
    }
    let Ok(mut input) = fs::File::open(from) else {
        return Ok(false);
    };
    let path = pdf_path(snapshot, hash)?;
    let mut output = fs::File::create(&path)?;
    let mut digest = Sha256::new();
    let mut buf = [0; 8192];
    while let Ok(n) = input.read(&mut buf) {
        if n == 0 {
            if format!("{:x}", digest.finalize()) == hash {
                output.sync_all()?;
                return Ok(true);
            }
            break;
        }
        digest.update(&buf[..n]);
        output.write_all(&buf[..n])?;
    }
    drop(output);
    fs::remove_file(path)?;
    Ok(false)
}

/// Scans `package_dir/pages/` for valid readable `.lpage` files (both generation-stamped
/// `p{id}.v{gen}.lpage` and legacy `{id}.lpage`), ignores corrupted files, and retains the
/// highest generation per `page_id`.
pub fn scan_recoverable_pages(package_dir: &Path) -> Result<Vec<PageRecord>, DocError> {
    path_guard::check_package_dirs(package_dir)?;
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
    use crate::chunk_store::{put_chunk, put_pdf_dedup, read_chunk, sha256_hex};
    use crate::packager::LnotePackager;

    fn page(id: &str, hash: Sha256Hex) -> PageRecord {
        PageRecord {
            id: id.into(),
            width_pt: 595.0,
            height_pt: 842.0,
            rotation_deg: 0,
            template_override: None,
            pdf_pointer: None,
            expand_margins_pt: [0.0; 4],
            layers: vec![crate::page::LayerRecord {
                id: "layer-1".into(),
                name: "Ink".into(),
                visible: true,
                locked: false,
                opacity: 1.0,
                stroke_chunk: Some(hash),
                stroke_count: 0,
            }],
            attachment_chunk: None,
            stroke_count_before_saving: 0,
            ocr_dirty: false,
            edited_at_ms: 0,
        }
    }

    #[test]
    fn package_snapshot_reopens_without_the_source_package() {
        let source = tempfile::tempdir().unwrap();
        let recovery = tempfile::tempdir().unwrap();
        let pkg = source.path();
        let mut base = sample_base();
        base.page_order = vec!["clean".into(), "dirty".into()];
        base.page_generations.insert("clean".into(), 7);
        let v2 = b"INKB\x02\x00\x00\x00\x00\x00";
        let clean_hash = put_chunk(pkg, v2).unwrap();
        let mut clean = page("clean", clean_hash.clone());
        clean.pdf_pointer = Some(crate::page::PdfPagePointer {
            pdf_hash: put_pdf_dedup(pkg, b"%PDF-1.7").unwrap(),
            page_index: 0,
        });
        write_atomic(
            &pkg.join("pages").join(page_filename("clean", Some(7))),
            &serde_json::to_vec(&clean).unwrap(),
        )
        .unwrap();
        let new_bytes = b"INKB\x01\x00\x00\x00\x00\x00".to_vec();
        let new_hash = sha256_hex(&new_bytes);
        let mut dirty = page("dirty", new_hash.clone());
        dirty.attachment_chunk = Some(put_chunk(pkg, b"attachment").unwrap());
        let snapshot = write_package_snapshot(
            pkg,
            recovery.path(),
            &base,
            std::slice::from_ref(&dirty),
            &[(new_hash, new_bytes)],
            MIN_WRITER_READER_VERSION,
        )
        .unwrap();
        source.close().unwrap();

        assert_eq!(LnotePackager::load_page(&snapshot, "clean").unwrap(), clean);
        assert_eq!(LnotePackager::load_page(&snapshot, "dirty").unwrap(), dirty);
        assert_eq!(read_chunk(&snapshot, &clean_hash).unwrap(), v2);
        assert_eq!(
            LnotePackager::open_manifest(&snapshot).unwrap().min_reader,
            3
        );
        assert!(
            LnotePackager::verify_health(&snapshot, true)
                .unwrap()
                .healthy
        );
        assert!(!snapshot.join("recovery-missing.json").exists());
    }

    #[test]
    fn partial_snapshot_lists_unavailable_items_and_preserves_dirty_page() {
        let recovery = tempfile::tempdir().unwrap();
        let mut base = sample_base();
        base.page_order = vec!["lost".into(), "dirty".into()];
        let hash = sha256_hex(b"missing");
        let dirty = page("dirty", hash.clone());
        let snapshot = write_recovery_snapshot_with_min_reader(
            recovery.path(),
            &base,
            std::slice::from_ref(&dirty),
            &[],
            3,
        )
        .unwrap();
        assert_eq!(LnotePackager::load_page(&snapshot, "dirty").unwrap(), dirty);
        assert_eq!(
            LnotePackager::open_manifest(&snapshot).unwrap().min_reader,
            3
        );
        let missing: serde_json::Value =
            serde_json::from_slice(&fs::read(snapshot.join("recovery-missing.json")).unwrap())
                .unwrap();
        assert_eq!(missing["missingPages"], serde_json::json!(["lost"]));
        assert_eq!(missing["missingChunks"], serde_json::json!([hash]));
    }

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

    fn sample_base() -> BaseNoteMeta {
        BaseNoteMeta {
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
        }
    }

    #[test]
    fn recovery_snapshot_requires_zero_reserved_for_inkb_v2_min_reader() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let rec_dir = dir.path().join("recovery");
        let base = sample_base();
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
