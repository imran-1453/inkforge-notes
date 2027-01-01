//! Clean-room `.lnote` (`packageV2`) container packager with copy-on-write generation-stamped
//! atomic multi-file commits (`T-024`, `docs/specs/05_document_format_storage_and_undo.md`).

pub mod sealed;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::atomic_io;
use crate::basenote::{basenote_filename, page_filename, parse_page_filename, BaseNoteMeta};
use crate::chunk_store;
use crate::error::DocError;
use crate::format::{detect_format as detect_on_disk_format, OnDiskFormat};
use crate::manifest::{
    is_safe_id, is_valid_sha256_hex, required_min_reader_for_raw_chunk,
    validate_raw_inkb_stroke_chunk, LnoteManifest, PageId, Sha256Hex, CURRENT_FORMAT_VERSION,
    FORMAT_ID, MAX_READABLE_FORMAT_VERSION, MIN_WRITER_READER_VERSION,
};
use crate::page::{PackageHealthReport, PageRecord};
use crate::path_guard;

/// Deterministic crash-injection points inside
/// [`LnotePackager::save_dirty_pages_with_crash_point`] for testing crash-consistency
/// across every boundary of the copy-on-write generation swap protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveCrashPoint {
    /// Abort immediately after writing new immutable chunks in `chunks/`.
    AfterChunks,
    /// Abort immediately after writing dirty `pages/p{id}.v{new_gen}.lpage` files.
    AfterPages,
    /// Abort immediately after writing `basenote.v{new_gen}.json`.
    AfterBaseNote,
    /// Abort immediately after atomically swapping `manifest.lnm`, BEFORE old-generation cleanup.
    AfterManifestSwap,
}

/// Stateless orchestrator for reading, atomically saving, verifying, garbage-collecting,
/// and exporting/importing `.lnote` `packageV2` document containers.
#[derive(Debug)]
pub struct LnotePackager;

pub(crate) const HEADER: &str = "note.inkd";

pub(crate) fn require_plain_base(base: &BaseNoteMeta) -> Result<(), DocError> {
    if base.is_locked || base.vault_header_chunk.is_some() {
        return Err(DocError::CryptoAuthFailed);
    }
    Ok(())
}

pub(crate) fn reject_vault_header(root: &Path) -> Result<(), DocError> {
    if path_guard::metadata_without_links(&root.join(HEADER))?.is_some() {
        return Err(DocError::CryptoAuthFailed);
    }
    Ok(())
}

pub(crate) fn require_plain(root: &Path) -> Result<(), DocError> {
    match LnotePackager::open_manifest(root) {
        Ok(m) if m.encrypted_vault => Err(DocError::CryptoAuthFailed),
        Ok(_) | Err(DocError::MissingManifest) => Ok(()),
        // Recovery can use the page generations even when the manifest is unreadable.
        Err(DocError::MalformedManifest(_)) => reject_vault_header(root),
        Err(e) => Err(e),
    }
}

impl LnotePackager {
    /// Detects the on-disk container format of `path` (`PackageV2`, `ZipEnvelope`,
    /// `NotDownloaded` `.icloud` placeholder, or `MissingOrInvalid`).
    #[must_use]
    pub fn detect_format(path: &Path) -> OnDiskFormat {
        detect_on_disk_format(path)
    }

    /// Creates a fresh generation-1 `.lnote` `packageV2` container at `package_dir`.
    ///
    /// Creates `chunks/`, `pdfs/`, `pages/`, and `audio/` subdirectories, writes
    /// `pages/p{id}.v1.lpage`, `basenote.v1.json`, and atomically commits `manifest.lnm`
    /// with `active_generation: Some(1)`.
    pub fn create_empty(
        package_dir: &Path,
        base: &BaseNoteMeta,
        first_page: &PageRecord,
    ) -> Result<LnoteManifest, DocError> {
        Self::create_with_pages(package_dir, base, std::slice::from_ref(first_page))
    }

    /// Creates a fresh generation-1 `.lnote` `packageV2` container at `package_dir` with one or
    /// more initial pages (for example, an imported multi-page PDF note).
    ///
    /// Any PDF blobs referenced by `pages` must already be present in `pdfs/<sha256>.pdf` before
    /// calling this method so `manifest.lnm` records the accurate `pdfCount`.
    pub fn create_with_pages(
        package_dir: &Path,
        base: &BaseNoteMeta,
        pages: &[PageRecord],
    ) -> Result<LnoteManifest, DocError> {
        require_plain(package_dir)?;
        require_plain_base(base)?;
        if package_dir.join("manifest.lnm").exists() {
            return Err(DocError::Io(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "manifest.lnm already exists",
            )));
        }
        if pages.is_empty() {
            return Err(DocError::MalformedBaseNote(
                "create_with_pages requires at least one page".to_owned(),
            ));
        }

        let mut locked_pages = Vec::with_capacity(pages.len());
        let mut seen_ids = BTreeSet::new();
        let mut total_strokes = 0u64;
        for page in pages {
            page.validate()?;
            if !seen_ids.insert(page.id.clone()) {
                return Err(DocError::MalformedBaseNote(format!(
                    "duplicate page id '{}'",
                    page.id
                )));
            }
            let mut locked = page.clone();
            locked.stroke_count_before_saving = locked.total_stroke_count();
            total_strokes =
                total_strokes.saturating_add(u64::from(locked.stroke_count_before_saving));
            locked_pages.push(locked);
        }

        let mut updated_base = base.clone();
        for page in &locked_pages {
            if !updated_base.page_order.iter().any(|id| id == &page.id) {
                updated_base.page_order.push(page.id.clone());
            }
        }
        updated_base
            .page_generations
            .retain(|id, _| updated_base.page_order.iter().any(|p| p == id));
        for page in &locked_pages {
            updated_base.page_generations.insert(page.id.clone(), 1);
        }
        updated_base.stroke_count_before_saving = total_strokes;
        updated_base.validate()?;

        let mut serialized_pages = Vec::with_capacity(locked_pages.len());
        let mut required_bytes = 4096u64;
        for page in &locked_pages {
            let bytes = serde_json::to_vec(page)
                .map_err(|err| DocError::MalformedPage(page.id.clone(), err.to_string()))?;
            required_bytes = required_bytes.saturating_add(bytes.len() as u64);
            serialized_pages.push((page, bytes));
        }
        let basenote_bytes = serde_json::to_vec(&updated_base)
            .map_err(|err| DocError::MalformedBaseNote(err.to_string()))?;
        required_bytes = required_bytes.saturating_add(basenote_bytes.len() as u64);
        atomic_io::ensure_disk_space(package_dir, required_bytes)?;

        ensure_package_dirs(package_dir)?;

        for (page, page_bytes) in &serialized_pages {
            let page_path = package_dir
                .join("pages")
                .join(page_filename(&page.id, Some(1)));
            atomic_io::write_atomic(&page_path, page_bytes)?;
        }

        let basenote_path = package_dir.join(basenote_filename(Some(1)));
        atomic_io::write_atomic(&basenote_path, &basenote_bytes)?;

        let manifest = build_manifest(
            package_dir,
            &updated_base,
            &basenote_bytes,
            Some(1),
            None,
            MIN_WRITER_READER_VERSION,
        )?;
        let manifest_bytes = serde_json::to_vec(&manifest)
            .map_err(|err| DocError::MalformedManifest(err.to_string()))?;
        atomic_io::write_atomic(&package_dir.join("manifest.lnm"), &manifest_bytes)?;

