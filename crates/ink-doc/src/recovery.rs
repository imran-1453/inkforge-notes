//! Post-save recovery snapshot writer and damaged-package page scanner.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::atomic_io::{is_temp_file_name, sync_dir, write_atomic};
use crate::basenote::{basenote_filename, page_filename, parse_page_filename, BaseNoteMeta};
use crate::chunk_store::{pdf_path, put_chunk_checked, read_chunk, sha256_hex};
use crate::error::DocError;
use crate::manifest::{
    required_min_reader_for_raw_chunk, LnoteManifest, Sha256Hex, CURRENT_FORMAT_VERSION, FORMAT_ID,
    MIN_WRITER_READER_VERSION,
};
use crate::packager::{collect_page_blob_refs, read_page_raw, LnotePackager};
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
    crate::packager::require_plain(package_dir)?;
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
/// data are listed in `recovery-missing.json` alongside the recovery manifest. If an intact snapshot
/// of the same content already exists, its path is returned instead.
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

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct MissingItems {
    #[serde(rename = "missingPages")]
    pages: BTreeSet<String>,
    #[serde(rename = "missingChunks")]
    chunks: BTreeSet<Sha256Hex>,
    #[serde(rename = "missingPdfs")]
    pdfs: BTreeSet<Sha256Hex>,
    /// Recordings are left in the package because of their size.
    #[serde(rename = "missingAudio")]
    audio: BTreeSet<String>,
}

impl MissingItems {
    fn is_empty(&self) -> bool {
        self.content_complete() && self.audio.is_empty()
    }

    fn content_complete(&self) -> bool {
        self.pages.is_empty() && self.chunks.is_empty() && self.pdfs.is_empty()
    }
}

/// Everything a snapshot will hold, worked out before anything is written.
struct SnapshotPlan {
    base: BaseNoteMeta,
    pages: Vec<PageRecord>,
    /// Blobs to copy from the package.
    chunks: BTreeSet<Sha256Hex>,
    pdfs: BTreeSet<Sha256Hex>,
    missing: MissingItems,
    min_reader: u32,
}

/// File in a snapshot with the key of its content, see [`SnapshotPlan::key`].
const KEY_FILE: &str = "recovery-key";

fn write_snapshot(
    source: Option<&Path>,
    recovery_dir: &Path,
    base: &BaseNoteMeta,
    dirty_pages: &[PageRecord],
    new_chunks: &[(Sha256Hex, Vec<u8>)],
    min_reader_floor: u32,
) -> Result<PathBuf, DocError> {
    crate::packager::require_plain_base(base)?;
    base.validate()?;
    path_guard::metadata_without_links(recovery_dir)?;
    let mut plan = plan_snapshot(source, base, dirty_pages, new_chunks, min_reader_floor)?;
    let key = plan.key(new_chunks)?;
    let prefix = format!("{}_", sanitize_dir_component(&base.document_id));
    // The app retries a failed save every few seconds. One copy of the same ink is enough.
    for path in list_recovery_snapshots(recovery_dir)? {
        let is_ours = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(&prefix));
        if is_ours && plan.is_stored_at(&path, &key) {
            return Ok(path);
        }
    }

    fs::create_dir_all(recovery_dir)?;
    let snapshot_dir = next_snapshot_path(recovery_dir, &prefix)?;
    fs::create_dir(&snapshot_dir)?;
    let mut guard = RecoveryCleanupGuard::new(snapshot_dir.clone());

    let pages_dir = snapshot_dir.join("pages");
    let chunks_dir = snapshot_dir.join("chunks");
    let pdfs_dir = snapshot_dir.join("pdfs");
    for dir in [&pages_dir, &chunks_dir, &pdfs_dir] {
        fs::create_dir(dir)?;
    }
    fs::create_dir(snapshot_dir.join("audio"))?;

    for page in &plan.pages {
        let bytes = serde_json::to_vec_pretty(page)
            .map_err(|err| DocError::MalformedPage(page.id.clone(), err.to_string()))?;
        let name = page_filename(&page.id, Some(SNAPSHOT_GENERATION));
        write_atomic(&pages_dir.join(name), &bytes)?;
    }
    for (hash, payload) in new_chunks {
        put_chunk_checked(&snapshot_dir, hash, payload)?;
    }
    let mut pdf_count = 0u32;
    if let Some(pkg) = source {
        for hash in std::mem::take(&mut plan.chunks) {
            if let Ok(payload) = read_chunk(pkg, &hash) {
                put_chunk_checked(&snapshot_dir, &hash, &payload)?;
            } else {
                plan.missing.chunks.insert(hash);
            }
        }
        for hash in std::mem::take(&mut plan.pdfs) {
            if recover_pdf(pkg, &snapshot_dir, &hash)? {
                pdf_count = pdf_count.saturating_add(1);
            } else {
                plan.missing.pdfs.insert(hash);
            }
        }
    }
    if !plan.missing.is_empty() {
        let bytes = serde_json::to_vec_pretty(&plan.missing)
            .map_err(|err| DocError::MalformedManifest(err.to_string()))?;
        write_atomic(&snapshot_dir.join("recovery-missing.json"), &bytes)?;
    }
    write_atomic(&snapshot_dir.join(KEY_FILE), key.as_bytes())?;

    let snapshot_base = &plan.base;
    let base_bytes = serde_json::to_vec_pretty(snapshot_base)
        .map_err(|e| DocError::MalformedBaseNote(e.to_string()))?;
    let base_path = snapshot_dir.join(basenote_filename(Some(SNAPSHOT_GENERATION)));
    write_atomic(&base_path, &base_bytes)?;

    let page_count = u32::try_from(snapshot_base.page_order.len()).unwrap_or(u32::MAX);
    sync_dir(&pdfs_dir)?;

    let manifest = LnoteManifest {
        format: FORMAT_ID.to_string(),
        format_version: CURRENT_FORMAT_VERSION,
        min_reader: plan.min_reader,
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
    if plan.is_stored_at(&snapshot_dir, &key) {
        prune_snapshots(
            recovery_dir,
            &snapshot_dir,
            &base.document_id,
            &prefix,
            !plan.missing.content_complete(),
            |path| owns_plain_snapshot(path, &base.document_id),
        );
    } else {
        // Keep salvageable data available, but exclude this copy from retention.
        let _ = fs::remove_file(snapshot_dir.join(KEY_FILE));
    }
    Ok(snapshot_dir)
}

