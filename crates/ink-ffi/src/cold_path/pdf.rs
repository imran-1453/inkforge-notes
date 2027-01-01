//! Cold-path `UniFFI` bridge for importing a local PDF copy as a normal `.lnote` document
//! and resolving verified `pdfs/<sha256>.pdf` paths (`CONTRACTS.md` §4.5, `T-029`).

use super::{
    corrupt_pkg, generate_ulid, invalid_arg, lock_or_err, make_doc_meta, page_to_storage_row,
    reserve_package_dir, BaseNoteMeta, ColdCoreError, DocError, DocumentKind, DocumentMetaRecord,
    DocumentSession, HlcTimestamp, LayerRecord, LexoRank, LnotePackager, MetaDatabase, NewDocument,
    OpenDocumentState, PageRecord, StorageEngine, LEXO_INITIAL,
};
use ink_contracts::PdfPagePointer;
use ink_doc::chunk_store::MAX_IMPORT_PDF_BYTES;
use ink_doc::manifest::{is_safe_id, is_valid_sha256_hex};
use ink_doc::path_guard;
use ink_storage::template::TemplateValue;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};

// Each open state owns its own cache. Only callers for the same blob wait for its hash.
type Stamp = (u64, std::time::SystemTime);
pub(super) type VerifiedPdfs = HashMap<String, Arc<Mutex<Option<Stamp>>>>;

fn stamp(dir: &Path, hash: &str) -> Result<Stamp, ColdCoreError> {
    let pdfs = dir.join("pdfs");
    let file = pdfs.join(format!("{hash}.pdf"));
    for path in [dir, &pdfs, &file] {
        let meta = path_guard::metadata_without_links(path)
            .map_err(|_| corrupt_pkg("unsafe PDF path"))?
            .ok_or_else(|| corrupt_pkg("missing PDF path"))?;
        if path == file && meta.is_file() && (1..=MAX_IMPORT_PDF_BYTES).contains(&meta.len()) {
            return Ok((meta.len(), meta.modified().map_err(DocError::Io)?));
        }
        if !meta.is_dir() {
            return Err(corrupt_pkg("invalid PDF path"));
        }
    }
    Err(corrupt_pkg("invalid PDF file"))
}

const MIN_PDF_PAGE_PT: f32 = 1.0;
const MAX_PDF_PAGE_PT: f32 = 14_400.0;
const MAX_IMPORT_PDF_PAGES: usize = 10_000;

/// Page geometry (display points from `CropBox` + rotation) supplied when importing a PDF
/// (`CONTRACTS.md` §4.5).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PdfPageSpecRecord {
    pub width_pt: f32,
    pub height_pt: f32,
    pub rotation_deg: u16,
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImportCrashPoint {
    AfterPdfCopy,
    AfterPackageCommit,
}

fn lease(root: &Path, recovery: bool) -> Result<ink_storage::PackageImportLease, ColdCoreError> {
    let path = root.join(".pdf-import-lock.sqlite");
    path_guard::metadata_without_links(&path)?;
    Ok(ink_storage::PackageImportLease::acquire(&path, recovery)?)
}

pub(super) fn cleanup_pending_imports(
    workspace_dir: &Path,
    engine: &mut StorageEngine,
) -> Result<(), ColdCoreError> {
    if engine.list_pending_package_imports()?.is_empty() {
        return Ok(());
    }
    // Another process may still be writing. Never use a timestamp to infer liveness.
    let Ok(_exclusive) = lease(workspace_dir, true) else {
        return Ok(());
    };
    // Re-read under the lock: the earlier snapshot may already be obsolete.
    for id in engine.list_pending_package_imports()? {
        if is_safe_id(&id) {
            // A damaged or inaccessible package must neither block startup nor be deleted.
            let _ = recover_import(workspace_dir, engine, &id);
        }
    }
    Ok(())
}