        Ok(manifest)
    }

    /// Reads `manifest.lnm` and enforces the forward-compatibility `minReader` gate against
    /// `max_supported` FIRST.
    pub fn open_manifest_with_max_reader(
        package_dir: &Path,
        max_supported: u32,
    ) -> Result<LnoteManifest, DocError> {
        // Every read and write of a package starts here, so links are refused here.
        path_guard::check_package_dirs(package_dir)?;
        let Some(raw) = path_guard::read_file(&package_dir.join("manifest.lnm"))? else {
            return Err(
                if path_guard::metadata_without_links(&package_dir.join(HEADER))?.is_some() {
                    DocError::CorruptPackage
                } else {
                    DocError::MissingManifest
                },
            );
        };
        let manifest = Self::parse_manifest(&raw, max_supported)?;
        let wrapped = path_guard::metadata_without_links(&package_dir.join(HEADER))?.is_some();
        if manifest.encrypted_vault != wrapped
            || (wrapped && manifest.min_reader < crate::VAULT_READER)
        {
            return Err(DocError::CorruptPackage);
        }
        Ok(manifest)
    }

    pub(crate) fn parse_manifest(
        raw: &[u8],
        max_supported: u32,
    ) -> Result<LnoteManifest, DocError> {
        // Check `minReader` on the raw JSON object BEFORE strict struct deserialization so
        // future format versions that add/rename fields still fail cleanly with `UnsupportedFormat`.
        let value: serde_json::Value = serde_json::from_slice(raw)
            .map_err(|err| DocError::MalformedManifest(err.to_string()))?;
        if let Some(min_reader_raw) = value.get("minReader").and_then(serde_json::Value::as_u64) {
            let required_reader = u32::try_from(min_reader_raw).unwrap_or(u32::MAX);
            if required_reader > max_supported {
                return Err(DocError::UnsupportedFormat {
                    required_reader,
                    max_supported,
                });
            }
        }

        let manifest: LnoteManifest = serde_json::from_value(value)
            .map_err(|err| DocError::MalformedManifest(err.to_string()))?;
        manifest.validate_reader_gate_with_max(max_supported)?;
        Ok(manifest)
    }

    /// Reads `manifest.lnm` and enforces the forward-compatibility `minReader` gate FIRST.
    pub fn open_manifest(package_dir: &Path) -> Result<LnoteManifest, DocError> {
        Self::open_manifest_with_max_reader(package_dir, MAX_READABLE_FORMAT_VERSION)
    }

    /// Opens `manifest.lnm` (enforcing `minReader` first) and loads the active generation's
    /// `basenote.v{gen}.json` (or legacy `basenote.json` when `active_generation == None`).
    ///
    /// When `manifest.schema_checksum` is `Some(...)`, verifies the on-disk basenote bytes and
    /// ordered `page_order` against that SHA-256 digest before returning.
    pub fn open_basenote(package_dir: &Path) -> Result<BaseNoteMeta, DocError> {
        let manifest = Self::open_manifest(package_dir)?;
        if manifest.encrypted_vault {
            return Err(DocError::CryptoAuthFailed);
        }
        read_basenote_for_generation(
            package_dir,
            manifest.active_generation,
            manifest.schema_checksum.as_deref(),
        )
    }

    /// Loads `page_id` from the active generation file (`pages/p{id}.v{gen}.lpage` or legacy
    /// `pages/{id}.lpage`), validating schema invariants and `stroke_count_before_saving`.
    pub fn load_page(package_dir: &Path, page_id: &str) -> Result<PageRecord, DocError> {
        let base = Self::open_basenote(package_dir)?;
        validate_page_id_safe(page_id)?;
        let generation = base.page_generations.get(page_id).copied();
        let page = read_page_raw(package_dir, page_id, generation)?;

        let actual = page.total_stroke_count();
        if page.stroke_count_before_saving != actual {
            return Err(DocError::StrokeCountMismatch {
                page_id: page.id,
                expected: page.stroke_count_before_saving,
                actual,
            });
        }
        Ok(page)
    }

    /// Persists only `dirty_pages` and `new_chunks` using the copy-on-write generation-swap
    /// protocol, leaving clean pages and PDFs untouched on disk.
    pub fn save_dirty_pages(
        package_dir: &Path,
        base: &BaseNoteMeta,
        dirty_pages: &[PageRecord],
        new_chunks: &[(Sha256Hex, Vec<u8>)],
        recovery_dir: &Path,
    ) -> Result<LnoteManifest, DocError> {
        Self::save_dirty_pages_with_crash_point(
            package_dir,
            base,
            dirty_pages,
            new_chunks,
            recovery_dir,
            None,
        )
    }

    /// Same as [`Self::save_dirty_pages`], with an optional [`SaveCrashPoint`] to deterministically
    /// simulate power loss at each commit boundary.
    pub fn save_dirty_pages_with_crash_point(
        package_dir: &Path,
        base: &BaseNoteMeta,
        dirty_pages: &[PageRecord],
        new_chunks: &[(Sha256Hex, Vec<u8>)],
        recovery_dir: &Path,
        crash_at: Option<SaveCrashPoint>,
    ) -> Result<LnoteManifest, DocError> {
        let (old_gen, existing_base, existing_min_reader) = load_existing_state(package_dir)?;
        require_plain_base(base)?;
        let new_gen = old_gen
            .checked_add(1)
            .ok_or_else(|| DocError::Io(io::Error::other("generation counter overflow")))?;

        let prepared_pages = prepare_dirty_pages(dirty_pages)?;
        let updated_dirty_pages = prepared_pages.records;
        let serialized_dirty_pages = prepared_pages.serialized;

        let mut updated_base =
            build_updated_basenote(base, existing_base.as_ref(), &updated_dirty_pages, new_gen);
        updated_base.validate()?;

        let recovery =
            |base: &BaseNoteMeta, reason: String, floor| -> Result<LnoteManifest, DocError> {
                let snapshot = crate::recovery::write_package_snapshot(
                    package_dir,
                    recovery_dir,
                    base,
                    &updated_dirty_pages,
                    new_chunks,
                    floor,
                )?;
                Err(DocError::PostSaveVerificationFailed {
                    recovery_path: snapshot.display().to_string(),
                    reason,
                })
            };
        let committed = existing_base
            .as_ref()
            .filter(|_| existing_min_reader.is_some());
        let (required_min_reader, total) = match validate_save(
            package_dir,
            existing_min_reader,
            committed,
            &updated_base,
            &updated_dirty_pages,
            new_chunks,
        ) {
            Ok(result) => result,
            Err(err @ DocError::MissingChunk(_)) => {
                return recovery(
                    &updated_base,
                    err.to_string(),
                    existing_min_reader.unwrap_or(MIN_WRITER_READER_VERSION),
                );
            }
            Err(err) => return Err(err),
        };
        updated_base.stroke_count_before_saving = total;

        let basenote_bytes = serde_json::to_vec(&updated_base)
            .map_err(|err| DocError::MalformedBaseNote(err.to_string()))?;

        let required_bytes =
            estimate_save_bytes(new_chunks, &serialized_dirty_pages, &basenote_bytes);
        atomic_io::ensure_disk_space(package_dir, required_bytes)?;
        ensure_package_dirs(package_dir)?;

        // Step 2..5: Write chunks -> dirty pages -> basenote -> atomic manifest swap.
        let manifest = write_generation_and_swap_manifest(
            package_dir,
            &updated_base,
            &basenote_bytes,
            &serialized_dirty_pages,
            new_chunks,
            GenerationWriteOptions {
                new_gen,
                required_min_reader,
                crash_at,
            },
        )?;

        // Retain the previous generation until the saved pages have reopened. Without a previous
        // manifest nothing vouches for the other pages, so they are checked as well.
        let read_back =
            read_back_verify(package_dir, &manifest, &updated_base, &updated_dirty_pages).and_then(
                |()| match committed {
                    Some(_) => Ok(()),
                    None => verify_pages(package_dir, &updated_base, None),
                },
            );
        if let Err(reason) = read_back {
            return recovery(&updated_base, reason, manifest.min_reader);
        }
        cleanup_old_generations(package_dir, &updated_base, new_gen)?;

        Ok(manifest)
    }

    /// Fast partial metadata save (`< 5 ms`): writes ONLY `basenote.v{new_gen}.json` and
    /// atomically swaps `manifest.lnm`, never touching `pages/*.lpage` or `pdfs/*.pdf`.
    pub fn save_basenote_only(
        package_dir: &Path,
        base: &BaseNoteMeta,
    ) -> Result<LnoteManifest, DocError> {
        let existing_manifest = Self::open_manifest(package_dir)?;
        if existing_manifest.encrypted_vault {
            return Err(DocError::CryptoAuthFailed);
        }
        require_plain_base(base)?;
        let existing_base = read_basenote_for_generation(
            package_dir,
            existing_manifest.active_generation,
            existing_manifest.schema_checksum.as_deref(),
        )?;

        let old_gen = existing_manifest.active_generation.unwrap_or(0);
        let new_gen = old_gen
            .checked_add(1)
            .ok_or_else(|| DocError::Io(io::Error::other("generation counter overflow")))?;

        let mut updated_base = base.clone();
        updated_base.stroke_count_before_saving = existing_base.stroke_count_before_saving;
        // On-disk `existing_base.page_generations` is authoritative for clean pages so a stale
        // in-memory `BaseNoteMeta` snapshot cannot regress live page pointers.
        let mut merged_gens: BTreeMap<PageId, u64> = BTreeMap::new();
        for page_id in &updated_base.page_order {
            if let Some(&gen_num) = existing_base
                .page_generations
                .get(page_id)
                .or_else(|| updated_base.page_generations.get(page_id))
            {
                merged_gens.insert(page_id.clone(), gen_num);
            }
        }
        updated_base.page_generations = merged_gens;
        updated_base.validate()?;

        let basenote_bytes = serde_json::to_vec(&updated_base)
            .map_err(|err| DocError::MalformedBaseNote(err.to_string()))?;

        let required_bytes = (basenote_bytes.len() as u64).saturating_add(4096);
        atomic_io::ensure_disk_space(package_dir, required_bytes)?;

        let basenote_target = package_dir.join(basenote_filename(Some(new_gen)));
        atomic_io::write_atomic(&basenote_target, &basenote_bytes)?;

        let manifest = build_manifest(
            package_dir,
            &updated_base,
            &basenote_bytes,
            Some(new_gen),
            Some((existing_manifest.pdf_count, existing_manifest.audio_count)),
            existing_manifest.min_reader.max(MIN_WRITER_READER_VERSION),
        )?;
        let manifest_bytes = serde_json::to_vec(&manifest)
            .map_err(|err| DocError::MalformedManifest(err.to_string()))?;
        atomic_io::write_atomic(&package_dir.join("manifest.lnm"), &manifest_bytes)?;

        cleanup_old_basenotes_only(package_dir, new_gen)?;
        Ok(manifest)
    }

    /// Deduplicates `pdf_bytes` by SHA-256 into `pdfs/<sha256>.pdf` with 0-byte growth on duplicates.
    pub fn put_pdf_dedup(package_dir: &Path, pdf_bytes: &[u8]) -> Result<Sha256Hex, DocError> {
        chunk_store::put_pdf_dedup(package_dir, pdf_bytes)
    }

    /// Streams a local PDF file into `pdfs/<sha256>.pdf`, enforcing size, header, symlink, and
    /// SHA-256 deduplication checks without reading the whole PDF into memory.
    pub fn put_pdf_from_file_dedup(
        package_dir: &Path,
        source_path: &Path,
    ) -> Result<Sha256Hex, DocError> {
        chunk_store::put_pdf_from_file_dedup(package_dir, source_path)
    }

    /// Verifies `pdfs/<pdf_hash>.pdf` exists without links and matches its SHA-256 digest.
    pub fn verify_pdf_file(
        package_dir: &Path,
        pdf_hash: &str,
    ) -> Result<std::path::PathBuf, DocError> {
        chunk_store::verify_pdf_file(package_dir, pdf_hash)
    }

    /// Collects all chunk and PDF hashes referenced by the active `basenote` and all pages in
    /// `page_order`, then deletes unreferenced blobs from `chunks/` and `pdfs/`.
    pub fn gc_unreferenced_blobs(package_dir: &Path) -> Result<usize, DocError> {
        let base = Self::open_basenote(package_dir)?;
        let mut referenced_chunks = BTreeSet::new();
        let mut referenced_pdfs = BTreeSet::new();

        if let Some(ref vault_hash) = base.vault_header_chunk {
            referenced_chunks.insert(vault_hash.clone());
        }

        for page_id in &base.page_order {
            let page = Self::load_page(package_dir, page_id)?;
            collect_page_blob_refs(&page, &mut referenced_chunks, &mut referenced_pdfs);
        }

        chunk_store::gc_unreferenced_blobs(package_dir, &referenced_chunks, &referenced_pdfs)
    }

    /// Verifies container integrity across `manifest.lnm`, active `basenote`, every page in
    /// `page_order`, `stroke_count_before_saving`, referenced chunks (with optional full
    /// Zstd + SHA-256 verification), referenced PDFs, and orphan chunks.
    pub fn verify_health(
        package_dir: &Path,
        verify_chunk_hashes: bool,
    ) -> Result<PackageHealthReport, DocError> {
        let _manifest = Self::open_manifest(package_dir)?;
        let base = Self::open_basenote(package_dir)?;

        let mut missing_pages = Vec::new();
        let mut missing_chunks_set = BTreeSet::new();
        let mut missing_pdfs_set = BTreeSet::new();
        let mut stroke_count_mismatches = Vec::new();
        let mut referenced_chunks = BTreeSet::new();

        if let Some(ref vault_hash) = base.vault_header_chunk {
            referenced_chunks.insert(vault_hash.clone());
            verify_chunk_ref(
                package_dir,
                vault_hash,
                verify_chunk_hashes,
                &mut missing_chunks_set,
            )?;
        }

        for page_id in &base.page_order {
            verify_page_health(
                package_dir,
                &base,
                page_id,
                verify_chunk_hashes,
                &mut missing_pages,
                &mut missing_chunks_set,
                &mut missing_pdfs_set,
                &mut stroke_count_mismatches,
                &mut referenced_chunks,
            )?;
        }

        let orphan_chunks = collect_orphan_chunks(package_dir, &referenced_chunks)?;
        let missing_chunks: Vec<Sha256Hex> = missing_chunks_set.into_iter().collect();
        let missing_pdfs: Vec<Sha256Hex> = missing_pdfs_set.into_iter().collect();

        let healthy = missing_pages.is_empty()
            && missing_chunks.is_empty()
            && missing_pdfs.is_empty()
            && stroke_count_mismatches.is_empty();

        Ok(PackageHealthReport {
            healthy,
            missing_pages,
            missing_chunks,
            missing_pdfs,
            stroke_count_mismatches,
            orphan_chunks,
        })
    }

    /// Exports `package_dir` into a single-file stored-ZIP envelope at `out_zip_path`.
    pub fn export_zip_envelope(package_dir: &Path, out_zip_path: &Path) -> Result<u64, DocError> {
        crate::zip_envelope::export_zip_envelope(package_dir, out_zip_path)
    }

    /// Imports a single-file `.lnotezip` envelope from `zip_path` into `dest_package_dir`,
    /// enforcing zip-slip, zip-bomb, CRC-32, and `minReader` checks.
    pub fn import_zip_envelope(
        zip_path: &Path,
        dest_package_dir: &Path,
    ) -> Result<LnoteManifest, DocError> {
        crate::zip_envelope::import_zip_envelope(zip_path, dest_package_dir)
    }
}