fn snapshot_id(path: &Path, prefix: &str) -> Option<ulid::Ulid> {
    let suffix = path
        .file_name()?
        .to_str()?
        .strip_prefix(prefix)?
        .strip_suffix(".lnote")?;
    let stamp = suffix.parse::<ulid::Ulid>().ok()?;
    (stamp.to_string() == suffix).then_some(stamp)
}

pub(crate) fn next_snapshot_path(dir: &Path, prefix: &str) -> Result<PathBuf, DocError> {
    let mut next = ulid::Ulid::new();
    if let Some(last) = list_recovery_snapshots(dir)?
        .iter()
        .filter_map(|p| snapshot_id(p, prefix))
        .max()
    {
        if last >= next {
            next = ulid::Ulid(
                last.0
                    .checked_add(1)
                    .ok_or_else(|| std::io::Error::other("snapshot sequence exhausted"))?,
            );
        }
    }
    Ok(dir.join(format!("{prefix}{next}.lnote")))
}

fn missing_items(path: &Path) -> Option<MissingItems> {
    match path_guard::read_file(&path.join("recovery-missing.json")).ok()? {
        Some(bytes) => serde_json::from_slice(&bytes).ok(),
        None => Some(MissingItems::default()),
    }
}

fn owns_plain_snapshot(path: &Path, id: &str) -> bool {
    let Ok(Some((mut file, 64))) = path_guard::open_file(&path.join(KEY_FILE)) else {
        return false;
    };
    let mut key = [0; 64];
    file.read_exact(&mut key).is_ok()
        && std::str::from_utf8(&key).is_ok_and(crate::manifest::is_valid_sha256_hex)
        && LnotePackager::open_basenote(path).is_ok_and(|base| base.document_id == id)
        && missing_items(path).is_some_and(|items| items.matches_health(path))
}