fn recover_import(root: &Path, engine: &mut StorageEngine, id: &str) -> Result<(), ColdCoreError> {
    if engine.get_document(id)?.is_some() {
        engine.clear_pending_package_import(id)?;
        return Ok(());
    }
    let rel = format!("{id}.lnote");
    let dir = root.join(&rel);
    let Some(meta) = path_guard::metadata_without_links(&dir)? else {
        engine.clear_pending_package_import(id)?;
        return Ok(());
    };
    if !meta.is_dir() {
        return Ok(());
    }
    if path_guard::metadata_without_links(&dir.join("manifest.lnm"))?.is_none() {
        // Never erase a package with saved metadata, even if its manifest was lost.
        for entry in fs::read_dir(&dir).map_err(DocError::Io)? {
            let name = entry.map_err(DocError::Io)?.file_name();
            if name != "pdfs" {
                return Ok(());
            }
        }
        fs::remove_dir_all(&dir).map_err(DocError::Io)?;
        ink_doc::atomic_io::sync_dir(root)?;
        engine.clear_pending_package_import(id)?;
        return Ok(());
    }
    let manifest = LnotePackager::open_manifest(&dir)?;
    let base = LnotePackager::open_basenote(&dir)?;
    if manifest.document_id != id
        || base.document_id != id
        || manifest.encrypted_vault
        || base.page_order.is_empty()
        || !LnotePackager::verify_health(&dir, true)?.healthy
    {
        return Ok(());
    }
    let pages = super::load_and_validate_pages(&dir, &base, &mut None, |_| None)?;
    let mut verified = HashSet::new();
    let mut ordered = Vec::with_capacity(pages.len());
    for pid in &base.page_order {
        let page = pages.get(pid).ok_or_else(|| corrupt_pkg("missing page"))?;
        if let Some(ptr) = &page.pdf_pointer {
            if verified.insert(&ptr.pdf_hash) {
                LnotePackager::verify_pdf_file(&dir, &ptr.pdf_hash)?;
            }
        }
        ordered.push(page);
    }
    if !verified.is_empty() {
        ink_doc::atomic_io::sync_dir(root)?;
        publish(engine, &base, &rel, &ordered)?;
    }
    Ok(())
}

fn publish(
    engine: &mut StorageEngine,
    base: &BaseNoteMeta,
    rel: &str,
    pages: &[&PageRecord],
) -> Result<ink_storage::DocumentRow, ColdCoreError> {
    let ranks = LexoRank::generate_balanced(pages.len());
    let rows: Vec<_> = pages
        .iter()
        .zip(ranks)
        .map(|(page, key)| {
            page_to_storage_row(
                &base.document_id,
                page,
                key.as_str().to_owned(),
                page.edited_at_ms,
            )
        })
        .collect();
    let mut doc = NewDocument::new(&base.document_id, base.folder_id.clone(), &base.title, rel);
    doc.page_count =
        i32::try_from(pages.len()).map_err(|_| invalid_arg("page count overflows i32"))?;
    Ok(engine.create_document_with_pages(&doc, &rows)?)
}

#[uniffi::export]
#[allow(clippy::needless_pass_by_value)]
impl DocumentSession {
    /// Creates a normal (non-vault) note from an app-owned temporary local PDF copy and its page
    /// sizes (`CONTRACTS.md` §4.5).
    pub fn create_document_from_pdf(
        &self,
        title: String,
        folder_id: Option<String>,
        pdf_path: String,
        pages: Vec<PdfPageSpecRecord>,
    ) -> Result<DocumentMetaRecord, ColdCoreError> {
        self.create_pdf_note_inner(
            &title,
            folder_id,
            &pdf_path,
            &pages,
            #[cfg(test)]
            None,
        )
    }

    /// Resolves and verifies the local path of `pdfs/<pdf_hash>.pdf` for an open document
    /// (`CONTRACTS.md` §4.5).
    pub fn document_pdf_path(
        &self,
        doc_id: String,
        pdf_hash: String,
    ) -> Result<String, ColdCoreError> {
        self.vault.document(&doc_id, |_| {
            self.document_pdf_path_inner(&doc_id, &pdf_hash)
        })
    }
}