fn ensure_package_dirs(package_dir: &Path) -> Result<(), DocError> {
    fs::create_dir_all(package_dir.join("chunks"))?;
    fs::create_dir_all(package_dir.join("pdfs"))?;
    fs::create_dir_all(package_dir.join("pages"))?;
    fs::create_dir_all(package_dir.join("audio"))?;
    Ok(())
}

#[derive(Clone, Copy)]
struct GenerationWriteOptions {
    new_gen: u64,
    required_min_reader: u32,
    crash_at: Option<SaveCrashPoint>,
}

fn write_generation_and_swap_manifest(
    package_dir: &Path,
    updated_base: &BaseNoteMeta,
    basenote_bytes: &[u8],
    serialized_dirty_pages: &[(PageRecord, Vec<u8>)],
    new_chunks: &[(Sha256Hex, Vec<u8>)],
    options: GenerationWriteOptions,
) -> Result<LnoteManifest, DocError> {
    // Step 2: Immutable content-addressed chunks first.
    for (expected_hash, raw_payload) in new_chunks {
        chunk_store::put_chunk_checked(package_dir, expected_hash, raw_payload)?;
    }
    if options.crash_at == Some(SaveCrashPoint::AfterChunks) {
        return Err(DocError::Io(io::Error::other(
            "simulated crash after writing chunks",
        )));
    }

    // Step 3: Write ONLY dirty pages into new generation files (clean pages untouched).
    for (page, page_bytes) in serialized_dirty_pages {
        let target = package_dir
            .join("pages")
            .join(page_filename(&page.id, Some(options.new_gen)));
        atomic_io::write_atomic(&target, page_bytes)?;
    }
    if options.crash_at == Some(SaveCrashPoint::AfterPages) {
        return Err(DocError::Io(io::Error::other(
            "simulated crash after writing dirty pages",
        )));
    }

    // Step 4: Write new generation basenote (old basenote untouched).
    let basenote_target = package_dir.join(basenote_filename(Some(options.new_gen)));
    atomic_io::write_atomic(&basenote_target, basenote_bytes)?;
    if options.crash_at == Some(SaveCrashPoint::AfterBaseNote) {
        return Err(DocError::Io(io::Error::other(
            "simulated crash after writing basenote",
        )));
    }

    for (page, _) in serialized_dirty_pages {
        if read_page_raw(package_dir, &page.id, Some(options.new_gen))? != as_read_back(page)? {
            return Err(DocError::MalformedPage(
                page.id.clone(),
                "staged page differs".into(),
            ));
        }
    }
    // Step 5: Single atomic commit point (`manifest.lnm` swap).
    let manifest = build_manifest(
        package_dir,
        updated_base,
        basenote_bytes,
        Some(options.new_gen),
        None,
        options.required_min_reader,
    )?;
    let manifest_bytes = serde_json::to_vec(&manifest)
        .map_err(|err| DocError::MalformedManifest(err.to_string()))?;
    atomic_io::write_atomic(&package_dir.join("manifest.lnm"), &manifest_bytes)?;
    if options.crash_at == Some(SaveCrashPoint::AfterManifestSwap) {
        return Err(DocError::Io(io::Error::other(
            "simulated crash after manifest swap",
        )));
    }

    Ok(manifest)
}