/// Only consider completed snapshots for the same document. Cleanup is best effort.
pub(crate) fn prune_snapshots(
    dir: &Path,
    current: &Path,
    id: &str,
    prefix: &str,
    partial: bool,
    mut owns: impl FnMut(&Path) -> bool,
) {
    const LIMIT: usize = 5;
    let Ok(Some(_)) = path_guard::metadata_without_links(dir) else {
        return;
    };
    let Ok(paths) = list_recovery_snapshots(dir) else {
        return;
    };
    let mut older = Vec::new();
    for path in paths {
        // Another writer may already have published a later snapshot.
        if path.as_path() >= current || snapshot_id(&path, prefix).is_none() {
            continue;
        }
        let Ok(manifest) = LnotePackager::open_manifest(&path) else {
            continue;
        };
        if manifest.document_id == id
            && manifest.active_generation == Some(SNAPSHOT_GENERATION)
            && owns(&path)
        {
            older.push(path);
        }
    }
    if older.len() < LIMIT {
        return;
    }
    older.reverse();
    // Audio stays in the source package even when every page and blob was recovered.
    let protected = if partial {
        older
            .iter()
            .position(|path| missing_items(path).is_some_and(|items| items.content_complete()))
    } else {
        None
    };
    let mut slots = LIMIT - 1 - usize::from(protected.is_some());
    for (index, path) in older.into_iter().enumerate() {
        if Some(index) == protected {
            continue;
        }
        if slots > 0 {
            slots -= 1;
        } else {
            let _ = fs::remove_dir_all(path);
        }
    }
}

impl SnapshotPlan {
    /// Identifies the content of the snapshot. Timestamps are left out because every retry of a
    /// save has new ones.
    fn key(&self, new_chunks: &[(Sha256Hex, Vec<u8>)]) -> Result<Sha256Hex, DocError> {
        let mut base = self.base.clone();
        base.updated_hlc = ink_contracts::HlcTimestamp {
            wall_ms: 0,
            logical: 0,
            replica_id: 0,
        };
        let mut pages = self.pages.clone();
        for page in &mut pages {
            page.edited_at_ms = 0;
        }
        let supplied: BTreeSet<&Sha256Hex> = new_chunks.iter().map(|(hash, _)| hash).collect();
        let content = (
            &base,
            &pages,
            &supplied,
            &self.chunks,
            &self.pdfs,
            &self.missing,
            self.min_reader,
        );
        let bytes = serde_json::to_vec(&content)
            .map_err(|err| DocError::MalformedBaseNote(err.to_string()))?;
        Ok(sha256_hex(&bytes))
    }

    /// `true` if `dir` is a snapshot with this key that is still intact.
    fn is_stored_at(&self, dir: &Path, key: &str) -> bool {
        let same_key = matches!(path_guard::read_file(&dir.join(KEY_FILE)), Ok(Some(k)) if k == key.as_bytes());
        same_key && self.missing.matches_health(dir)
    }
}

impl MissingItems {
    fn matches_health(&self, dir: &Path) -> bool {
        LnotePackager::verify_health(dir, true).is_ok_and(|health| {
            // Pages come in document order, the other two lists are sorted.
            let pages: BTreeSet<String> = health.missing_pages.into_iter().collect();
            health.stroke_count_mismatches.is_empty()
                && pages == self.pages
                && health.missing_chunks.iter().eq(self.chunks.iter())
                && health.missing_pdfs.iter().eq(self.pdfs.iter())
        })
    }
}

fn plan_snapshot(
    source: Option<&Path>,
    base: &BaseNoteMeta,
    dirty_pages: &[PageRecord],
    new_chunks: &[(Sha256Hex, Vec<u8>)],
    min_reader_floor: u32,
) -> Result<SnapshotPlan, DocError> {
    let mut plan = SnapshotPlan {
        base: base.clone(),
        pages: Vec::new(),
        chunks: BTreeSet::new(),
        pdfs: BTreeSet::new(),
        missing: MissingItems::default(),
        min_reader: MIN_WRITER_READER_VERSION.max(min_reader_floor),
    };
    collect_pages(source, dirty_pages, &mut plan)?;
    for (hash, payload) in new_chunks {
        plan.missing.chunks.remove(hash);
        plan.min_reader = plan
            .min_reader
            .max(required_min_reader_for_raw_chunk(payload));
    }
    let Some(pkg) = source else {
        return Ok(plan);
    };
    for hash in std::mem::take(&mut plan.missing.chunks) {
        if let Ok(payload) = read_chunk(pkg, &hash) {
            plan.min_reader = plan
                .min_reader
                .max(required_min_reader_for_raw_chunk(&payload));
            plan.chunks.insert(hash);
        } else {
            plan.missing.chunks.insert(hash);
        }
    }
    for hash in std::mem::take(&mut plan.missing.pdfs) {
        if copy_pdf(pkg, &hash, &mut std::io::sink())? {
            plan.pdfs.insert(hash);
        } else {
            plan.missing.pdfs.insert(hash);
        }
    }
    if path_guard::check_package_dir(pkg, "audio").is_ok() {
        if let Ok(entries) = fs::read_dir(pkg.join("audio")) {
            plan.missing.audio = entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| !is_temp_file_name(name))
                .collect();
        }
    }
    Ok(plan)
}