fn validate_pdf_import_inputs(
    title: &str,
    pdf_path: &str,
    pages: &[PdfPageSpecRecord],
) -> Result<(), ColdCoreError> {
    if title.trim().is_empty() {
        return Err(invalid_arg("document title must not be empty"));
    }
    if pdf_path.trim().is_empty() || pdf_path.contains('\0') {
        return Err(invalid_arg("pdf_path must not be empty or contain NUL"));
    }
    if pages.is_empty() || pages.len() > MAX_IMPORT_PDF_PAGES {
        return Err(invalid_arg(format!(
            "PDF page count {} is outside 1..={MAX_IMPORT_PDF_PAGES}",
            pages.len()
        )));
    }
    for (idx, page) in pages.iter().enumerate() {
        if !page.width_pt.is_finite()
            || !page.height_pt.is_finite()
            || !(MIN_PDF_PAGE_PT..=MAX_PDF_PAGE_PT).contains(&page.width_pt)
            || !(MIN_PDF_PAGE_PT..=MAX_PDF_PAGE_PT).contains(&page.height_pt)
        {
            return Err(invalid_arg(format!(
                "PDF page {idx} dimensions ({}, {}) must be finite within {MIN_PDF_PAGE_PT}..={MAX_PDF_PAGE_PT} pt",
                page.width_pt, page.height_pt
            )));
        }
        if !matches!(page.rotation_deg, 0 | 90 | 180 | 270) {
            return Err(invalid_arg(format!(
                "PDF page {idx} rotation {} must be 0, 90, 180, or 270",
                page.rotation_deg
            )));
        }
    }

    let source = Path::new(pdf_path);
    let meta = path_guard::metadata_without_links(source)
        .map_err(|_| invalid_arg("pdf_path must not be a symbolic link or reparse point"))?
        .ok_or_else(|| invalid_arg("pdf_path does not exist"))?;
    if !meta.is_file() {
        return Err(invalid_arg("pdf_path must point to a regular file"));
    }
    if meta.len() == 0 || meta.len() > MAX_IMPORT_PDF_BYTES {
        return Err(invalid_arg(format!(
            "PDF size {} bytes is outside 1..={MAX_IMPORT_PDF_BYTES}",
            meta.len()
        )));
    }
    Ok(())
}

fn map_source_pdf_error(err: DocError) -> ColdCoreError {
    match err {
        DocError::UnsafePath(detail) => invalid_arg(detail),
        DocError::Io(io_err)
            if matches!(
                io_err.kind(),
                io::ErrorKind::InvalidInput | io::ErrorKind::InvalidData | io::ErrorKind::NotFound
            ) =>
        {
            invalid_arg(io_err.to_string())
        }
        other => other.into(),
    }
}

fn build_pdf_pages_and_basenote(
    doc_id: &str,
    title: &str,
    folder_id: Option<String>,
    pdf_hash: &str,
    page_specs: &[PdfPageSpecRecord],
    now_ms: i64,
) -> Result<(Vec<PageRecord>, BaseNoteMeta), ColdCoreError> {
    let mut page_records = Vec::with_capacity(page_specs.len());
    let mut page_order = Vec::with_capacity(page_specs.len());
    let mut page_generations = BTreeMap::new();
    for (idx, spec) in page_specs.iter().enumerate() {
        let page_id = generate_ulid();
        let page_index = u32::try_from(idx).map_err(|_| invalid_arg("page index overflows u32"))?;
        page_order.push(page_id.clone());
        page_generations.insert(page_id.clone(), 1);
        page_records.push(PageRecord {
            id: page_id,
            width_pt: spec.width_pt,
            height_pt: spec.height_pt,
            rotation_deg: spec.rotation_deg,
            template_override: None,
            pdf_pointer: Some(PdfPagePointer {
                pdf_hash: pdf_hash.to_owned(),
                page_index,
            }),
            expand_margins_pt: [0.0; 4],
            layers: vec![LayerRecord {
                id: "layer-1".to_owned(),
                name: "Layer 1".to_owned(),
                visible: true,
                locked: false,
                opacity: 1.0,
                stroke_chunk: None,
                stroke_count: 0,
            }],
            attachment_chunk: None,
            stroke_count_before_saving: 0,
            ocr_dirty: false,
            edited_at_ms: now_ms,
        });
    }
    let basenote = BaseNoteMeta {
        document_id: doc_id.to_owned(),
        title: title.to_owned(),
        doc_kind: DocumentKind::Notebook,
        folder_id,
        order_key: LEXO_INITIAL.to_owned(),
        cover_id: None,
        tags: Vec::new(),
        stroke_count_before_saving: 0,
        page_order,
        page_generations,
        default_template: TemplateValue::default(),
        thumb_file: None,
        is_locked: false,
        vault_header_chunk: None,
        scroll_bookmark: None,
        created_at_ms: now_ms,
        updated_hlc: HlcTimestamp {
            wall_ms: u64::try_from(now_ms).unwrap_or(0),
            logical: 0,
            replica_id: 0,
        },
    };
    Ok((page_records, basenote))
}