#[allow(clippy::too_many_arguments)]
fn verify_page_health(
    package_dir: &Path,
    base: &BaseNoteMeta,
    page_id: &str,
    verify_chunk_hashes: bool,
    missing_pages: &mut Vec<PageId>,
    missing_chunks_set: &mut BTreeSet<Sha256Hex>,
    missing_pdfs_set: &mut BTreeSet<Sha256Hex>,
    stroke_count_mismatches: &mut Vec<(PageId, u32, u32)>,
    referenced_chunks: &mut BTreeSet<Sha256Hex>,
) -> Result<(), DocError> {
    validate_page_id_safe(page_id)?;
    let generation = base.page_generations.get(page_id).copied();
    let page = match read_page_raw(package_dir, page_id, generation) {
        Ok(p) => p,
        Err(DocError::MissingPage(_)) => {
            missing_pages.push(page_id.to_owned());
            return Ok(());
        }
        Err(err) => return Err(err),
    };

    let actual = page.total_stroke_count();
    if page.stroke_count_before_saving != actual {
        stroke_count_mismatches.push((page.id.clone(), page.stroke_count_before_saving, actual));
    }

    if let Some(ref attach_hash) = page.attachment_chunk {
        referenced_chunks.insert(attach_hash.clone());
        verify_chunk_ref(
            package_dir,
            attach_hash,
            verify_chunk_hashes,
            missing_chunks_set,
        )?;
    }

    for layer in &page.layers {
        if let Some(ref stroke_hash) = layer.stroke_chunk {
            referenced_chunks.insert(stroke_hash.clone());
            verify_chunk_ref(
                package_dir,
                stroke_hash,
                verify_chunk_hashes,
                missing_chunks_set,
            )?;
        }
    }

    if let Some(ref pdf_ptr) = page.pdf_pointer {
        let pdf_exists =
            chunk_store::pdf_path(package_dir, &pdf_ptr.pdf_hash).is_ok_and(|p| p.exists());
        if !pdf_exists {
            missing_pdfs_set.insert(pdf_ptr.pdf_hash.clone());
        }
    }

    Ok(())
}

fn load_existing_state(
    package_dir: &Path,
) -> Result<(u64, Option<BaseNoteMeta>, Option<u32>), DocError> {
    match LnotePackager::open_manifest(package_dir) {
        Ok(manifest) => {
            if manifest.encrypted_vault {
                return Err(DocError::CryptoAuthFailed);
            }
            let old_gen = manifest.active_generation.unwrap_or(0);
            let existing_min_reader = Some(manifest.min_reader);
            let existing_base = Some(read_basenote_for_generation(
                package_dir,
                manifest.active_generation,
                manifest.schema_checksum.as_deref(),
            )?);
            Ok((old_gen, existing_base, existing_min_reader))
        }
        Err(DocError::MissingManifest) => recover_generations(package_dir),
        Err(err) => Err(err),
    }
}

// Without a commit marker, never guess between competing generations or overwrite
// an existing file. Resolve legacy pages too (their generation is absent).
fn recover_generations(root: &Path) -> Result<(u64, Option<BaseNoteMeta>, Option<u32>), DocError> {
    if !root.try_exists()? {
        return Ok((0, None, None));
    }
    let mut highest = 0;
    let mut base = None;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let Some(kind) = parse_basenote_filename(&entry.file_name().to_string_lossy()) else {
            continue;
        };
        if base.is_some() {
            return Err(DocError::MalformedBaseNote(
                "ambiguous basenote generations".into(),
            ));
        }
        let generation = match kind {
            BaseNoteFileKind::Generation(n) => {
                highest = n;
                Some(n)
            }
            BaseNoteFileKind::Legacy => None,
        };
        base = Some(read_basenote_for_generation(root, generation, None)?);
    }
    let mut found = BTreeMap::new();
    if root.join("pages").try_exists()? {
        for entry in fs::read_dir(root.join("pages"))? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some((id, generation)) = parse_page_filename(name) else {
                continue;
            };
            if !entry.file_type()?.is_file()
                || page_filename(&id, generation) != name
                || found.insert(id.clone(), generation).is_some()
            {
                return Err(DocError::MalformedPage(
                    id,
                    "ambiguous page generations".into(),
                ));
            }
            highest = highest.max(generation.unwrap_or_default());
        }
    }
    if let Some(b) = &mut base {
        for (id, generation) in found {
            if !b.page_order.contains(&id)
                || b.page_generations
                    .get(&id)
                    .is_some_and(|n| Some(*n) != generation)
            {
                return Err(DocError::MalformedPage(
                    id,
                    "unresolved page generation".into(),
                ));
            }
            if let Some(n) = generation {
                b.page_generations.insert(id, n);
            }
        }
    } else if !found.is_empty() {
        return Err(DocError::MissingBaseNote);
    }
    Ok((highest, base, None))
}