/// Collects the edited pages and the readable pages of the package. Every blob they refer to is
/// first noted as missing.
fn collect_pages(
    source: Option<&Path>,
    dirty_pages: &[PageRecord],
    plan: &mut SnapshotPlan,
) -> Result<(), DocError> {
    let generations = std::mem::take(&mut plan.base.page_generations);
    let missing = &mut plan.missing;
    missing.chunks.extend(plan.base.vault_header_chunk.clone());
    let mut dirty = BTreeMap::new();
    for page in dirty_pages {
        page.validate()?;
        dirty.insert(&page.id, page);
        if !plan.base.page_order.contains(&page.id) {
            plan.base.page_order.push(page.id.clone());
        }
    }
    let mut stroke_count = 0u64;
    for id in &plan.base.page_order {
        let page = if let Some(edited) = dirty.get(id) {
            let mut page = (*edited).clone();
            page.stroke_count_before_saving = page.total_stroke_count();
            page
        } else {
            // The source manifest may be damaged. Never guess a generation by scanning.
            let generation = generations.get(id).copied();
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
        plan.base
            .page_generations
            .insert(id.clone(), SNAPSHOT_GENERATION);
        stroke_count = stroke_count.saturating_add(u64::from(page.stroke_count_before_saving));
        plan.pages.push(page);
    }
    if missing.pages.is_empty() {
        plan.base.stroke_count_before_saving = stroke_count;
    }
    Ok(())
}

/// Copies an intact PDF into the snapshot. Returns `false` if the package has none.
fn recover_pdf(source: &Path, snapshot: &Path, hash: &str) -> Result<bool, DocError> {
    let path = pdf_path(snapshot, hash)?;
    let mut output = fs::File::create(&path)?;
    if copy_pdf(source, hash, &mut output)? {
        output.sync_all()?;
        return Ok(true);
    }
    drop(output);
    fs::remove_file(path)?;
    Ok(false)
}

/// Streams a PDF to `output` to avoid allocating an entire external document during recovery.
/// Returns `false` if it is missing or does not match its hash.
fn copy_pdf(source: &Path, hash: &str, output: &mut impl Write) -> Result<bool, DocError> {
    use sha2::{Digest, Sha256};

    if path_guard::check_package_dir(source, "pdfs").is_err() {
        return Ok(false);
    }
    let Ok(Some((mut input, _))) = path_guard::open_file(&pdf_path(source, hash)?) else {
        return Ok(false);
    };
    let mut digest = Sha256::new();
    let mut buf = [0; 8192];
    while let Ok(n) = input.read(&mut buf) {
        if n == 0 {
            return Ok(format!("{:x}", digest.finalize()) == hash);
        }
        digest.update(&buf[..n]);
        output.write_all(&buf[..n])?;
    }
    Ok(false)
}

/// Scans `package_dir/pages/` for valid readable `.lpage` files (both generation-stamped
/// `p{id}.v{gen}.lpage` and legacy `{id}.lpage`), ignores corrupted files, and retains the
/// highest generation per `page_id`.
pub fn scan_recoverable_pages(package_dir: &Path) -> Result<Vec<PageRecord>, DocError> {
    crate::packager::require_plain(package_dir)?;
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

pub(crate) struct RecoveryCleanupGuard {
    path: PathBuf,
    armed: bool,
}

impl RecoveryCleanupGuard {
    pub(crate) const fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    pub(crate) fn defuse(&mut self) {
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
    use crate::chunk_store::{put_chunk, put_pdf_dedup};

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
    fn damaged_manifest_preserves_plain_ink_but_never_recovers_a_vault_as_plain() {
        let source = tempfile::tempdir().unwrap();
        let pkg = source.path();
        let recovery = tempfile::tempdir().unwrap();
        let mut ink = b"INKB\x01\0\x01\0\0\0secret-stroke123".to_vec();
        ink.extend([0; 9]);
        ink.extend(b"\x0bINKS\x01\x21\x01\0\0\0\0");
        let hash = put_chunk(pkg, &ink).unwrap();
        let mut p = page("one", hash.clone());
        p.layers[0].stroke_count = 1;
        p.stroke_count_before_saving = 1;
        let mut base = sample_base();
        base.page_order = vec![p.id.clone()];
        base.page_generations.insert(p.id.clone(), 1);
        let path = pkg.join("manifest.lnm");
        write_atomic(&path, b"not JSON").unwrap();
        write_atomic(
            &pkg.join("pages").join(page_filename("one", Some(1))),
            &serde_json::to_vec(&p).unwrap(),
        )
        .unwrap();
        assert_eq!(scan_recoverable_pages(pkg).unwrap(), [p]);
        let snapshot = |dir: &Path| write_package_snapshot(pkg, dir, &base, &[], &[], 2);
        let saved = snapshot(recovery.path()).unwrap();
        assert_eq!(read_chunk(&saved, &hash).unwrap(), ink);
        let denied = recovery.path().join("forbidden");
        write_atomic(&pkg.join("note.inkd"), b"wrapped").unwrap();
        for missing in [false, true] {
            if missing {
                fs::remove_file(&path).unwrap();
            }
            assert!(scan_recoverable_pages(pkg).is_err());
            assert!(snapshot(&denied).is_err());
            assert!(!denied.exists());
            assert!(put_pdf_dedup(pkg, b"private").is_err());
            assert!(!pkg.join("pdfs").exists());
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
    fn keeps_five_newest_snapshots_per_note() {
        let dir = tempfile::tempdir().unwrap();
        let mut base = sample_base();
        let save =
            |base: &BaseNoteMeta| write_recovery_snapshot(dir.path(), base, &[], &[]).unwrap();
        let mut other = base.clone();
        other.document_id.push_str("_other");
        let keep = save(&other);
        let lookalike = dir
            .path()
            .join(format!("{}_manual.lnote", base.document_id));
        fs::create_dir(&lookalike).unwrap();
        let mut paths = Vec::new();
        for n in 0..7 {
            base.title = format!("Copy {n}");
            paths.push(save(&base));
        }
        assert!(keep.exists() && lookalike.exists());
        assert!(paths[..2].iter().all(|p| !p.exists()));
        assert!(paths[2..].iter().all(|p| p.exists()));
    }

    #[test]
    fn snapshots_stay_ordered_after_clock_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let mut base = sample_base();
        let first = write_recovery_snapshot(dir.path(), &base, &[], &[]).unwrap();
        let future = dir.path().join(format!(
            "{}_70000000000000000000000000.lnote",
            base.document_id
        ));
        fs::rename(first, &future).unwrap();
        base.title.push('2');
        let next = write_recovery_snapshot(dir.path(), &base, &[], &[]).unwrap();
        assert!(next > future);
    }

    #[test]
    fn partial_snapshots_preserve_the_last_complete_copy() {
        let dir = tempfile::tempdir().unwrap();
        let mut base = sample_base();
        let mut clean = page(&base.page_order[0], String::new());
        clean.layers[0].stroke_chunk = None;
        let complete = write_recovery_snapshot(dir.path(), &base, &[clean], &[]).unwrap();
        assert!(
            LnotePackager::verify_health(&complete, true)
                .unwrap()
                .healthy
        );
        fs::write(
            complete.join("recovery-missing.json"),
            br#"{"missingPages":[],"missingChunks":[],"missingPdfs":[],"missingAudio":["voice"]}"#,
        )
        .unwrap();
        for n in 0..6 {
            base.title = format!("Partial {n}");
            write_recovery_snapshot(dir.path(), &base, &[], &[]).unwrap();
        }
        assert!(complete.exists());
        assert_eq!(list_recovery_snapshots(dir.path()).unwrap().len(), 5);
    }

    #[test]
    fn repeated_partial_snapshot_reuses_the_first_copy() {
        let recovery = tempfile::tempdir().unwrap();
        let mut base = sample_base();
        base.page_order = vec!["z".into(), "a".into()];
        let first = write_recovery_snapshot(recovery.path(), &base, &[], &[]).unwrap();
        base.updated_hlc.wall_ms += 1;
        let again = write_recovery_snapshot(recovery.path(), &base, &[], &[]).unwrap();
        assert_eq!(again, first);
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