impl DocumentSession {
    fn create_pdf_note_inner(
        &self,
        title: &str,
        folder_id: Option<String>,
        pdf_path: &str,
        page_specs: &[PdfPageSpecRecord],
        #[cfg(test)] crash_at: Option<ImportCrashPoint>,
    ) -> Result<DocumentMetaRecord, ColdCoreError> {
        validate_pdf_import_inputs(title, pdf_path, page_specs)?;

        let _lease = lease(&self.workspace_dir, false)?;
        let (doc_id, rel_path, pkg_dir) = {
            let mut guard = lock_or_err(&self.storage)?;
            if let Some(ref fid) = folder_id {
                if guard.get_folder(fid)?.is_none() {
                    return Err(invalid_arg(format!("folder not found: '{fid}'")));
                }
            }
            let (doc_id, rel_path, pkg_dir) =
                reserve_package_dir(&self.workspace_dir, &guard, generate_ulid)?;

            if let Err(err) = guard.record_pending_package_import(&doc_id) {
                let _ = fs::remove_dir_all(&pkg_dir);
                return Err(err.into());
            }
            (doc_id, rel_path, pkg_dir)
        };

        let now_ms = MetaDatabase::now_unix_ms();
        let persist_res: Result<_, ColdCoreError> = (|| {
            let pdf_hash = LnotePackager::put_pdf_from_file_dedup(&pkg_dir, Path::new(pdf_path))
                .map_err(map_source_pdf_error)?;

            #[cfg(test)]
            if crash_at == Some(ImportCrashPoint::AfterPdfCopy) {
                return Err(ColdCoreError::StorageIo {
                    detail: "simulated crash after PDF copy".to_owned(),
                });
            }

            let (page_records, mut basenote) = build_pdf_pages_and_basenote(
                &doc_id,
                title,
                folder_id.clone(),
                &pdf_hash,
                page_specs,
                now_ms,
            )?;
            let manifest = LnotePackager::create_with_pages(&pkg_dir, &basenote, &page_records)?;

            #[cfg(test)]
            if crash_at == Some(ImportCrashPoint::AfterPackageCommit) {
                return Err(ColdCoreError::StorageIo {
                    detail: "simulated crash after package commit".to_owned(),
                });
            }

            ink_doc::atomic_io::sync_dir(&self.workspace_dir)?;
            if path_guard::metadata_without_links(Path::new(pdf_path))?.is_none() {
                return Err(invalid_arg("PDF import cancelled"));
            }
            let ordered = page_records.iter().collect::<Vec<_>>();
            let doc_row = publish(
                &mut *lock_or_err(&self.storage)?,
                &basenote,
                &rel_path,
                &ordered,
            )?;
            basenote.order_key.clone_from(&doc_row.order_key);
            Ok((manifest, doc_row, basenote, page_records))
        })();

        let (manifest, doc_row, basenote, page_records) = match persist_res {
            Ok(created) => created,
            Err(err) => {
                #[cfg(test)]
                let skip_cleanup = crash_at.is_some();
                #[cfg(not(test))]
                let skip_cleanup = false;

                // A failed COMMIT can have an uncertain outcome after an I/O error.
                // Remove only our own unpublished import, retaining the journal on failure.
                if !skip_cleanup {
                    if let Ok(guard) = lock_or_err(&self.storage) {
                        if matches!(guard.get_document(&doc_id), Ok(None))
                            && guard
                                .list_pending_package_imports()
                                .is_ok_and(|ids| ids.contains(&doc_id))
                            && fs::remove_dir_all(&pkg_dir).is_ok()
                            && ink_doc::atomic_io::sync_dir(&self.workspace_dir).is_ok()
                        {
                            let _ = guard.clear_pending_package_import(&doc_id);
                        }
                    }
                }
                return Err(err);
            }
        };

        let pages_map: HashMap<String, PageRecord> = page_records
            .into_iter()
            .map(|page| (page.id.clone(), page))
            .collect();
        let page_count = u32::try_from(doc_row.page_count).unwrap_or(0);
        let state = OpenDocumentState {
            verified_pdfs: Default::default(),
            package_dir: pkg_dir,
            active_generation: manifest.active_generation.unwrap_or(1),
            basenote,
            pages: pages_map,
            pending_strokes: HashMap::new(),
            pending_templates: HashMap::new(),
            pending_default: None,
            template_history: HashMap::new(),
            needs_storage_reconcile: false,
        };
        lock_or_err(&self.sessions)?.insert(doc_id, Arc::new(Mutex::new(state)));
        Ok(make_doc_meta(doc_row, page_count, 0))
    }