/// Checks everything a save is about to commit and returns the reader version and the document
/// stroke count it needs.
///
/// `committed` is the basenote of an intact manifest. Pages that this save does not change were
/// checked when they were committed, so damage they took since then does not stop it: they keep
/// their reference and their share of the stroke count. Reading such a page still reports it.
fn validate_save(
    root: &Path,
    existing_reader: Option<u32>,
    committed: Option<&BaseNoteMeta>,
    base: &BaseNoteMeta,
    dirty: &[PageRecord],
    chunks: &[(Sha256Hex, Vec<u8>)],
) -> Result<(u32, u64), DocError> {
    let mut reader = existing_reader
        .unwrap_or_default()
        .max(MIN_WRITER_READER_VERSION);
    let mut supplied = BTreeMap::new();
    for (hash, bytes) in chunks {
        if chunk_store::sha256_hex(bytes) != *hash {
            return Err(DocError::ChunkChecksumMismatch { hash: hash.clone() });
        }
        supplied.insert(hash, bytes);
        reader = reader.max(required_min_reader_for_raw_chunk(bytes));
    }
    let check_blob = |hash: &String| -> Result<(), DocError> {
        if !supplied.contains_key(hash) {
            chunk_store::read_chunk(root, hash)?;
        }
        Ok(())
    };
    if let Some(hash) = &base.vault_header_chunk {
        check_blob(hash)?;
    }
    let by_id: BTreeMap<_, _> = dirty.iter().map(|p| (&p.id, p)).collect();
    if by_id.len() != dirty.len()
        || base.page_order.iter().collect::<BTreeSet<_>>().len() != base.page_order.len()
    {
        return Err(DocError::MalformedBaseNote("duplicate page".into()));
    }
    let mut total = 0u64;
    let mut has_unreadable = false;
    for id in &base.page_order {
        let clean;
        let page = if let Some(page) = by_id.get(id) {
            check_page_count(page)?;
            *page
        } else {
            let was_committed = committed.is_some_and(|old| old.page_order.contains(id));
            match read_counted_page(root, base, id) {
                Ok(page) if was_committed => {
                    total += u64::from(page.stroke_count_before_saving);
                    continue;
                }
                Ok(page) => clean = page,
                Err(_) if was_committed => {
                    has_unreadable = true;
                    continue;
                }
                Err(err) => return Err(err),
            }
            &clean
        };
        total += u64::from(page.stroke_count_before_saving);
        if let Some(hash) = &page.attachment_chunk {
            check_blob(hash)?;
        }
        for layer in &page.layers {
            let Some(hash) = &layer.stroke_chunk else {
                if layer.stroke_count != 0 {
                    return Err(DocError::StrokeCountMismatch {
                        page_id: id.clone(),
                        expected: layer.stroke_count,
                        actual: 0,
                    });
                }
                continue;
            };
            let disk;
            let bytes = if let Some(bytes) = supplied.get(hash) {
                *bytes
            } else {
                disk = chunk_store::read_chunk(root, hash)?;
                &disk
            };
            let malformed = |reason: String| {
                DocError::MalformedPage(
                    id.clone(),
                    format!("invalid stroke_chunk {hash}: {reason}"),
                )
            };
            reader = reader.max(validate_raw_inkb_stroke_chunk(bytes).map_err(malformed)?);
            let actual = crate::decode_strokes_inkb(bytes)
                .map_err(|e| malformed(e.to_string()))?
                .len() as u32;
            if actual != layer.stroke_count {
                return Err(DocError::StrokeCountMismatch {
                    page_id: id.clone(),
                    expected: layer.stroke_count,
                    actual,
                });
            }
        }
    }
    if let Some(old) = committed.filter(|_| has_unreadable) {
        let is_kept = |id: &String| !by_id.contains_key(id) && base.page_order.contains(id);
        total += unreadable_stroke_count(root, old, is_kept)
            // Only the caller can still know the total.
            .unwrap_or_else(|| base.stroke_count_before_saving.saturating_sub(total));
    }
    Ok((reader, total))
}

fn read_counted_page(root: &Path, base: &BaseNoteMeta, id: &str) -> Result<PageRecord, DocError> {
    let page = read_page_raw(root, id, base.page_generations.get(id).copied())?;
    check_page_count(&page)?;
    Ok(page)
}

/// Strokes on the unreadable pages of `old`: its total without the pages that can be read. `None`
/// if that includes pages that are not `is_kept`, or if the counts do not add up.
fn unreadable_stroke_count(
    root: &Path,
    old: &BaseNoteMeta,
    is_kept: impl Fn(&String) -> bool,
) -> Option<u64> {
    let mut rest = old.stroke_count_before_saving;
    for id in &old.page_order {
        match read_counted_page(root, old, id) {
            Ok(page) => rest = rest.checked_sub(u64::from(page.stroke_count_before_saving))?,
            Err(_) if is_kept(id) => {}
            Err(_) => return None,
        }
    }
    Some(rest)
}

fn check_page_count(page: &PageRecord) -> Result<(), DocError> {
    let actual = page.total_stroke_count();
    if actual != page.stroke_count_before_saving {
        return Err(DocError::StrokeCountMismatch {
            page_id: page.id.clone(),
            expected: page.stroke_count_before_saving,
            actual,
        });
    }
    Ok(())
}

fn read_basenote_for_generation(
    package_dir: &Path,
    generation: Option<u64>,
    expected_schema_checksum: Option<&str>,
) -> Result<BaseNoteMeta, DocError> {
    let file_name = basenote_filename(generation);
    let raw =
        path_guard::read_file(&package_dir.join(&file_name))?.ok_or(DocError::MissingBaseNote)?;
    if raw.starts_with(b"INKE") {
        return Err(DocError::CorruptPackage);
    }
    let base: BaseNoteMeta =
        serde_json::from_slice(&raw).map_err(|err| DocError::MalformedBaseNote(err.to_string()))?;
    base.validate()?;
    if require_plain_base(&base).is_err() {
        return Err(DocError::CorruptPackage);
    }
    if let Some(expected) = expected_schema_checksum {
        let actual = compute_schema_checksum(&raw, &base.page_order);
        if actual != expected {
            return Err(DocError::MalformedBaseNote(format!(
                "schemaChecksum mismatch: expected {expected}, computed {actual}"
            )));
        }
    }
    Ok(base)
}

pub(crate) fn read_page_raw(
    package_dir: &Path,
    page_id: &str,
    generation: Option<u64>,
) -> Result<PageRecord, DocError> {
    let file_name = page_filename(page_id, generation);
    let raw = path_guard::read_file(&package_dir.join("pages").join(&file_name))?
        .ok_or_else(|| DocError::MissingPage(page_id.to_owned()))?;
    if raw.starts_with(b"INKE") {
        return Err(DocError::CorruptPackage);
    }
    let page: PageRecord = serde_json::from_slice(&raw)
        .map_err(|err| DocError::MalformedPage(page_id.to_owned(), err.to_string()))?;
    page.validate()?;
    if page.id != page_id {
        return Err(DocError::MalformedPage(
            page_id.to_owned(),
            format!("page id mismatch inside file: found {}", page.id),
        ));
    }
    Ok(page)
}

/// `page` as it comes back from its file. JSON may change the last digit of a decimal, as in the
/// line spacing of a paper template, so comparing with `page` itself would refuse a good save.
fn as_read_back(page: &PageRecord) -> Result<PageRecord, DocError> {
    serde_json::to_vec(page)
        .and_then(|bytes| serde_json::from_slice(&bytes))
        .map_err(|err| DocError::MalformedPage(page.id.clone(), err.to_string()))
}

fn validate_page_id_safe(page_id: &str) -> Result<(), DocError> {
    if !is_safe_id(page_id) {
        return Err(DocError::MalformedPage(
            page_id.to_owned(),
            "page_id contains invalid path characters".to_owned(),
        ));
    }
    Ok(())
}

struct PreparedDirtyPages {
    records: Vec<PageRecord>,
    serialized: Vec<(PageRecord, Vec<u8>)>,
}

fn prepare_dirty_pages(dirty_pages: &[PageRecord]) -> Result<PreparedDirtyPages, DocError> {
    let mut records = Vec::with_capacity(dirty_pages.len());
    let mut serialized = Vec::with_capacity(dirty_pages.len());
    for page in dirty_pages {
        page.validate()?;
        check_page_count(page)?;
        let locked = page.clone();
        let bytes = serde_json::to_vec(&locked)
            .map_err(|err| DocError::MalformedPage(locked.id.clone(), err.to_string()))?;
        records.push(locked.clone());
        serialized.push((locked, bytes));
    }
    Ok(PreparedDirtyPages {
        records,
        serialized,
    })
}

fn build_updated_basenote(
    base: &BaseNoteMeta,
    existing_base: Option<&BaseNoteMeta>,
    updated_dirty_pages: &[PageRecord],
    new_gen: u64,
) -> BaseNoteMeta {
    let mut updated = base.clone();

    for page in updated_dirty_pages {
        if !updated.page_order.iter().any(|id| id == &page.id) {
            updated.page_order.push(page.id.clone());
        }
    }

    // On-disk `existing_base.page_generations` is authoritative for clean pages so a stale
    // in-memory `BaseNoteMeta` snapshot cannot point to a cleaned-up generation or delete live
    // clean page files during `cleanup_old_generations`.
    let mut merged_gens: BTreeMap<PageId, u64> = BTreeMap::new();
    for page_id in &updated.page_order {
        if let Some(&gen_num) = existing_base
            .and_then(|eb| eb.page_generations.get(page_id))
            .or_else(|| updated.page_generations.get(page_id))
        {
            merged_gens.insert(page_id.clone(), gen_num);
        }
    }
    for page in updated_dirty_pages {
        merged_gens.insert(page.id.clone(), new_gen);
    }
    updated.page_generations = merged_gens;

    updated
}

fn estimate_save_bytes(
    new_chunks: &[(Sha256Hex, Vec<u8>)],
    serialized_dirty_pages: &[(PageRecord, Vec<u8>)],
    basenote_bytes: &[u8],
) -> u64 {
    let chunks_total = new_chunks.iter().fold(0u64, |acc, (_, payload)| {
        acc.saturating_add(payload.len() as u64)
    });
    let pages_total = serialized_dirty_pages.iter().fold(0u64, |acc, (_, bytes)| {
        acc.saturating_add(bytes.len() as u64)
    });
    chunks_total
        .saturating_add(pages_total)
        .saturating_add(basenote_bytes.len() as u64)
        .saturating_add(4096)
}

fn build_manifest(
    package_dir: &Path,
    base: &BaseNoteMeta,
    basenote_bytes: &[u8],
    active_generation: Option<u64>,
    cached_counts: Option<(u32, u32)>,
    required_min_reader: u32,
) -> Result<LnoteManifest, DocError> {
    let (pdf_count, audio_count) = match cached_counts {
        Some(counts) => counts,
        None => (
            count_files_in_dir(&package_dir.join("pdfs"), Some(".pdf"))?,
            count_files_in_dir(&package_dir.join("audio"), None)?,
        ),
    };

    Ok(LnoteManifest {
        format: FORMAT_ID.to_owned(),
        format_version: CURRENT_FORMAT_VERSION,
        min_reader: required_min_reader.max(MIN_WRITER_READER_VERSION),
        writer_version: format!("inkforge-{}", env!("CARGO_PKG_VERSION")),
        document_id: base.document_id.clone(),
        written_at: utc_now_iso8601(),
        page_count: u32::try_from(base.page_order.len()).unwrap_or(u32::MAX),
        pdf_count,
        audio_count,
        encrypted_vault: base.is_locked || base.vault_header_chunk.is_some(),
        schema_checksum: Some(compute_schema_checksum(basenote_bytes, &base.page_order)),
        active_generation,
    })
}