    fn document_pdf_path_inner(
        &self,
        doc_id: &str,
        pdf_hash: &str,
    ) -> Result<String, ColdCoreError> {
        if !is_valid_sha256_hex(pdf_hash) {
            return Err(invalid_arg(format!("invalid pdf_hash '{pdf_hash}'")));
        }
        let doc_lock = self.get_open_doc_lock(doc_id)?;
        let mut state = lock_or_err(&doc_lock)?;
        let is_referenced = state.basenote.page_order.iter().any(|pid| {
            state
                .pages
                .get(pid)
                .and_then(|p| p.pdf_pointer.as_ref())
                .is_some_and(|ptr| ptr.pdf_hash == pdf_hash)
        });
        if !is_referenced {
            return Err(invalid_arg(format!(
                "pdf_hash '{pdf_hash}' is not referenced by document '{doc_id}'"
            )));
        }
        let dir = state.package_dir.clone();
        let cache = state
            .verified_pdfs
            .entry(pdf_hash.to_owned())
            .or_default()
            .clone();
        drop(state);
        let mut cached = lock_or_err(&cache)?;
        let before = stamp(&dir, pdf_hash)?;
        if *cached != Some(before) {
            *cached = None;
            LnotePackager::verify_pdf_file(&dir, pdf_hash).map_err(|err| match err {
                DocError::MissingPdf(_)
                | DocError::ChunkChecksumMismatch { .. }
                | DocError::UnsafePath(_)
                | DocError::CorruptPackage => corrupt_pkg(err.to_string()),
                other => other.into(),
            })?;
            if stamp(&dir, pdf_hash)? != before {
                return Err(corrupt_pkg("PDF changed during verification"));
            }
            *cached = Some(before);
        }
        drop(cached);
        let state = lock_or_err(&doc_lock)?;
        if !state
            .verified_pdfs
            .get(pdf_hash)
            .is_some_and(|entry| Arc::ptr_eq(entry, &cache))
            || !state.basenote.page_order.iter().any(|id| {
                state
                    .pages
                    .get(id)
                    .and_then(|p| p.pdf_pointer.as_ref())
                    .is_some_and(|p| p.pdf_hash == pdf_hash)
            })
        {
            return Err(invalid_arg("document changed during PDF verification"));
        }
        drop(state);
        std::path::absolute(&dir)
            .map_err(DocError::Io)?
            .join("pdfs")
            .join(format!("{pdf_hash}.pdf"))
            .to_str()
            .map(ToOwned::to_owned)
            .ok_or_else(|| corrupt_pkg("PDF path is not valid UTF-8"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cold_path::{PageStrokeRecord, StrokePointRecord, WorkspaceStore};
    use ink_brushes::{BrushDescriptor, BrushKind};
    use ink_contracts::encode_brush_blob;
    use ink_doc::chunk_store;
    use std::path::PathBuf;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "inkforge-pdf-ffi-{}-{}",
                std::process::id(),
                generate_ulid()
            ));
            fs::create_dir_all(&dir).expect("create test dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn sample_pdf_bytes() -> Vec<u8> {
        b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n%%EOF\n".to_vec()
    }

    fn write_temp_pdf(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, bytes).expect("write temp pdf");
        path
    }

    fn sample_pages() -> Vec<PdfPageSpecRecord> {
        vec![
            PdfPageSpecRecord {
                width_pt: 595.28,
                height_pt: 841.89,
                rotation_deg: 0,
            },
            PdfPageSpecRecord {
                width_pt: 841.89,
                height_pt: 595.28,
                rotation_deg: 90,
            },
        ]
    }