fn compute_schema_checksum(basenote_bytes: &[u8], page_order: &[PageId]) -> Sha256Hex {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut hasher = Sha256::new();
    hasher.update(basenote_bytes);
    hasher.update(b"\n");
    for page_id in page_order {
        hasher.update(page_id.as_bytes());
        hasher.update(b"\n");
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

fn count_files_in_dir(dir: &Path, required_suffix: Option<&str>) -> Result<u32, DocError> {
    if !dir.exists() {
        return Ok(0);
    }
    let mut count = 0u32;
    for entry_res in fs::read_dir(dir)? {
        let entry = entry_res?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
            continue;
        };
        if atomic_io::is_temp_file_name(&name) {
            continue;
        }
        if let Some(suffix) = required_suffix {
            if !name.ends_with(suffix) {
                continue;
            }
        }
        count = count.saturating_add(1);
    }
    Ok(count)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BaseNoteFileKind {
    Legacy,
    Generation(u64),
}

fn parse_basenote_filename(file_name: &str) -> Option<BaseNoteFileKind> {
    if file_name == "basenote.json" {
        return Some(BaseNoteFileKind::Legacy);
    }
    let inner = file_name
        .strip_prefix("basenote.v")?
        .strip_suffix(".json")?;
    if inner.is_empty() || !inner.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let generation = inner.parse::<u64>().ok()?;
    Some(BaseNoteFileKind::Generation(generation))
}

/// Deletes the basenotes of other generations: only regular files with the exact name the
/// packager gives them.
fn cleanup_old_basenotes_only(package_dir: &Path, active_gen: u64) -> Result<(), DocError> {
    path_guard::metadata_without_links(package_dir)?;
    let mut removed_any = false;
    for entry_res in fs::read_dir(package_dir)? {
        let entry = entry_res?;
        if !path_guard::is_plain_file(&entry)? {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
            continue;
        };
        if let Some(kind) = parse_basenote_filename(&name) {
            let generation = match kind {
                BaseNoteFileKind::Generation(n) => Some(n),
                BaseNoteFileKind::Legacy => None,
            };
            if generation != Some(active_gen) && basenote_filename(generation) == name {
                fs::remove_file(entry.path())?;
                removed_any = true;
            }
        }
    }
    if removed_any {
        atomic_io::sync_dir(package_dir)?;
    }
    Ok(())
}

fn cleanup_old_generations(
    package_dir: &Path,
    active_base: &BaseNoteMeta,
    active_gen: u64,
) -> Result<(), DocError> {
    cleanup_old_basenotes_only(package_dir, active_gen)?;

    path_guard::check_package_dir(package_dir, "pages")?;
    let pages_dir = package_dir.join("pages");
    if !pages_dir.exists() {
        return Ok(());
    }

    let active_order: BTreeSet<&str> = active_base.page_order.iter().map(String::as_str).collect();
    let mut removed_any = false;

    for entry_res in fs::read_dir(&pages_dir)? {
        let entry = entry_res?;
        if !path_guard::is_plain_file(&entry)? {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
            continue;
        };
        if let Some((page_id, file_gen)) = parse_page_filename(&name) {
            let is_active_page = active_order.contains(page_id.as_str());
            let expected_gen = active_base.page_generations.get(&page_id).copied();
            let is_ours = page_filename(&page_id, file_gen) == name;
            if is_ours && (!is_active_page || file_gen != expected_gen) {
                fs::remove_file(entry.path())?;
                removed_any = true;
            }
        }
    }

    if removed_any {
        atomic_io::sync_dir(&pages_dir)?;
    }
    Ok(())
}

fn read_back_verify(
    package_dir: &Path,
    expected_manifest: &LnoteManifest,
    expected_base: &BaseNoteMeta,
    dirty_pages: &[PageRecord],
) -> Result<(), String> {
    let rb_manifest = LnotePackager::open_manifest(package_dir)
        .map_err(|err| format!("manifest read-back failed: {err}"))?;
    if rb_manifest.active_generation != expected_manifest.active_generation {
        return Err(format!(
            "manifest active_generation mismatch: expected {:?}, found {:?}",
            expected_manifest.active_generation, rb_manifest.active_generation
        ));
    }
    if rb_manifest.min_reader != expected_manifest.min_reader {
        return Err(format!(
            "manifest min_reader mismatch: expected {}, found {}",
            expected_manifest.min_reader, rb_manifest.min_reader
        ));
    }
    if rb_manifest.schema_checksum != expected_manifest.schema_checksum {
        return Err("manifest schema_checksum mismatch after read-back".to_owned());
    }

    let rb_base = LnotePackager::open_basenote(package_dir)
        .map_err(|err| format!("basenote read-back failed: {err}"))?;
    if rb_base.document_id != expected_base.document_id
        || rb_base.page_order != expected_base.page_order
    {
        return Err("basenote document_id or page_order mismatch after read-back".to_owned());
    }

    if let Some(ref vault_hash) = rb_base.vault_header_chunk {
        verify_chunk_present(package_dir, vault_hash)?;
    }

    verify_pages(package_dir, &rb_base, Some(dirty_pages))
}

/// Reopens `dirty_pages` and compares them, or reopens every page if there is no such list.
fn verify_pages(
    package_dir: &Path,
    base: &BaseNoteMeta,
    dirty_pages: Option<&[PageRecord]>,
) -> Result<(), String> {
    let dirty: Option<BTreeMap<_, _>> =
        dirty_pages.map(|pages| pages.iter().map(|p| (&p.id, p)).collect());
    let mut total = 0;
    for id in &base.page_order {
        let expected = match &dirty {
            Some(dirty) => match dirty.get(id) {
                Some(page) => Some(*page),
                None => continue,
            },
            None => None,
        };
        let page = read_counted_page(package_dir, base, id).map_err(|e| e.to_string())?;
        if let Some(expected) = expected {
            if as_read_back(expected).map_err(|e| e.to_string())? != page {
                return Err(format!("dirty page {id} differs on disk"));
            }
        }
        total += u64::from(page.stroke_count_before_saving);
        for hash in page
            .attachment_chunk
            .iter()
            .chain(page.layers.iter().filter_map(|l| l.stroke_chunk.as_ref()))
        {
            verify_chunk_present(package_dir, hash)?;
        }
    }
    if dirty.is_none() && total != base.stroke_count_before_saving {
        return Err("document count mismatch".into());
    }
    Ok(())
}

fn verify_chunk_present(package_dir: &Path, hash: &str) -> Result<(), String> {
    let path = chunk_store::chunk_path(package_dir, hash)
        .map_err(|err| format!("invalid chunk hash {hash}: {err}"))?;
    if !path.exists() {
        return Err(format!("referenced chunk {hash} missing on disk"));
    }
    Ok(())
}

fn verify_chunk_ref(
    package_dir: &Path,
    hash: &str,
    verify_chunk_hashes: bool,
    missing_chunks: &mut BTreeSet<Sha256Hex>,
) -> Result<(), DocError> {
    if !is_valid_sha256_hex(hash) {
        missing_chunks.insert(hash.to_owned());
        return Ok(());
    }
    let path = chunk_store::chunk_path(package_dir, hash)?;
    if !path.exists() {
        missing_chunks.insert(hash.to_owned());
        return Ok(());
    }
    if verify_chunk_hashes {
        let _ = chunk_store::read_chunk(package_dir, hash)?;
    }
    Ok(())
}

pub(crate) fn collect_page_blob_refs(
    page: &PageRecord,
    referenced_chunks: &mut BTreeSet<Sha256Hex>,
    referenced_pdfs: &mut BTreeSet<Sha256Hex>,
) {
    if let Some(ref attach_hash) = page.attachment_chunk {
        referenced_chunks.insert(attach_hash.clone());
    }
    if let Some(ref pdf_ptr) = page.pdf_pointer {
        referenced_pdfs.insert(pdf_ptr.pdf_hash.clone());
    }
    for layer in &page.layers {
        if let Some(ref stroke_hash) = layer.stroke_chunk {
            referenced_chunks.insert(stroke_hash.clone());
        }
    }
}

fn collect_orphan_chunks(
    package_dir: &Path,
    referenced_chunks: &BTreeSet<Sha256Hex>,
) -> Result<Vec<Sha256Hex>, DocError> {
    let chunks_dir = package_dir.join("chunks");
    if !chunks_dir.exists() {
        return Ok(Vec::new());
    }
    let mut orphans = BTreeSet::new();
    for entry_res in fs::read_dir(&chunks_dir)? {
        let entry = entry_res?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
            continue;
        };
        if atomic_io::is_temp_file_name(&name) {
            continue;
        }
        if let Some(stem) = name.strip_suffix(".zst") {
            if !referenced_chunks.contains(stem) {
                orphans.insert(stem.to_owned());
            }
        }
    }
    Ok(orphans.into_iter().collect())
}

/// Formats the current UTC wall-clock time as ISO-8601 (`YYYY-MM-DDTHH:MM:SSZ`) without
/// requiring any external datetime crate.
fn utc_now_iso8601() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format_unix_secs_iso8601(secs)
}

fn format_unix_secs_iso8601(unix_secs: u64) -> String {
    let days = i64::try_from(unix_secs / 86_400).unwrap_or(0);
    let secs_of_day = unix_secs % 86_400;
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    // Howard Hinnant's `civil_from_days` algorithm (exact Gregorian calendar conversion).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_unix_secs_iso8601_matches_known_timestamps() {
        assert_eq!(format_unix_secs_iso8601(0), "1970-01-01T00:00:00Z");
        assert_eq!(
            format_unix_secs_iso8601(1_796_475_600),
            "2026-12-05T13:00:00Z"
        );
    }

    #[test]
    fn parse_basenote_filename_recognizes_legacy_and_versioned_names() {
        assert_eq!(
            parse_basenote_filename("basenote.json"),
            Some(BaseNoteFileKind::Legacy)
        );
        assert_eq!(
            parse_basenote_filename("basenote.v1.json"),
            Some(BaseNoteFileKind::Generation(1))
        );
        assert_eq!(
            parse_basenote_filename("basenote.v42.json"),
            Some(BaseNoteFileKind::Generation(42))
        );
        assert_eq!(parse_basenote_filename("basenote.v+1.json"), None);
        assert_eq!(parse_basenote_filename("basenote.v.json"), None);
        assert_eq!(parse_basenote_filename("basenote.vabc.json"), None);
        assert_eq!(parse_basenote_filename("manifest.lnm"), None);
    }

    fn test_base(doc_id: &str, page_ids: &[&str]) -> BaseNoteMeta {
        BaseNoteMeta {
            document_id: doc_id.to_owned(),
            title: "Unit Test Note".to_owned(),
            doc_kind: crate::basenote::DocumentKind::Notebook,
            folder_id: None,
            order_key: "0|hzzzzz:".to_owned(),
            cover_id: None,
            tags: Vec::new(),
            stroke_count_before_saving: 0,
            page_order: page_ids.iter().map(|s| (*s).to_owned()).collect(),
            page_generations: BTreeMap::new(),
            default_template: serde_json::json!({ "kind": "blank" }),
            thumb_file: Some("thumb.webp".to_owned()),
            is_locked: false,
            vault_header_chunk: None,
            scroll_bookmark: None,
            created_at_ms: 1_765_000_000_000,
            updated_hlc: ink_contracts::HlcTimestamp {
                wall_ms: 1_765_000_000_000,
                logical: 1,
                replica_id: 7,
            },
        }
    }

    fn test_page(page_id: &str, stroke_count: u32) -> PageRecord {
        PageRecord {
            id: page_id.to_owned(),
            width_pt: 595.0,
            height_pt: 842.0,
            rotation_deg: 0,
            template_override: None,
            pdf_pointer: None,
            expand_margins_pt: [0.0; 4],
            layers: vec![crate::page::LayerRecord {
                id: "layer-1".to_owned(),
                name: "Ink".to_owned(),
                visible: true,
                locked: false,
                opacity: 1.0,
                stroke_chunk: None,
                stroke_count,
            }],
            attachment_chunk: None,
            stroke_count_before_saving: stroke_count,
            ocr_dirty: false,
            edited_at_ms: 1_765_000_000_100,
        }
    }

    #[test]
    fn stale_basenote_snapshot_preserves_clean_page_on_disk_generation() {
        fn with_chunk(root: &Path, mut page: PageRecord) -> PageRecord {
            let mut raw = b"INKB\x01\x00".to_vec();
            raw.extend_from_slice(&page.stroke_count_before_saving.to_le_bytes());
            for i in 0..page.stroke_count_before_saving {
                raw.extend_from_slice(&i.to_le_bytes());
                raw.extend_from_slice(&[0; 21]);
                raw.extend_from_slice(b"\x07INKS\x01\x21\0");
            }
            page.layers[0].stroke_chunk = Some(chunk_store::put_chunk(root, &raw).unwrap());
            page
        }
        let dir = tempfile::TempDir::new().expect("tempdir");
        let pkg = dir.path().join("doc.lnote");
        let recovery = dir.path().join("recovery");

        let p1_v1 = test_page("01JPAGE0000000000000000001", 3);
        let base_v1 = test_base("01JDOC00000000000000000001", &[&p1_v1.id]);
        LnotePackager::create_empty(&pkg, &base_v1, &p1_v1).expect("create v1");

        // Capture a stale snapshot where page_1 points to v1.
        let mut stale_snapshot = LnotePackager::open_basenote(&pkg).expect("open v1");
        assert_eq!(stale_snapshot.page_generations.get(&p1_v1.id), Some(&1));

        // Advance page_1 to v2 on disk (v1 page file is cleaned up).
        let p1_v2 = with_chunk(&pkg, test_page(&p1_v1.id, 9));
        LnotePackager::save_dirty_pages(&pkg, &stale_snapshot, &[p1_v2], &[], &recovery)
            .expect("save v2");
        assert!(!pkg
            .join("pages")
            .join(page_filename(&p1_v1.id, Some(1)))
            .exists());
        assert!(pkg
            .join("pages")
            .join(page_filename(&p1_v1.id, Some(2)))
            .exists());

        // Now save a new dirty page_2 using the STALE v1 snapshot (which still maps page_1 -> v1).
        let p2_v3 = with_chunk(&pkg, test_page("01JPAGE0000000000000000002", 4));
        stale_snapshot.page_order.push(p2_v3.id.clone());
        LnotePackager::save_dirty_pages(
            &pkg,
            &stale_snapshot,
            std::slice::from_ref(&p2_v3),
            &[],
            &recovery,
        )
        .expect("save v3 with stale snapshot");

        // page_1 must still point to live v2 on disk and remain intact!
        let live_base = LnotePackager::open_basenote(&pkg).expect("open v3");
        assert_eq!(live_base.page_generations.get(&p1_v1.id), Some(&2));
        assert_eq!(live_base.page_generations.get(&p2_v3.id), Some(&3));
        assert_eq!(
            LnotePackager::load_page(&pkg, &p1_v1.id)
                .expect("clean page_1 still readable")
                .total_stroke_count(),
            9
        );

        // Also verify `save_basenote_only` with the stale snapshot preserves page_1 -> v2 & page_2 -> v3.
        stale_snapshot.title = "Renamed From Stale Snapshot".to_owned();
        LnotePackager::save_basenote_only(&pkg, &stale_snapshot)
            .expect("save_basenote_only with stale snapshot");
        let after_meta = LnotePackager::open_basenote(&pkg).expect("open v4");
        assert_eq!(after_meta.title, "Renamed From Stale Snapshot");
        assert_eq!(after_meta.page_generations.get(&p1_v1.id), Some(&2));
        assert_eq!(after_meta.page_generations.get(&p2_v3.id), Some(&3));
        assert!(
            LnotePackager::verify_health(&pkg, false)
                .expect("health")
                .healthy
        );
    }

    #[test]
    fn schema_checksum_verified_when_present_and_optional_when_none() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let pkg = dir.path().join("doc.lnote");

        let p1 = test_page("01JPAGE0000000000000000001", 2);
        let base = test_base("01JDOC00000000000000000002", &[&p1.id]);
        let manifest = LnotePackager::create_empty(&pkg, &base, &p1).expect("create v1");
        assert!(manifest.schema_checksum.is_some());

        // Tamper valid JSON in basenote.v1.json while manifest retains original schemaChecksum.
        let basenote_path = pkg.join(basenote_filename(Some(1)));
        let mut tampered = LnotePackager::open_basenote(&pkg).expect("open v1");
        tampered.title = "Tampered Title".to_owned();
        fs::write(
            &basenote_path,
            serde_json::to_vec(&tampered).expect("serialize tampered"),
        )
        .expect("write tampered basenote");

        let err = LnotePackager::open_basenote(&pkg)
            .expect_err("tampered basenote must fail schemaChecksum check");
        assert!(matches!(err, DocError::MalformedBaseNote(_)));

        let health_err = LnotePackager::verify_health(&pkg, false)
            .expect_err("verify_health must also fail on schemaChecksum mismatch");
        assert!(matches!(health_err, DocError::MalformedBaseNote(_)));

        // When manifest omits schemaChecksum (None), the same valid basenote opens cleanly.
        let mut manifest_no_checksum = manifest;
        manifest_no_checksum.schema_checksum = None;
        fs::write(
            pkg.join("manifest.lnm"),
            serde_json::to_vec(&manifest_no_checksum).expect("serialize manifest"),
        )
        .expect("write manifest without schemaChecksum");

        let opened = LnotePackager::open_basenote(&pkg)
            .expect("manifest with schemaChecksum: None must open cleanly");
        assert_eq!(opened.title, "Tampered Title");
    }

    #[test]
    fn read_back_verify_catches_min_reader_mismatch() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let pkg = dir.path().join("rb_min_reader.lnote");

        let p1 = test_page("01JPAGE0000000000000000001", 2);
        let base = test_base("01JDOC00000000000000000003", &[&p1.id]);
        let manifest = LnotePackager::create_empty(&pkg, &base, &p1).expect("create v1");
        assert_eq!(manifest.min_reader, MIN_WRITER_READER_VERSION);

        // Matching min_reader passes.
        read_back_verify(&pkg, &manifest, &base, std::slice::from_ref(&p1))
            .expect("matching manifest should pass read_back_verify");

        // Expected min_reader = 3 while on-disk manifest has 2 -> must fail.
        let mut expected_v3 = manifest.clone();
        expected_v3.min_reader = crate::manifest::MIN_READER_VERSION_INKB_V2;
        let err = read_back_verify(&pkg, &expected_v3, &base, std::slice::from_ref(&p1))
            .expect_err("mismatched min_reader (expected 3, disk 2) must fail");
        assert!(
            err.contains("min_reader mismatch") && err.contains("expected 3, found 2"),
            "unexpected read_back_verify error: {err}"
        );

        // On-disk min_reader = 3 while expected manifest has 2 -> must fail.
        fs::write(
            pkg.join("manifest.lnm"),
            serde_json::to_vec(&expected_v3).expect("serialize v3 manifest"),
        )
        .expect("write v3 manifest");
        let err_rev = read_back_verify(&pkg, &manifest, &base, std::slice::from_ref(&p1))
            .expect_err("mismatched min_reader (expected 2, disk 3) must fail");
        assert!(
            err_rev.contains("min_reader mismatch") && err_rev.contains("expected 2, found 3"),
            "unexpected reverse read_back_verify error: {err_rev}"
        );
    }
}