    #[test]
    fn import_pdf_creates_multipage_note_resolves_path_saves_ink_and_reopens() {
        let ws = TestDir::new();
        let tmp = TestDir::new();
        let pdf_bytes = sample_pdf_bytes();
        let expected_hash = chunk_store::sha256_hex(&pdf_bytes);
        let src = write_temp_pdf(tmp.path(), "lecture.pdf", &pdf_bytes);

        let session = DocumentSession::open(ws.path().to_str().unwrap().to_owned()).unwrap();
        let meta = session
            .create_document_from_pdf(
                "Lecture 1".to_owned(),
                None,
                src.to_str().unwrap().to_owned(),
                sample_pages(),
            )
            .expect("import should succeed");

        assert_eq!(meta.title, "Lecture 1");
        assert_eq!(meta.page_count, 2);
        assert_eq!(meta.stroke_count, 0);
        assert!(!meta.is_vault_encrypted);
        assert!(src.exists(), "Rust must not delete the caller's temp copy");

        let pages = session.list_pages(meta.doc_id.clone()).unwrap();
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].width_pt, 595.28);
        assert_eq!(pages[0].height_pt, 841.89);
        assert_eq!(pages[0].rotation_deg, 0);
        assert_eq!(pages[0].template_spec_json, "{}");
        assert_eq!(
            pages[0]
                .pdf_pointer
                .as_ref()
                .map(|p| (p.pdf_hash.as_str(), p.page_index)),
            Some((expected_hash.as_str(), 0))
        );
        assert_eq!(pages[1].width_pt, 841.89);
        assert_eq!(pages[1].height_pt, 595.28);
        assert_eq!(pages[1].rotation_deg, 90);
        assert_eq!(
            pages[1]
                .pdf_pointer
                .as_ref()
                .map(|p| (p.pdf_hash.as_str(), p.page_index)),
            Some((expected_hash.as_str(), 1))
        );

        let resolved = session
            .document_pdf_path(meta.doc_id.clone(), expected_hash.clone())
            .expect("verified pdf path");
        assert_eq!(fs::read(&resolved).unwrap(), pdf_bytes);

        // Draw ink on page 2, save atomically, then reopen in a fresh session.
        let brush =
            encode_brush_blob(&BrushDescriptor::preset(BrushKind::Fountain).to_brush_config_c())
                .to_vec();
        session
            .write_page_strokes(
                meta.doc_id.clone(),
                pages[1].page_id.clone(),
                vec![PageStrokeRecord {
                    stroke_id_lo: 7,
                    stroke_id_hi: 11,
                    layer_id: 1,
                    brush_blob: brush,
                    created_at_ms: 1_700_000_000_000,
                    shape_flags: 0,
                    points: vec![
                        StrokePointRecord {
                            x: 50.0,
                            y: 60.0,
                            width: 2.0,
                            force: 0.5,
                            tilt_packed: 0,
                            dt_micros: 0,
                        },
                        StrokePointRecord {
                            x: 150.0,
                            y: 120.0,
                            width: 2.0,
                            force: 0.5,
                            tilt_packed: 0,
                            dt_micros: 4000,
                        },
                    ],
                }],
            )
            .unwrap();
        let gen = session.save_document_atomic(meta.doc_id.clone()).unwrap();
        assert_eq!(gen, 2);

        let reopened = DocumentSession::open(ws.path().to_str().unwrap().to_owned()).unwrap();
        let reopened_meta = reopened.open_document(meta.doc_id.clone()).unwrap();
        assert_eq!(reopened_meta.page_count, 2);
        assert_eq!(reopened_meta.stroke_count, 1);
        let reopened_pages = reopened.list_pages(meta.doc_id.clone()).unwrap();
        assert_eq!(reopened_pages.len(), 2);
        assert_eq!(reopened_pages[1].pdf_pointer, pages[1].pdf_pointer);
        let reopened_strokes = reopened
            .read_page_strokes(meta.doc_id.clone(), reopened_pages[1].page_id.clone())
            .unwrap();
        assert_eq!(reopened_strokes.len(), 1);
        let reopened_pdf = reopened
            .document_pdf_path(meta.doc_id, expected_hash)
            .unwrap();
        assert_eq!(fs::read(reopened_pdf).unwrap(), pdf_bytes);
    }

    #[test]
    fn import_same_pdf_twice_creates_two_independent_notes_and_dedups_within_package() {
        let ws = TestDir::new();
        let tmp = TestDir::new();
        let pdf_bytes = sample_pdf_bytes();
        let expected_hash = chunk_store::sha256_hex(&pdf_bytes);
        let src = write_temp_pdf(tmp.path(), "same.pdf", &pdf_bytes);

        let session = DocumentSession::open(ws.path().to_str().unwrap().to_owned()).unwrap();
        let first = session
            .create_document_from_pdf(
                "Copy A".to_owned(),
                None,
                src.to_str().unwrap().to_owned(),
                sample_pages(),
            )
            .unwrap();
        let second = session
            .create_document_from_pdf(
                "Copy B".to_owned(),
                None,
                src.to_str().unwrap().to_owned(),
                sample_pages(),
            )
            .unwrap();

        assert_ne!(first.doc_id, second.doc_id);
        let path_a = session
            .document_pdf_path(first.doc_id, expected_hash.clone())
            .unwrap();
        let path_b = session
            .document_pdf_path(second.doc_id, expected_hash.clone())
            .unwrap();
        assert_ne!(path_a, path_b);
        assert_eq!(fs::read(&path_a).unwrap(), pdf_bytes);
        assert_eq!(fs::read(&path_b).unwrap(), pdf_bytes);

        // Inside the same package, streaming the same file a second time deduplicates with 0 growth.
        let pkg_dir = Path::new(&path_a).parent().unwrap().parent().unwrap();
        let mtime_before = fs::metadata(&path_a).unwrap().modified().unwrap();
        let hash2 = LnotePackager::put_pdf_from_file_dedup(pkg_dir, &src).unwrap();
        assert_eq!(hash2, expected_hash);
        let mtime_after = fs::metadata(&path_a).unwrap().modified().unwrap();
        assert_eq!(mtime_before, mtime_after);
    }

    #[test]
    fn recovery_skips_active_import_and_keeps_unverifiable_manifest() {
        let ws = TestDir::new();
        let mut engine = StorageEngine::open(ws.path().join("meta.sqlite")).unwrap();
        let id = generate_ulid();
        let dir = ws.path().join(format!("{id}.lnote"));
        fs::create_dir(&dir).unwrap();
        let active = lease(ws.path(), false).unwrap();
        engine.record_pending_package_import(&id).unwrap();
        cleanup_pending_imports(ws.path(), &mut engine).unwrap();
        assert!(dir.is_dir());
        drop(active);
        fs::write(dir.join("manifest.lnm"), b"corrupt").unwrap();
        cleanup_pending_imports(ws.path(), &mut engine).unwrap();
        assert!(dir.is_dir());
        assert_eq!(engine.list_pending_package_imports().unwrap(), [id]);
    }

    #[test]
    fn recovery_publishes_complete_import_and_removes_only_partial_copy() {
        for point in [
            ImportCrashPoint::AfterPdfCopy,
            ImportCrashPoint::AfterPackageCommit,
        ] {
            let ws = TestDir::new();
            let tmp = TestDir::new();
            let src = write_temp_pdf(tmp.path(), "crash.pdf", &sample_pdf_bytes());
            let ws_str = ws.path().to_str().unwrap().to_owned();

            let session = DocumentSession::open(ws_str.clone()).unwrap();
            let err = session
                .create_pdf_note_inner(
                    "Will Crash",
                    None,
                    src.to_str().unwrap(),
                    &sample_pages(),
                    Some(point),
                )
                .expect_err("simulated crash must error");
            assert!(matches!(err, ColdCoreError::StorageIo { .. }));

            // Orphan .lnote directory exists before recovery.
            let orphan_count_before = fs::read_dir(ws.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|e| e.file_name().to_string_lossy().ends_with(".lnote"))
                .count();
            assert_eq!(orphan_count_before, 1);
            drop(session);

            let expected = usize::from(point == ImportCrashPoint::AfterPackageCommit);
            let store = WorkspaceStore::open(ws_str).unwrap();
            assert_eq!(store.list_documents(true).unwrap().len(), expected);
            let orphan_count_after = fs::read_dir(ws.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|e| e.file_name().to_string_lossy().ends_with(".lnote"))
                .count();
            assert_eq!(orphan_count_after, expected);
        }
    }

    #[test]
    fn document_pdf_path_rejects_wrong_hash_unreferenced_hash_and_tampered_file() {
        let ws = TestDir::new();
        let tmp = TestDir::new();
        let pdf_bytes = sample_pdf_bytes();
        let real_hash = chunk_store::sha256_hex(&pdf_bytes);
        let src = write_temp_pdf(tmp.path(), "check.pdf", &pdf_bytes);

        let session = DocumentSession::open(ws.path().to_str().unwrap().to_owned()).unwrap();
        let meta = session
            .create_document_from_pdf(
                "Hash Test".to_owned(),
                None,
                src.to_str().unwrap().to_owned(),
                sample_pages(),
            )
            .unwrap();

        // Malformed / traversal hash -> InvalidArgument.
        assert!(matches!(
            session.document_pdf_path(meta.doc_id.clone(), "../escape".to_owned()),
            Err(ColdCoreError::InvalidArgument { .. })
        ));
        // Valid 64-hex hash not referenced by this document -> InvalidArgument.
        let other_hash = chunk_store::sha256_hex(b"%PDF-1.7 other");
        assert!(matches!(
            session.document_pdf_path(meta.doc_id.clone(), other_hash),
            Err(ColdCoreError::InvalidArgument { .. })
        ));
        // Tamper with pdfs/<real_hash>.pdf on disk -> CorruptPackage.
        let path = session
            .document_pdf_path(meta.doc_id.clone(), real_hash.clone())
            .unwrap();
        assert!(Path::new(&path).is_absolute());
        assert_eq!(
            session
                .document_pdf_path(meta.doc_id.clone(), real_hash.clone())
                .unwrap(),
            path
        );
        let mut modified = pdf_bytes.clone();
        modified[0] = b'!';
        fs::write(&path, modified).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000))
            .unwrap();
        assert!(matches!(
            session.document_pdf_path(meta.doc_id.clone(), real_hash.clone()),
            Err(ColdCoreError::CorruptPackage { .. })
        ));
        fs::write(&path, b"%PDF-1.7 tampered bytes").unwrap();
        assert!(matches!(
            session.document_pdf_path(meta.doc_id, real_hash),
            Err(ColdCoreError::CorruptPackage { .. })
        ));
    }

    #[test]
    fn import_pdf_rejects_bad_sizes_rotations_empty_pages_and_non_pdf_files() {
        let ws = TestDir::new();
        let tmp = TestDir::new();
        let src = write_temp_pdf(tmp.path(), "ok.pdf", &sample_pdf_bytes());
        let not_pdf = write_temp_pdf(tmp.path(), "plain.txt", b"hello world not a pdf");
        let empty_file = write_temp_pdf(tmp.path(), "empty.pdf", b"");
        let session = DocumentSession::open(ws.path().to_str().unwrap().to_owned()).unwrap();

        let bad_specs: Vec<Vec<PdfPageSpecRecord>> = vec![
            vec![],
            vec![PdfPageSpecRecord {
                width_pt: 0.0,
                height_pt: 800.0,
                rotation_deg: 0,
            }],
            vec![PdfPageSpecRecord {
                width_pt: -10.0,
                height_pt: 800.0,
                rotation_deg: 0,
            }],
            vec![PdfPageSpecRecord {
                width_pt: f32::NAN,
                height_pt: 800.0,
                rotation_deg: 0,
            }],
            vec![PdfPageSpecRecord {
                width_pt: 500.0,
                height_pt: f32::INFINITY,
                rotation_deg: 0,
            }],
            vec![PdfPageSpecRecord {
                width_pt: 14_401.0,
                height_pt: 800.0,
                rotation_deg: 0,
            }],
            vec![PdfPageSpecRecord {
                width_pt: 595.0,
                height_pt: 842.0,
                rotation_deg: 45,
            }],
        ];
        for specs in bad_specs {
            assert!(
                matches!(
                    session.create_document_from_pdf(
                        "Bad".to_owned(),
                        None,
                        src.to_str().unwrap().to_owned(),
                        specs,
                    ),
                    Err(ColdCoreError::InvalidArgument { .. })
                ),
                "bad page spec must be rejected"
            );
        }

        for bad_path in [
            not_pdf.to_str().unwrap().to_owned(),
            empty_file.to_str().unwrap().to_owned(),
            tmp.path().join("missing.pdf").to_str().unwrap().to_owned(),
        ] {
            assert!(matches!(
                session.create_document_from_pdf(
                    "Bad File".to_owned(),
                    None,
                    bad_path,
                    sample_pages(),
                ),
                Err(ColdCoreError::InvalidArgument { .. })
            ));
        }

        // Rejected imports must leave zero packages on disk.
        let leftover = fs::read_dir(ws.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".lnote"))
            .count();
        assert_eq!(leftover, 0);
    }

    #[test]
    fn deleting_pdf_note_permanently_removes_pdf_file_and_package() {
        let ws = TestDir::new();
        let tmp = TestDir::new();
        let pdf_bytes = sample_pdf_bytes();
        let hash = chunk_store::sha256_hex(&pdf_bytes);
        let src = write_temp_pdf(tmp.path(), "delete-me.pdf", &pdf_bytes);
        let ws_str = ws.path().to_str().unwrap().to_owned();

        let session = DocumentSession::open(ws_str.clone()).unwrap();
        let store = WorkspaceStore::open(ws_str).unwrap();
        let meta = session
            .create_document_from_pdf(
                "To Delete".to_owned(),
                None,
                src.to_str().unwrap().to_owned(),
                sample_pages(),
            )
            .unwrap();
        let pdf_in_pkg = PathBuf::from(
            session
                .document_pdf_path(meta.doc_id.clone(), hash)
                .unwrap(),
        );
        let pkg_dir = ws.path().join(format!("{}.lnote", meta.doc_id));
        assert!(pdf_in_pkg.exists());

        store.soft_delete_document(meta.doc_id.clone()).unwrap();
        store
            .delete_trashed_documents(vec![meta.doc_id.clone()])
            .unwrap();

        assert!(!pdf_in_pkg.exists(), "PDF file must be deleted with note");
        assert!(!pkg_dir.exists(), ".lnote package dir must be deleted");
        assert_eq!(store.list_documents(true).unwrap().len(), 0);
    }
}
