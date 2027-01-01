//! Cold-path `UniFFI` bridge for document persistence, `SQLite`, CRDT, cloud sync & study tools.
//!
//! Owned by Dev B (Süleyman). See `docs/CONTRACTS.md` §4 & §8.6 and `docs/specs/05..08`.
//! Never invoke functions in this module from the 240 Hz drawing/render thread.

mod pdf;
mod template;
mod vault;
use ink_doc::SealedPackage;
use ink_storage::vault::VaultSession;
pub use pdf::PdfPageSpecRecord;
use std::collections::hash_map::RandomState;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs;
use std::hash::BuildHasher;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
pub use template::{template_presets, template_shapes, TemplateShape};
use vault::{Sessions, WorkspaceVault, PLACEHOLDER};
pub use vault::{VaultCredential, VaultStatus};

use ink_brushes::{BrushDescriptor, BrushKind as EngineBrushKind};
use ink_contracts::{
    decode_brush_blob, encode_brush_blob, stroke_id_from_u64_pair, stroke_id_to_u64_pair,
    BrushConfigC, HlcTimestamp, InkCoreError, StrokePoint, BRUSH_BLOB_V1_LEN,
};
use ink_doc::{
    chunk_store, decode_strokes_inkb, encode_strokes_inkb, path_guard, BaseNoteMeta,
    BrushKind as DocBrushKind, CodecError, DocError, DocumentKind, LayerRecord, LnotePackager,
    PageRecord, StrokeRecord, BRUSH_FLAGS_RESERVED_MASK, MAX_POINTS_PER_STROKE,
    MAX_STROKES_PER_BLOB,
};
use ink_doc::{
    InMemoryDocument, InMemoryPage, OpId, TransactionLabel, UndoCommand, UndoEngine,
    SINGLE_TX_HARD_CAP_BYTES,
};
use ink_storage::template::{
    PaperTemplateSpec, TemplateApplyScope as StorageScope, TemplateEngine, TemplateValue,
};
use ink_storage::{
    DocumentRow, FolderRow, LexoRank, MetaDatabase, NewDocument, NewFolder, PageRow, SortBy,
    StorageEngine, StorageError, ISO_A4_PT, LEXO_INITIAL,
};

const MAX_ABS_COORD_PT: f32 = 1_000_000.0;
const MAX_WIDTH_PT: f32 = 512.0;
/// Memory one page of strokes may take, on the way in and on the way out. 5,000 strokes of 100
/// points take 13 MiB.
const MAX_PAGE_STROKE_BYTES: u64 = 256 * 1024 * 1024;

/// Cold-path error contract exported to `Swift` / `Kotlin` via `UniFFI`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum ColdCoreError {
    #[error("Storage I/O failure: {detail}")]
    StorageIo { detail: String },

    #[error("Corrupt .lnote package or chunk checksum mismatch: {detail}")]
    CorruptPackage { detail: String },

    #[error("Document requires newer reader version {required} (current: {current})")]
    UnsupportedMinReader { required: u32, current: u32 },

    #[error(
        "Save integrity guard failed: expected {expected_strokes} strokes, found {actual_strokes}"
    )]
    IntegrityMismatch {
        expected_strokes: u64,
        actual_strokes: u64,
    },

    #[error("Vault authentication or AEAD decryption failed")]
    CryptoAuthFailed,

    #[error("CRDT causal merge failed: {detail}")]
    CrdtMergeError { detail: String },

    #[error("Irreducible cloud sync conflict on document {doc_id} (etag: {remote_etag})")]
    SyncConflict { doc_id: String, remote_etag: String },

    #[error("Memory budget exceeded: requested {requested_bytes} B > ceiling {ceiling_bytes} B")]
    OomBudgetExceeded {
        requested_bytes: u64,
        ceiling_bytes: u64,
    },

    #[error("Invalid argument: {detail}")]
    InvalidArgument { detail: String },
}

impl From<InkCoreError> for ColdCoreError {
    fn from(value: InkCoreError) -> Self {
        match value {
            InkCoreError::StorageIo { detail } => Self::StorageIo { detail },
            InkCoreError::CorruptPackage { detail } => Self::CorruptPackage { detail },
            InkCoreError::UnsupportedMinReader { required, current } => {
                Self::UnsupportedMinReader { required, current }
            }
            InkCoreError::IntegrityMismatch {
                expected_strokes,
                actual_strokes,
            } => Self::IntegrityMismatch {
                expected_strokes,
                actual_strokes,
            },
            InkCoreError::CryptoAuthFailed => Self::CryptoAuthFailed,
            InkCoreError::CrdtMergeError { detail } => Self::CrdtMergeError { detail },
            InkCoreError::SyncConflict {
                doc_id,
                remote_etag,
            } => Self::SyncConflict {
                doc_id,
                remote_etag,
            },
            InkCoreError::OomBudgetExceeded {
                requested_bytes,
                ceiling_bytes,
            } => Self::OomBudgetExceeded {
                requested_bytes,
                ceiling_bytes,
            },
            InkCoreError::InvalidArgument { detail } => Self::InvalidArgument { detail },
        }
    }
}

impl From<StorageError> for ColdCoreError {
    fn from(value: StorageError) -> Self {
        Self::from(InkCoreError::from(value))
    }
}

impl From<DocError> for ColdCoreError {
    fn from(value: DocError) -> Self {
        Self::from(InkCoreError::from(value))
    }
}

impl From<CodecError> for ColdCoreError {
    fn from(value: CodecError) -> Self {
        Self::from(InkCoreError::from(value))
    }
}

/// Workspace document metadata exported via `UniFFI` (`CONTRACTS.md` §4.1).
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct DocumentMetaRecord {
    pub doc_id: String,
    pub title: String,
    pub folder_id: Option<String>,
    pub order_key: String,
    pub page_count: u32,
    pub stroke_count: u64,
    pub is_vault_encrypted: bool,
    pub is_favorite: bool,
    pub trashed_at_ms: Option<i64>,
    pub created_unix_ms: i64,
    pub updated_unix_ms: i64,
}

/// Workspace folder metadata exported via `UniFFI` (`CONTRACTS.md` §4.1).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FolderMetaRecord {
    pub folder_id: String,
    pub parent_id: Option<String>,
    pub name: String,
    pub order_key: String,
    pub color_hex: String,
    pub icon_name: String,
    pub trashed_at_ms: Option<i64>,
}

/// Persisted stroke point exported via `UniFFI` (`CONTRACTS.md` §4.1).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct StrokePointRecord {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub force: f32,
    pub tilt_packed: u32,
    pub dt_micros: u32,
}

/// Persisted page stroke exported via `UniFFI` (`CONTRACTS.md` §4.1).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PageStrokeRecord {
    pub stroke_id_lo: u64,
    pub stroke_id_hi: u64,
    pub layer_id: u32,
    pub brush_blob: Vec<u8>,
    pub created_at_ms: i64,
    pub shape_flags: u8,
    pub points: Vec<StrokePointRecord>,
}

/// Content-addressed PDF page pointer exported via `UniFFI` (`CONTRACTS.md` §4.1).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PdfPagePointer {
    pub pdf_hash: String,
    pub page_index: u32,
}

/// Page metadata exported via `UniFFI` (`CONTRACTS.md` §4.1).
#[derive(Clone, PartialEq, uniffi::Record)]
pub struct PageMetaRecord {
    pub page_id: String,
    pub doc_id: String,
    pub order_key: String,
    pub width_pt: f32,
    pub height_pt: f32,
    pub rotation_deg: u16,
    pub template_spec_json: String,
    pub pdf_pointer: Option<PdfPagePointer>,
    pub drawing_revision: u64,
    pub ocr_dirty: bool,
}

/// Workspace metadata store backed by `<workspace_dir>/meta.sqlite` (`CONTRACTS.md` §4.2–§4.3).
#[derive(uniffi::Object)]
pub struct WorkspaceStore {
    vault: Arc<WorkspaceVault>,
    engine: Mutex<StorageEngine>,
}

#[uniffi::export]
#[allow(clippy::needless_pass_by_value)]
impl WorkspaceStore {
    /// Opens or initializes `<workspace_dir>/meta.sqlite`.
    #[uniffi::constructor]
    pub fn open(workspace_dir: String) -> Result<Arc<Self>, ColdCoreError> {
        let (dir, engine) = open_workspace_db(&workspace_dir)?;
        Ok(Arc::new(Self {
            vault: WorkspaceVault::shared(&dir, &engine)?,
            engine: Mutex::new(engine),
        }))
    }

    pub fn list_folders(
        &self,
        include_trashed: bool,
    ) -> Result<Vec<FolderMetaRecord>, ColdCoreError> {
        let guard = lock_or_err(&self.engine)?;
        let mut queue = VecDeque::from([None::<String>]);
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        while let Some(parent) = queue.pop_front() {
            for row in guard.list_folders(parent.as_deref(), include_trashed)? {
                if seen.insert(row.id.clone()) {
                    queue.push_back(Some(row.id.clone()));
                    out.push(folder_row_to_meta(row));
                }
            }
        }
        Ok(out)
    }

    pub fn list_documents(
        &self,
        include_trashed: bool,
    ) -> Result<Vec<DocumentMetaRecord>, ColdCoreError> {
        let mut vault = self.vault.enter()?;
        let guard = lock_or_err(&self.engine)?;
        let mut rows = guard.list_documents(None, SortBy::CustomOrderKey, false, false, None)?;
        if include_trashed {
            rows.extend(guard.list_trashed_documents()?);
        }
        let mut seen = HashSet::with_capacity(rows.len());
        let mut out = Vec::with_capacity(rows.len());
        for mut row in rows {
            if seen.insert(row.id.clone()) {
                self.vault.title(&mut vault, &mut row);
                let strokes = sum_storage_stroke_count(&guard, &row.id)?;
                let pages = u32::try_from(row.page_count).unwrap_or(0);
                out.push(make_doc_meta(row, pages, strokes));
            }
        }
        drop(guard);
        self.vault.finish(&mut vault, Ok(out))
    }

    pub fn create_folder(
        &self,
        name: String,
        parent_id: Option<String>,
        color_hex: String,
    ) -> Result<FolderMetaRecord, ColdCoreError> {
        if name.trim().is_empty() {
            return Err(invalid_arg("folder name must not be empty"));
        }
        let mut guard = lock_or_err(&self.engine)?;
        if let Some(ref pid) = parent_id {
            if guard.get_folder(pid)?.is_none() {
                return Err(invalid_arg(format!("parent folder not found: '{pid}'")));
            }
        }
        let mut new_folder = NewFolder::new(generate_ulid(), parent_id, name);
        new_folder.color_hex = color_hex;
        Ok(folder_row_to_meta(guard.create_folder(&new_folder)?))
    }

    pub fn soft_delete_folder(&self, folder_id: String) -> Result<(), ColdCoreError> {
        lock_or_err(&self.engine)?.soft_delete_folder(&folder_id, MetaDatabase::now_unix_ms())?;
        Ok(())
    }

    pub fn restore_folder(&self, folder_id: String) -> Result<(), ColdCoreError> {
        lock_or_err(&self.engine)?.restore_folder(&folder_id, MetaDatabase::now_unix_ms())?;
        Ok(())
    }

    pub fn reorder_folder(
        &self,
        folder_id: String,
        prev_order_key: Option<String>,
        next_order_key: Option<String>,
    ) -> Result<String, ColdCoreError> {
        Ok(lock_or_err(&self.engine)?.reorder_folder(
            &folder_id,
            prev_order_key.as_deref(),
            next_order_key.as_deref(),
        )?)
    }

    pub fn update_title(&self, doc_id: String, new_title: String) -> Result<(), ColdCoreError> {
        self.rename(&doc_id, &new_title)
    }

    pub fn move_documents_batch(
        &self,
        doc_ids: Vec<String>,
        target_folder_id: Option<String>,
    ) -> Result<u64, ColdCoreError> {
        let moved = lock_or_err(&self.engine)?
            .move_documents_batch(&doc_ids, target_folder_id.as_deref())?;
        Ok(moved as u64)
    }

    pub fn reorder_document(
        &self,
        doc_id: String,
        prev_order_key: Option<String>,
        next_order_key: Option<String>,
    ) -> Result<String, ColdCoreError> {
        Ok(lock_or_err(&self.engine)?.reorder_document(
            &doc_id,
            prev_order_key.as_deref(),
            next_order_key.as_deref(),
        )?)
    }

    pub fn set_favorite(&self, doc_id: String, is_favorite: bool) -> Result<(), ColdCoreError> {
        lock_or_err(&self.engine)?.set_favorite(&doc_id, is_favorite)?;
        Ok(())
    }

    pub fn soft_delete_document(&self, doc_id: String) -> Result<(), ColdCoreError> {
        lock_or_err(&self.engine)?.soft_delete_document(&doc_id, MetaDatabase::now_unix_ms())?;
        Ok(())
    }

    pub fn delete_trashed_documents(&self, doc_ids: Vec<String>) -> Result<(), ColdCoreError> {
        self.vault.delete_from_trash(|| {
            Ok(lock_or_err(&self.engine)?.delete_trashed_documents(&doc_ids)?)
        })
    }

    pub fn purge_expired_trash(&self) -> Result<(), ColdCoreError> {
        self.vault.delete_from_trash(|| {
            Ok(lock_or_err(&self.engine)?.purge_expired_trash(MetaDatabase::now_unix_ms())?)
        })
    }

    pub fn restore_document(&self, doc_id: String) -> Result<(), ColdCoreError> {
        lock_or_err(&self.engine)?.restore_document(&doc_id, MetaDatabase::now_unix_ms())?;
        Ok(())
    }
}

// Hold the same stripe across the disk generation check and manifest swap in
// every session. Aliases of a workspace must also serialize the same document.
fn document_gate(id: &str) -> std::sync::MutexGuard<'static, ()> {
    static GATES: [Mutex<()>; 64] = [const { Mutex::new(()) }; 64];
    static HASH: OnceLock<std::collections::hash_map::RandomState> = OnceLock::new();
    let key = HASH.get_or_init(Default::default).hash_one(id);
    // The gate holds no data, so a panic in one save must not lock out every note of the stripe.
    GATES[(key as usize) % GATES.len()]
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TemplateApplyScope {
    CurrentPage,
    AllPages,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UndoSummaryRecord {
    pub can_undo: bool,
    pub can_redo: bool,
    pub undo_depth: u32,
    pub redo_depth: u32,
    pub last_action_tag: Option<String>,
}

#[derive(Debug, Default)]
struct TemplateHistory {
    engine: UndoEngine,
    actor: u64,
    seq: u64,
}

impl TemplateHistory {
    fn summary(&self, changed: bool) -> UndoSummaryRecord {
        UndoSummaryRecord {
            can_undo: self.engine.can_undo(),
            can_redo: self.engine.can_redo(),
            undo_depth: u32::try_from(self.engine.undo_depth()).unwrap_or(u32::MAX),
            redo_depth: u32::try_from(self.engine.redo_depth()).unwrap_or(u32::MAX),
            last_action_tag: changed.then(|| "PageEdit".to_owned()),
        }
    }
}

struct OpenDocumentState {
    verified_pdfs: pdf::VerifiedPdfs,
    pending_default: Option<TemplateValue>,
    template_history: HashMap<String, TemplateHistory>,
    package_dir: PathBuf,
    active_generation: u64,
    basenote: BaseNoteMeta,
    pages: HashMap<String, PageRecord>,
    pending_strokes: HashMap<String, Vec<PageStrokeRecord>>,
    // A present key with no value explicitly clears the legacy SQLite override.
    pending_templates: HashMap<String, Option<TemplateValue>>,
    needs_storage_reconcile: bool,
}

/// Document persistence session backed by `.lnote` packages and `<workspace_dir>/meta.sqlite`
/// (`CONTRACTS.md` §4.2–§4.3).
#[derive(uniffi::Object)]
pub struct DocumentSession {
    workspace_dir: PathBuf,
    recovery_dir: PathBuf,
    storage: Mutex<StorageEngine>,
    vault: Arc<WorkspaceVault>,
    sessions: Arc<Sessions>,
}

#[uniffi::export]
#[allow(clippy::needless_pass_by_value)]
impl DocumentSession {
    /// Opens a `DocumentSession` sharing `<workspace_dir>/meta.sqlite` and `.recovery/`.
    #[uniffi::constructor]
    pub fn open(workspace_dir: String) -> Result<Arc<Self>, ColdCoreError> {
        let (dir, engine) = open_workspace_db(&workspace_dir)?;
        let recovery_dir = dir.join(".recovery");
        let vault = WorkspaceVault::shared(&dir, &engine)?;
        let sessions = Arc::new(Sessions::default());
        vault.register(&sessions)?;
        Ok(Arc::new(Self {
            workspace_dir: dir,
            recovery_dir,
            storage: Mutex::new(engine),
            vault,
            sessions,
        }))
    }

    pub fn create_document(
        &self,
        title: String,
        folder_id: Option<String>,
    ) -> Result<DocumentMetaRecord, ColdCoreError> {
        self.create_note(&title, folder_id, None, None)
    }

    pub fn create_document_with_template(
        &self,
        title: String,
        folder_id: Option<String>,
        template_spec_json: String,
        in_vault: bool,
    ) -> Result<DocumentMetaRecord, ColdCoreError> {
        let spec = parse_template(&template_spec_json)?;
        let value = spec
            .validated_value()
            .map_err(|_| invalid_arg("invalid template"))?;
        let template = Some((spec.paper_size.dimensions_pt(spec.orientation), value));
        if in_vault {
            self.vault
                .create_note(|keys| self.create_note(&title, folder_id, template, Some(keys)))
        } else {
            self.create_note(&title, folder_id, template, None)
        }
    }
}

fn parse_template(json: &str) -> Result<PaperTemplateSpec, ColdCoreError> {
    PaperTemplateSpec::from_json(json).map_err(|_| invalid_arg("invalid template JSON"))
}

impl DocumentSession {
    fn create_note(
        &self,
        title: &str,
        folder_id: Option<String>,
        template: Option<((f32, f32), TemplateValue)>,
        keys: Option<&mut VaultSession>,
    ) -> Result<DocumentMetaRecord, ColdCoreError> {
        if title.trim().is_empty() {
            return Err(invalid_arg("document title must not be empty"));
        }
        let (doc_id, rel_path, pkg_dir) = {
            let guard = lock_or_err(&self.storage)?;
            if let Some(ref fid) = folder_id {
                if guard.get_folder(fid)?.is_none() {
                    return Err(invalid_arg(format!("folder not found: '{fid}'")));
                }
            }
            reserve_package_dir(&self.workspace_dir, &guard, generate_ulid)?
        };

        let page_id = generate_ulid();
        let now_ms = MetaDatabase::now_unix_ms();
        let (mut first_page, mut basenote) =
            make_initial_page_and_base(&doc_id, &page_id, title, folder_id.clone(), now_ms);
        if let Some(((width, height), value)) = template {
            first_page.width_pt = width;
            first_page.height_pt = height;
            basenote.default_template = value;
        }
        let persist_res: Result<_, ColdCoreError> = (|| {
            let stored_title = if keys.is_some() { PLACEHOLDER } else { title };
            let mut new = NewDocument::new(&doc_id, folder_id, stored_title, &rel_path);
            let manifest = if let Some(keys) = keys {
                new.is_locked = true;
                new.vault_key_id = Some("v1".into());
                let mut package = keys.new_package(&pkg_dir, &doc_id)?;
                let m = package.save(&basenote, std::slice::from_ref(&first_page), &[], &[])?;
                basenote = package.base()?;
                m
            } else {
                LnotePackager::create_empty(&pkg_dir, &basenote, &first_page)?
            };
            let mut row = lock_or_err(&self.storage)?.create_document_with_page(
                &new,
                &page_to_storage_row(&doc_id, &first_page, LEXO_INITIAL.to_owned(), now_ms),
            )?;
            title.clone_into(&mut row.title);
            Ok((manifest, row))
        })();
        let (manifest, doc_row) = match persist_res {
            Ok(created) => created,
            Err(err) => {
                // The directory was reserved above, so nothing in it belongs to anyone else.
                let _ = fs::remove_dir_all(&pkg_dir);
                return Err(err);
            }
        };

        basenote.order_key.clone_from(&doc_row.order_key);
        let state = OpenDocumentState {
            verified_pdfs: Default::default(),
            package_dir: pkg_dir,
            active_generation: manifest.active_generation.unwrap_or(1),
            basenote,
            pages: HashMap::from([(page_id, first_page)]),
            pending_strokes: HashMap::new(),
            pending_templates: HashMap::new(),
            pending_default: None,
            template_history: HashMap::new(),
            needs_storage_reconcile: false,
        };
        lock_or_err(&self.sessions)?.insert(doc_id, Arc::new(Mutex::new(state)));
        let page_count = u32::try_from(doc_row.page_count).unwrap_or(1);
        Ok(make_doc_meta(doc_row, page_count, 0))
    }
}

#[uniffi::export]
#[allow(clippy::needless_pass_by_value)]
impl DocumentSession {
    pub fn open_document(&self, doc_id: String) -> Result<DocumentMetaRecord, ColdCoreError> {
        self.vault
            .document(&doc_id, |keys| self.open_document_inner(&doc_id, keys))
    }

    pub fn list_pages(&self, doc_id: String) -> Result<Vec<PageMetaRecord>, ColdCoreError> {
        self.vault
            .document(&doc_id, |_| self.list_pages_inner(&doc_id))
    }

    pub fn read_page_strokes(
        &self,
        doc_id: String,
        page_id: String,
    ) -> Result<Vec<PageStrokeRecord>, ColdCoreError> {
        self.vault.document(&doc_id, |keys| {
            self.read_page_strokes_inner(&doc_id, &page_id, keys)
        })
    }

    pub fn write_page_strokes(
        &self,
        doc_id: String,
        page_id: String,
        strokes: Vec<PageStrokeRecord>,
    ) -> Result<(), ColdCoreError> {
        self.vault.document(&doc_id, |_| {
            self.write_page_strokes_inner(&doc_id, page_id, strokes)
        })
    }

    pub fn apply_template(
        &self,
        doc_id: String,
        page_id: String,
        scope: TemplateApplyScope,
        template_spec_json: String,
        actor_id: String,
    ) -> Result<UndoSummaryRecord, ColdCoreError> {
        self.vault.document(&doc_id, |_| {
            self.apply_template_inner(&doc_id, &page_id, scope, &template_spec_json, actor_id)
        })
    }

    /// Undoes only template edits recorded for this actor in this session.
    /// Swift owns stroke undo. This bridge never changes ink.
    pub fn undo_scoped(
        &self,
        doc_id: String,
        actor_id: String,
    ) -> Result<UndoSummaryRecord, ColdCoreError> {
        self.vault.document(&doc_id, |_| {
            self.step_template_history(&doc_id, &actor_id, false)
        })
    }

    /// Redoes one session-local template edit. Stroke history stays in Swift.
    pub fn redo_scoped(
        &self,
        doc_id: String,
        actor_id: String,
    ) -> Result<UndoSummaryRecord, ColdCoreError> {
        self.vault.document(&doc_id, |_| {
            self.step_template_history(&doc_id, &actor_id, true)
        })
    }

    /// Forgets the page strokes and paper templates that were changed but not saved. The next read
    /// comes from the disk, which stays untouched. Template undo steps are cleared only when
    /// unsaved template edits are discarded.
    pub fn discard_pending_changes(&self, doc_id: String) -> Result<(), ColdCoreError> {
        self.vault
            .document(&doc_id, |_| self.discard_pending_changes_inner(&doc_id))
    }

    pub fn save_document_atomic(&self, doc_id: String) -> Result<u64, ColdCoreError> {
        self.vault.document(&doc_id, |keys| {
            self.save_document_atomic_inner(&doc_id, keys)
        })
    }
}

impl DocumentSession {
    fn open_document_inner(
        &self,
        doc_id: &str,
        keys: Option<&mut VaultSession>,
    ) -> Result<DocumentMetaRecord, ColdCoreError> {
        if doc_id.trim().is_empty() {
            return Err(invalid_arg("doc_id must not be empty"));
        }
        let _gate = document_gate(doc_id);
        let mut doc_row = self.document_row(doc_id)?;

        let pkg_dir = resolve_package_dir(&self.workspace_dir, &doc_row.package_rel_path)?;
        let manifest = LnotePackager::open_manifest(&pkg_dir)?;
        let mut package = vault::package(
            keys,
            &pkg_dir,
            doc_id,
            doc_row.is_locked,
            manifest.encrypted_vault,
        )?;
        let basenote = vault::base(&mut package, &pkg_dir)?;
        if manifest.document_id != doc_id || basenote.document_id != doc_id {
            return Err(corrupt_pkg(format!("document id mismatch for '{doc_id}'")));
        }
        let pages = load_and_validate_pages(&pkg_dir, &basenote, &mut package, |_| None)?;
        let active_generation = manifest.active_generation.unwrap_or(0);
        let page_count = u32::try_from(basenote.page_order.len()).unwrap_or(0);
        let stroke_count = basenote.stroke_count_before_saving;
        // A save may have reached the disk but not SQLite. The package is right in that case, and
        // a busy database must not keep the note closed: the next save tries again.
        let needs_storage_reconcile = self.sync_stale_pages(doc_id, &basenote, &pages).is_err();
        if !needs_storage_reconcile {
            doc_row = self.document_row(doc_id)?;
        }
        if package.is_some() {
            doc_row.title.clone_from(&basenote.title);
        }
        let mut new_state = OpenDocumentState {
            verified_pdfs: Default::default(),
            package_dir: pkg_dir,
            active_generation,
            basenote,
            pages,
            pending_strokes: HashMap::new(),
            pending_templates: HashMap::new(),
            pending_default: None,
            template_history: HashMap::new(),
            needs_storage_reconcile,
        };
        let mut sessions = lock_or_err(&self.sessions)?;
        if let Some(existing) = sessions.get(doc_id).cloned() {
            drop(sessions);
            let mut state = lock_or_err(&existing)?;
            if state.pending_strokes.is_empty() && state.pending_templates.is_empty() {
                if state.active_generation == active_generation {
                    new_state.template_history = std::mem::take(&mut state.template_history);
                }
                *state = new_state;
            } else if state.active_generation != active_generation {
                return Err(ColdCoreError::SyncConflict {
                    doc_id: doc_id.into(),
                    remote_etag: active_generation.to_string(),
                });
            } else {
                state.needs_storage_reconcile |= needs_storage_reconcile;
            }
        } else {
            sessions.insert(doc_id.into(), Arc::new(Mutex::new(new_state)));
        }
        Ok(make_doc_meta(doc_row, page_count, stroke_count))
    }

    fn list_pages_inner(&self, doc_id: &str) -> Result<Vec<PageMetaRecord>, ColdCoreError> {
        let doc_lock = self.get_open_doc_lock(doc_id)?;
        let state = lock_or_err(&doc_lock)?;
        let storage_pages: HashMap<String, PageRow> = lock_or_err(&self.storage)?
            .list_pages(doc_id)?
            .into_iter()
            .map(|p| (p.id.clone(), p))
            .collect();
        let ranks = LexoRank::generate_balanced(state.basenote.page_order.len());
        state
            .basenote
            .page_order
            .iter()
            .enumerate()
            .map(|(idx, pid)| {
                let page = state
                    .pages
                    .get(pid)
                    .ok_or_else(|| corrupt_pkg(format!("missing page '{pid}'")))?;
                let row = storage_pages.get(pid);
                let order_key = row
                    .map(|r| r.order_key.clone())
                    .or_else(|| ranks.get(idx).map(|r| r.as_str().to_owned()))
                    .unwrap_or_else(|| LEXO_INITIAL.to_owned());
                Ok(PageMetaRecord {
                    page_id: pid.clone(),
                    doc_id: doc_id.to_owned(),
                    order_key,
                    width_pt: page.width_pt,
                    height_pt: page.height_pt,
                    rotation_deg: page.rotation_deg,
                    template_spec_json: state.page_template_json(page, row),
                    pdf_pointer: page.pdf_pointer.as_ref().map(|p| PdfPagePointer {
                        pdf_hash: p.pdf_hash.clone(),
                        page_index: p.page_index,
                    }),
                    drawing_revision: state
                        .basenote
                        .page_generations
                        .get(pid)
                        .copied()
                        .unwrap_or(state.active_generation),
                    ocr_dirty: row.map_or(page.ocr_dirty, |r| r.ocr_dirty),
                })
            })
            .collect()
    }

    fn read_page_strokes_inner(
        &self,
        doc_id: &str,
        page_id: &str,
        keys: Option<&mut VaultSession>,
    ) -> Result<Vec<PageStrokeRecord>, ColdCoreError> {
        let doc_lock = self.get_open_doc_lock(doc_id)?;
        let state = lock_or_err(&doc_lock)?;
        if !state.basenote.page_order.iter().any(|id| id == page_id) {
            return Err(invalid_arg(format!("page '{page_id}' not in document")));
        }
        if let Some(pending) = state.pending_strokes.get(page_id) {
            return Ok(pending.clone());
        }
        let mut package = keys
            .map(|keys| keys.open_package(&state.package_dir, doc_id))
            .transpose()?;
        read_page_strokes_from_disk(
            &state.package_dir,
            page_id,
            MAX_PAGE_STROKE_BYTES,
            &mut package,
        )
    }

    fn write_page_strokes_inner(
        &self,
        doc_id: &str,
        page_id: String,
        strokes: Vec<PageStrokeRecord>,
    ) -> Result<(), ColdCoreError> {
        let doc_lock = self.get_open_doc_lock(doc_id)?;
        let mut state = lock_or_err(&doc_lock)?;
        if !state.basenote.page_order.iter().any(|id| id == &page_id) {
            return Err(invalid_arg(format!("page '{page_id}' not in document")));
        }
        let page = state
            .pages
            .get(&page_id)
            .ok_or_else(|| corrupt_pkg(format!("missing page '{page_id}'")))?;
        validate_page_strokes_for_write(&strokes, &parse_page_layers(page)?)?;
        // Never accept a page that could not be read back.
        let bytes = strokes.iter().fold(0u64, |sum, s| {
            sum.saturating_add(stroke_bytes(s.points.len()))
        });
        check_budget(bytes, MAX_PAGE_STROKE_BYTES)?;
        state.pending_strokes.insert(page_id, strokes);
        Ok(())
    }

    fn apply_template_inner(
        &self,
        doc_id: &str,
        page_id: &str,
        scope: TemplateApplyScope,
        template_spec_json: &str,
        actor_id: String,
    ) -> Result<UndoSummaryRecord, ColdCoreError> {
        let spec = parse_template(template_spec_json)?;
        let doc_lock = self.get_open_doc_lock(doc_id)?;
        let mut state = lock_or_err(&doc_lock)?;
        if actor_id.trim().is_empty() || !state.pages.contains_key(page_id) {
            return Err(invalid_arg("invalid actor or page"));
        }
        let rows: HashMap<_, _> = lock_or_err(&self.storage)?
            .list_pages(doc_id)?
            .into_iter()
            .map(|row| (row.id.clone(), row))
            .collect();
        let mut base = state.basenote.clone();
        base.default_template = state.default_template().clone();
        let mut pages = Vec::new();
        for pid in &base.page_order {
            if scope == TemplateApplyScope::CurrentPage && pid != page_id {
                continue;
            }
            let mut page = state
                .pages
                .get(pid)
                .ok_or_else(|| corrupt_pkg("missing page"))?
                .clone();
            if page.pdf_pointer.is_none() {
                page.template_override = state.page_override(&page, rows.get(pid));
            }
            pages.push(page);
        }
        let target = match scope {
            TemplateApplyScope::CurrentPage => StorageScope::CurrentPage,
            TemplateApplyScope::AllPages => StorageScope::AllPages,
        };
        let change = TemplateEngine::apply(&mut base, &mut pages, page_id, target, &spec)
            .map_err(|_| invalid_arg("invalid template or target"))?;
        let (old_default, mut old_pages) = change.into_previous_values();
        let mut default_change = old_default.map(|old| (old, base.default_template.clone()));
        let timestamp = base.updated_hlc;
        // Actor numbers and sequence numbers are local to this open document.
        let actor = state.template_history.len() as u64 + 1;
        let history = state
            .template_history
            .entry(actor_id)
            .or_insert_with(|| TemplateHistory {
                actor,
                ..TemplateHistory::default()
            });
        let mut commands = Vec::with_capacity(old_pages.len());
        let mut bytes = 0_u64;
        for page in &pages {
            if let Some(before) = old_pages.remove(&page.id) {
                let cmd = UndoCommand::SetPageTemplate {
                    op_id: OpId {
                        timestamp,
                        actor_id: history.actor,
                        seq: history.seq + commands.len() as u64 + 1,
                    },
                    page_id: page.id.clone(),
                    before,
                    after: page.template_override.clone(),
                    default_change: default_change.take(),
                };
                bytes = bytes.saturating_add(cmd.estimated_metadata_bytes() as u64);
                commands.push(cmd);
            }
        }
        check_budget(bytes, SINGLE_TX_HARD_CAP_BYTES as u64)?;
        history
            .engine
            .begin_transaction(timestamp, TransactionLabel::PageEdit)?;
        let count = commands.len() as u64;
        for cmd in commands {
            history.engine.push_command(cmd)?;
        }
        history.engine.commit_transaction()?;
        history.seq += count;
        let summary = history.summary(true);
        if scope == TemplateApplyScope::AllPages {
            state.pending_default = Some(base.default_template);
        }
        for page in pages.into_iter().filter(|p| p.pdf_pointer.is_none()) {
            state
                .pending_templates
                .insert(page.id, page.template_override);
        }
        Ok(summary)
    }

    fn discard_pending_changes_inner(&self, doc_id: &str) -> Result<(), ColdCoreError> {
        let doc_lock = self.get_open_doc_lock(doc_id)?;
        let mut state = lock_or_err(&doc_lock)?;
        state.pending_strokes = HashMap::new();
        if !state.pending_templates.is_empty() || state.pending_default.is_some() {
            state.pending_templates = HashMap::new();
            state.pending_default = None;
            state.template_history = HashMap::new();
        }
        Ok(())
    }

    fn updated_base(
        &self,
        doc_id: &str,
        state: &OpenDocumentState,
        disk_title: String,
        now_ms: i64,
    ) -> Result<BaseNoteMeta, ColdCoreError> {
        let doc_row = self.document_row(doc_id)?;
        let mut updated_base = state.basenote.clone();
        updated_base.default_template = state.default_template().clone();
        if doc_row.is_locked != state.basenote.is_locked {
            return Err(corrupt_pkg("vault flag mismatch"));
        }
        updated_base.title = if doc_row.is_locked {
            disk_title
        } else {
            doc_row.title
        };
        updated_base.folder_id = doc_row.folder_id;
        updated_base.order_key = doc_row.order_key;
        updated_base.is_locked = doc_row.is_locked;
        let now_u64 = u64::try_from(now_ms).unwrap_or(0);
        if now_u64 > updated_base.updated_hlc.wall_ms {
            updated_base.updated_hlc.wall_ms = now_u64;
            updated_base.updated_hlc.logical = 0;
        } else {
            updated_base.updated_hlc.logical = updated_base.updated_hlc.logical.saturating_add(1);
        }

        Ok(updated_base)
    }

    fn save_document_atomic_inner(
        &self,
        doc_id: &str,
        keys: Option<&mut VaultSession>,
    ) -> Result<u64, ColdCoreError> {
        let _gate = document_gate(doc_id);
        let doc_lock = self.get_open_doc_lock(doc_id)?;
        let mut state = lock_or_err(&doc_lock)?;
        let disk_manifest = LnotePackager::open_manifest(&state.package_dir)?;
        let mut package = vault::package(
            keys,
            &state.package_dir,
            doc_id,
            state.basenote.is_locked,
            disk_manifest.encrypted_vault,
        )?;
        let disk_base = vault::base(&mut package, &state.package_dir)?;
        if disk_base.document_id != doc_id {
            return Err(corrupt_pkg("basenote document id mismatch"));
        }
        if disk_manifest.document_id != doc_id {
            return Err(corrupt_pkg(format!("manifest id mismatch for '{doc_id}'")));
        }
        let disk_gen = disk_manifest.active_generation.unwrap_or(0);
        if disk_gen != state.active_generation {
            return Err(ColdCoreError::SyncConflict {
                doc_id: doc_id.into(),
                remote_etag: disk_gen.to_string(),
            });
        }
        if state.needs_storage_reconcile {
            self.reconcile_storage_from_disk(doc_id, &mut state, disk_gen, &mut package)?;
        }

        let now_ms = MetaDatabase::now_unix_ms();
        let mut updated_base = self.updated_base(doc_id, &state, disk_base.title, now_ms)?;
        state.stage_legacy_templates(lock_or_err(&self.storage)?.list_pages(doc_id)?);
        let (mut dirty_pages, new_chunks) =
            build_dirty_pages_and_chunks(&state, now_ms, &mut package)?;
        let dirty_by_id: HashMap<&str, &PageRecord> =
            dirty_pages.iter().map(|p| (p.id.as_str(), p)).collect();
        let total_strokes = updated_base.page_order.iter().try_fold(0u64, |acc, pid| {
            let p = dirty_by_id
                .get(pid.as_str())
                .copied()
                .or_else(|| state.pages.get(pid))
                .ok_or_else(|| corrupt_pkg(format!("missing page '{pid}'")))?;
            Ok::<u64, ColdCoreError>(acc.saturating_add(u64::from(p.total_stroke_count())))
        })?;
        updated_base.stroke_count_before_saving = total_strokes;

        let save = if let Some(p) = &mut package {
            p.save(&updated_base, &dirty_pages, &new_chunks, &[])
        } else {
            LnotePackager::save_dirty_pages(
                &state.package_dir,
                &updated_base,
                &dirty_pages,
                &new_chunks,
                &self.recovery_dir,
            )
        };
        let manifest = match save {
            Ok(m) => m,
            Err(err) => {
                if let Ok(committed) = LnotePackager::open_manifest(&state.package_dir) {
                    let current = committed.active_generation.unwrap_or(0);
                    if current > disk_gen {
                        state.active_generation = current;
                        state.needs_storage_reconcile = true;
                    }
                }
                return Err(err.into());
            }
        };

        state.active_generation = manifest.active_generation.unwrap_or(0);
        // Sealed chunks are addressed by the digest of their ciphertext.
        state.needs_storage_reconcile = true;
        if let Some(p) = &mut package {
            for page in &mut dirty_pages {
                *page = p.page(&page.id)?;
            }
        }
        let saved_base = self.verify_and_sync_after_swap(
            doc_id,
            &state,
            &dirty_pages.iter().map(|p| (p.id.as_str(), p)).collect(),
            total_strokes,
            now_ms,
            &mut package,
        )?;
        let new_gen = state.active_generation;
        state.basenote = saved_base;
        for page in dirty_pages {
            state.pages.insert(page.id.clone(), page);
        }
        state.pending_default = None;
        state.pending_templates.clear();
        state.pending_strokes.clear();
        state.pending_strokes.shrink_to_fit();
        state.needs_storage_reconcile = false;
        Ok(new_gen)
    }
}

impl DocumentSession {
    fn step_template_history(
        &self,
        doc_id: &str,
        actor_id: &str,
        redo: bool,
    ) -> Result<UndoSummaryRecord, ColdCoreError> {
        if actor_id.trim().is_empty() {
            return Err(invalid_arg("actor must not be empty"));
        }
        let doc_lock = self.get_open_doc_lock(doc_id)?;
        let mut state = lock_or_err(&doc_lock)?;
        let Some(history) = state.template_history.get(actor_id) else {
            return Ok(UndoSummaryRecord::default());
        };
        if (redo && !history.engine.can_redo()) || (!redo && !history.engine.can_undo()) {
            return Ok(history.summary(false));
        }
        // Project only metadata into the undo engine. Neither chunks nor pending strokes are read.
        let mut doc = InMemoryDocument {
            default_template: state.default_template().clone(),
            pages: state
                .pages
                .values()
                .map(|page| InMemoryPage {
                    page_id: page.id.clone(),
                    order_key: String::new(),
                    meta: page.clone(),
                    layers: Vec::new(),
                    attachments: BTreeMap::new(),
                })
                .collect(),
        };
        let history = state
            .template_history
            .get_mut(actor_id)
            .ok_or_else(|| invalid_arg("missing actor"))?;
        let event = if redo {
            history.engine.redo(&mut doc)?
        } else {
            history.engine.undo(&mut doc)?
        };
        let summary = history.summary(event.is_some());
        if let Some(event) = event {
            let affected: HashSet<_> = event.affected_pages.into_iter().collect();
            for page in doc.pages {
                if affected.contains(&page.page_id) {
                    state
                        .pending_templates
                        .insert(page.page_id, page.meta.template_override);
                }
            }
            state.pending_default = Some(doc.default_template);
        }
        Ok(summary)
    }

    fn get_open_doc_lock(
        &self,
        doc_id: &str,
    ) -> Result<Arc<Mutex<OpenDocumentState>>, ColdCoreError> {
        lock_or_err(&self.sessions)?
            .get(doc_id)
            .cloned()
            .ok_or_else(|| invalid_arg(format!("document is not open: '{doc_id}'")))
    }

    fn document_row(&self, doc_id: &str) -> Result<DocumentRow, ColdCoreError> {
        lock_or_err(&self.storage)?
            .get_document(doc_id)?
            .ok_or_else(|| invalid_arg(format!("document not found: '{doc_id}'")))
    }

    /// Updates the page rows that do not match the active generation on disk.
    fn sync_stale_pages(
        &self,
        doc_id: &str,
        basenote: &BaseNoteMeta,
        pages: &HashMap<String, PageRecord>,
    ) -> Result<(), ColdCoreError> {
        let mut guard = lock_or_err(&self.storage)?;
        let rows = guard.list_pages(doc_id)?;
        // A successful save stores `edited_at_ms` as the row's time; later changes only raise it.
        let is_current = |row: &PageRow| {
            pages.get(&row.id).is_some_and(|page| {
                row.stroke_count == i64::from(page.stroke_count_before_saving)
                    && row.updated_at_ms >= page.edited_at_ms
            })
        };
        let current: HashSet<&str> = rows
            .iter()
            .filter(|row| is_current(row))
            .map(|row| row.id.as_str())
            .collect();
        if rows.len() == current.len() && current.len() == basenote.page_order.len() {
            return Ok(());
        }
        sync_storage_pages(
            &mut guard,
            doc_id,
            &basenote.page_order,
            basenote.is_locked,
            |pid| pages.get(pid),
            |pid| !current.contains(pid),
            None,
        )
    }

    fn verify_and_sync_after_swap(
        &self,
        doc_id: &str,
        state: &OpenDocumentState,
        dirty_by_id: &HashMap<&str, &PageRecord>,
        total_strokes: u64,
        now_ms: i64,
        package: &mut Option<SealedPackage<'_>>,
    ) -> Result<BaseNoteMeta, ColdCoreError> {
        let saved_base = vault::base(package, &state.package_dir)?;
        if saved_base.stroke_count_before_saving != total_strokes {
            return Err(ColdCoreError::IntegrityMismatch {
                expected_strokes: total_strokes,
                actual_strokes: saved_base.stroke_count_before_saving,
            });
        }
        let mut guard = lock_or_err(&self.storage)?;
        sync_storage_pages(
            &mut guard,
            doc_id,
            &saved_base.page_order,
            saved_base.is_locked,
            |pid| {
                dirty_by_id
                    .get(pid)
                    .copied()
                    .or_else(|| state.pages.get(pid))
            },
            |pid| dirty_by_id.contains_key(pid),
            Some(now_ms),
        )?;
        let stored_sum = sum_storage_stroke_count(&guard, doc_id)?;
        if stored_sum != total_strokes {
            return Err(ColdCoreError::IntegrityMismatch {
                expected_strokes: total_strokes,
                actual_strokes: stored_sum,
            });
        }
        Ok(saved_base)
    }

    fn reconcile_storage_from_disk(
        &self,
        doc_id: &str,
        state: &mut OpenDocumentState,
        disk_gen: u64,
        package: &mut Option<SealedPackage<'_>>,
    ) -> Result<(), ColdCoreError> {
        let disk_base = vault::base(package, &state.package_dir)?;
        if disk_base.document_id != doc_id {
            return Err(corrupt_pkg(format!("basenote id mismatch for '{doc_id}'")));
        }
        let disk_pages = load_and_validate_pages(&state.package_dir, &disk_base, package, |pid| {
            // A page that was damaged while the note is open must not block ink on the others.
            let generation = |base: &BaseNoteMeta| base.page_generations.get(pid).copied();
            state
                .pages
                .get(pid)
                .filter(|_| generation(&disk_base) == generation(&state.basenote))
                .cloned()
        })?;
        self.sync_stale_pages(doc_id, &disk_base, &disk_pages)?;
        state.active_generation = disk_gen;
        state.basenote = disk_base;
        state.pages = disk_pages;
        state.needs_storage_reconcile = false;
        Ok(())
    }

    #[cfg(test)]
    fn pending_page_count(&self, doc_id: &str) -> usize {
        self.sessions
            .lock()
            .ok()
            .and_then(|m| m.get(doc_id).cloned())
            .and_then(|d| d.lock().ok().map(|s| s.pending_strokes.len()))
            .unwrap_or(0)
    }
}

impl From<StrokePoint> for StrokePointRecord {
    fn from(p: StrokePoint) -> Self {
        let StrokePoint {
            x,
            y,
            width,
            force,
            tilt_packed,
            dt_micros,
        } = p;
        Self {
            x,
            y,
            width,
            force,
            tilt_packed,
            dt_micros,
        }
    }
}

impl From<&StrokePointRecord> for StrokePoint {
    fn from(p: &StrokePointRecord) -> Self {
        let &StrokePointRecord {
            x,
            y,
            width,
            force,
            tilt_packed,
            dt_micros,
        } = p;
        Self {
            x,
            y,
            width,
            force,
            tilt_packed,
            dt_micros,
        }
    }
}

fn invalid_arg(detail: impl Into<String>) -> ColdCoreError {
    ColdCoreError::InvalidArgument {
        detail: detail.into(),
    }
}

fn corrupt_pkg(detail: impl Into<String>) -> ColdCoreError {
    ColdCoreError::CorruptPackage {
        detail: detail.into(),
    }
}

fn lock_or_err<T>(mutex: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, ColdCoreError> {
    mutex
        .lock()
        .map_err(|_| ColdCoreError::from(StorageError::LockPoisoned))
}

fn open_workspace_db(workspace_dir: &str) -> Result<(PathBuf, StorageEngine), ColdCoreError> {
    if workspace_dir.trim().is_empty() {
        return Err(invalid_arg("workspace_dir must not be empty"));
    }
    let dir = PathBuf::from(workspace_dir);
    fs::create_dir_all(&dir).map_err(|e| ColdCoreError::StorageIo {
        detail: format!("failed to create workspace dir: {e}"),
    })?;
    let mut engine = StorageEngine::open(dir.join("meta.sqlite"))?;
    pdf::cleanup_pending_imports(&dir, &mut engine)?;
    Ok((dir, engine))
}

fn folder_row_to_meta(r: FolderRow) -> FolderMetaRecord {
    FolderMetaRecord {
        folder_id: r.id,
        parent_id: r.parent_id,
        name: r.name,
        order_key: r.order_key,
        color_hex: r.color_hex,
        icon_name: r.icon_name,
        trashed_at_ms: r.trashed_at_ms,
    }
}

fn make_doc_meta(r: DocumentRow, page_count: u32, stroke_count: u64) -> DocumentMetaRecord {
    DocumentMetaRecord {
        doc_id: r.id,
        title: r.title,
        folder_id: r.folder_id,
        order_key: r.order_key,
        page_count,
        stroke_count,
        is_vault_encrypted: r.is_locked,
        is_favorite: r.is_favorite,
        trashed_at_ms: r.trashed_at_ms,
        created_unix_ms: r.created_at_ms,
        updated_unix_ms: r.updated_at_ms,
    }
}

fn sum_storage_stroke_count(engine: &StorageEngine, doc_id: &str) -> Result<u64, ColdCoreError> {
    Ok(engine.list_pages(doc_id)?.into_iter().fold(0u64, |acc, p| {
        acc.saturating_add(u64::try_from(p.stroke_count).unwrap_or(0))
    }))
}

#[allow(clippy::default_trait_access)]
fn make_initial_page_and_base(
    doc_id: &str,
    page_id: &str,
    title: &str,
    folder_id: Option<String>,
    now_ms: i64,
) -> (PageRecord, BaseNoteMeta) {
    let layer = LayerRecord {
        id: "layer-1".to_owned(),
        name: "Layer 1".to_owned(),
        visible: true,
        locked: false,
        opacity: 1.0,
        stroke_chunk: None,
        stroke_count: 0,
    };
    let page = PageRecord {
        id: page_id.to_owned(),
        width_pt: ISO_A4_PT.width_pt,
        height_pt: ISO_A4_PT.height_pt,
        rotation_deg: 0,
        template_override: None,
        pdf_pointer: None,
        expand_margins_pt: [0.0; 4],
        layers: vec![layer],
        attachment_chunk: None,
        stroke_count_before_saving: 0,
        ocr_dirty: false,
        edited_at_ms: now_ms,
    };
    let updated_hlc = HlcTimestamp {
        wall_ms: u64::try_from(now_ms).unwrap_or(0),
        logical: 0,
        replica_id: 0,
    };
    let base = BaseNoteMeta {
        document_id: doc_id.to_owned(),
        title: title.to_owned(),
        doc_kind: DocumentKind::Notebook,
        folder_id,
        order_key: LEXO_INITIAL.to_owned(),
        cover_id: None,
        tags: Vec::new(),
        stroke_count_before_saving: 0,
        page_order: vec![page_id.to_owned()],
        page_generations: BTreeMap::from([(page_id.to_owned(), 1)]),
        default_template: Default::default(),
        thumb_file: None,
        is_locked: false,
        vault_header_chunk: None,
        scroll_bookmark: None,
        created_at_ms: now_ms,
        updated_hlc,
    };
    (page, base)
}

/// Writes the rows of new and `changed` pages and drops the rows of removed pages, all in one
/// transaction. Without `now_ms` a row gets the time its page was last edited.
fn sync_storage_pages<'a>(
    engine: &mut StorageEngine,
    doc_id: &str,
    page_order: &[String],
    sealed: bool,
    get_page: impl Fn(&str) -> Option<&'a PageRecord>,
    changed: impl Fn(&str) -> bool,
    now_ms: Option<i64>,
) -> Result<(), ColdCoreError> {
    let existing: HashMap<String, PageRow> = engine
        .list_pages(doc_id)?
        .into_iter()
        .map(|p| (p.id.clone(), p))
        .collect();
    let ranks = LexoRank::generate_balanced(page_order.len());
    let mut rows = Vec::new();
    for (idx, pid) in page_order.iter().enumerate() {
        if existing.contains_key(pid) && !changed(pid) {
            continue;
        }
        if let Some(page) = get_page(pid) {
            let key = existing
                .get(pid)
                .map(|r| r.order_key.clone())
                .or_else(|| ranks.get(idx).map(|r| r.as_str().to_owned()))
                .unwrap_or_else(|| LEXO_INITIAL.to_owned());
            let updated_at_ms = now_ms.unwrap_or(page.edited_at_ms);
            let mut row = page_to_storage_row(doc_id, page, key, updated_at_ms);
            // Repairing counters during open must not erase an unmigrated legacy template.
            if now_ms.is_none() && stored_template(page.template_override.as_ref()).is_none() {
                row.template_json = existing.get(pid).and_then(|old| old.template_json.clone());
            }
            if sealed {
                row.template_json = None;
            }
            rows.push(row);
        }
    }
    Ok(engine.sync_document_pages(doc_id, page_order, &rows)?)
}

/// Creates an empty package directory that did not exist before, under a new document ID.
fn reserve_package_dir(
    ws: &Path,
    engine: &StorageEngine,
    mut next_id: impl FnMut() -> String,
) -> Result<(String, String, PathBuf), ColdCoreError> {
    for _ in 0..32 {
        let doc_id = next_id();
        if engine.get_document(&doc_id)?.is_some() {
            continue;
        }
        let rel = format!("{doc_id}.lnote");
        let path = ws.join(&rel);
        match fs::create_dir(&path) {
            Ok(()) => return Ok((doc_id, rel, path)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(DocError::Io(err).into()),
        }
    }
    Err(ColdCoreError::StorageIo {
        detail: "failed to reserve unique .lnote package path".to_owned(),
    })
}

fn resolve_package_dir(ws: &Path, rel_path: &str) -> Result<PathBuf, ColdCoreError> {
    if rel_path.trim().is_empty()
        || rel_path.contains(['\0', ':'])
        || rel_path.starts_with(['/', '\\'])
    {
        return Err(corrupt_pkg(format!("unsafe package_rel_path '{rel_path}'")));
    }
    let mut resolved = ws.to_path_buf();
    let mut count = 0usize;
    for comp in Path::new(rel_path).components() {
        if let Component::Normal(seg) = comp {
            resolved.push(seg);
            // With no `..` and no links on the way, the path cannot leave the workspace.
            path_guard::metadata_without_links(&resolved)?;
            count += 1;
        } else {
            return Err(corrupt_pkg(format!("traversal in '{rel_path}'")));
        }
    }
    if count == 0 {
        return Err(corrupt_pkg("empty package_rel_path"));
    }
    Ok(resolved)
}

fn parse_canonical_layer_id(raw: &str) -> Result<u32, ColdCoreError> {
    let suffix = raw
        .strip_prefix("layer-")
        .ok_or_else(|| corrupt_pkg(format!("invalid layer id '{raw}'")))?;
    if suffix.is_empty()
        || !suffix.bytes().all(|b| b.is_ascii_digit())
        || (suffix.len() > 1 && suffix.starts_with('0'))
    {
        return Err(corrupt_pkg(format!("invalid layer id '{raw}'")));
    }
    suffix
        .parse::<u32>()
        .map_err(|_| corrupt_pkg(format!("layer id overflow '{raw}'")))
}

fn parse_page_layers(page: &PageRecord) -> Result<HashSet<u32>, ColdCoreError> {
    let mut ids = HashSet::with_capacity(page.layers.len());
    for layer in &page.layers {
        if !ids.insert(parse_canonical_layer_id(&layer.id)?) {
            return Err(corrupt_pkg(format!("duplicate layer id '{}'", layer.id)));
        }
    }
    Ok(ids)
}

fn load_and_validate_pages(
    pkg_dir: &Path,
    basenote: &BaseNoteMeta,
    package: &mut Option<SealedPackage<'_>>,
    known_page: impl Fn(&str) -> Option<PageRecord>,
) -> Result<HashMap<String, PageRecord>, ColdCoreError> {
    let mut pages = HashMap::with_capacity(basenote.page_order.len());
    let mut total = 0u64;
    for pid in &basenote.page_order {
        if pages.contains_key(pid) {
            return Err(corrupt_pkg(format!("duplicate page_id '{pid}'")));
        }
        let page = if let Some(p) = package {
            if let Some(page) = known_page(pid) {
                page
            } else {
                p.page(pid)?
            }
        } else {
            LnotePackager::load_page(pkg_dir, pid).or_else(|err| known_page(pid).ok_or(err))?
        };
        let _ = parse_page_layers(&page)?;
        total = total.saturating_add(u64::from(page.total_stroke_count()));
        pages.insert(pid.clone(), page);
    }
    if basenote.stroke_count_before_saving != total {
        return Err(ColdCoreError::IntegrityMismatch {
            expected_strokes: basenote.stroke_count_before_saving,
            actual_strokes: total,
        });
    }
    Ok(pages)
}

/// The template to show, or `None` for blank paper. One that cannot be read counts as none and is
/// left as it is: a bad paper pattern must never keep the ink of a note closed.
fn stored_template(value: Option<&TemplateValue>) -> Option<&TemplateValue> {
    PaperTemplateSpec::stored(value).ok().flatten()
}

fn legacy_template(row: &PageRow) -> Option<TemplateValue> {
    let value = row.template_json.as_deref()?.parse().ok()?;
    stored_template(Some(&value)).cloned()
}

impl OpenDocumentState {
    /// Moves templates that only SQLite knows into the package.
    fn stage_legacy_templates(&mut self, rows: Vec<PageRow>) {
        let mut legacy = Vec::new();
        for row in rows {
            let Some(page) = self.pages.get(&row.id) else {
                continue;
            };
            // A template-only save must not advance a PDF page's generation.
            if (page.pdf_pointer.is_some() && !self.pending_strokes.contains_key(&row.id))
                || self.pending_templates.contains_key(&row.id)
                || stored_template(page.template_override.as_ref()).is_some()
            {
                continue;
            }
            if let Some(value) = legacy_template(&row) {
                legacy.push((row.id, Some(value)));
            }
        }
        self.pending_templates.extend(legacy);
    }

    fn default_template(&self) -> &TemplateValue {
        self.pending_default
            .as_ref()
            .unwrap_or(&self.basenote.default_template)
    }

    fn page_override(&self, page: &PageRecord, row: Option<&PageRow>) -> Option<TemplateValue> {
        if let Some(pending) = self.pending_templates.get(&page.id) {
            return pending.clone();
        }
        stored_template(page.template_override.as_ref())
            .cloned()
            .or_else(|| row.and_then(legacy_template))
    }

    fn page_template_json(&self, page: &PageRecord, row: Option<&PageRow>) -> String {
        let inherited = || {
            // PDF pages never inherit the paper of the note.
            page.pdf_pointer
                .is_none()
                .then(|| stored_template(Some(self.default_template())).cloned())
                .flatten()
        };
        self.page_override(page, row)
            .or_else(inherited)
            .map_or_else(|| "{}".to_owned(), |value| value.to_string())
    }
}

fn page_to_storage_row(
    doc_id: &str,
    page: &PageRecord,
    order_key: String,
    updated_at_ms: i64,
) -> PageRow {
    PageRow {
        id: page.id.clone(),
        document_id: doc_id.to_owned(),
        order_key,
        width_pt: f64::from(page.width_pt),
        height_pt: f64::from(page.height_pt),
        rotation_deg: i32::from(page.rotation_deg),
        template_json: page.template_override.as_ref().map(ToString::to_string),
        pdf_hash: page.pdf_pointer.as_ref().map(|p| p.pdf_hash.clone()),
        pdf_page_index: page
            .pdf_pointer
            .as_ref()
            .and_then(|p| i32::try_from(p.page_index).ok()),
        stroke_count: i64::from(page.stroke_count_before_saving),
        ocr_dirty: page.ocr_dirty,
        updated_at_ms,
    }
}

fn derive_v1_brush_blob(rec: &StrokeRecord) -> Result<Vec<u8>, ColdCoreError> {
    let raw_kind = rec.brush as u8;
    let kind = EngineBrushKind::from_c_brush_kind(raw_kind)
        .filter(|k| k.is_persistent())
        .ok_or_else(|| corrupt_pkg(format!("unsupported v1 brush kind: {raw_kind}")))?;
    let mut cfg = BrushDescriptor::preset(kind).to_brush_config_c();
    cfg.rgba_packed = rec.color_rgba8;
    cfg.base_width = rec.base_width_pt;
    Ok(encode_brush_blob(&cfg).to_vec())
}

/// Memory of one stroke record with a full brush blob and `points` points.
fn stroke_bytes(points: usize) -> u64 {
    let fixed = size_of::<PageStrokeRecord>() + BRUSH_BLOB_V1_LEN;
    (fixed as u64).saturating_add((points as u64).saturating_mul(size_of::<StrokePoint>() as u64))
}

fn check_budget(requested_bytes: u64, ceiling_bytes: u64) -> Result<(), ColdCoreError> {
    if requested_bytes > ceiling_bytes {
        return Err(ColdCoreError::OomBudgetExceeded {
            requested_bytes,
            ceiling_bytes,
        });
    }
    Ok(())
}

fn read_page_strokes_from_disk(
    pkg_dir: &Path,
    page_id: &str,
    ceiling_bytes: u64,
    package: &mut Option<SealedPackage<'_>>,
) -> Result<Vec<PageStrokeRecord>, ColdCoreError> {
    let page = if let Some(p) = package {
        p.page(page_id)?
    } else {
        LnotePackager::load_page(pkg_dir, page_id)?
    };
    let _ = parse_page_layers(&page)?;
    // The counts in the page file are claims. They may refuse the page, never size a buffer.
    let claimed = u64::from(page.stroke_count_before_saving).saturating_mul(stroke_bytes(0));
    check_budget(claimed, ceiling_bytes)?;
    let mut used_bytes = 0u64;
    let mut out = Vec::new();
    for layer in &page.layers {
        let layer_id = parse_canonical_layer_id(&layer.id)?;
        let Some(ref hash) = layer.stroke_chunk else {
            if layer.stroke_count != 0 {
                return Err(ColdCoreError::IntegrityMismatch {
                    expected_strokes: u64::from(layer.stroke_count),
                    actual_strokes: 0,
                });
            }
            continue;
        };
        let raw = if let Some(p) = package {
            p.read_chunk(hash)?
        } else {
            chunk_store::read_chunk(pkg_dir, hash)?
        };
        let decoded = decode_strokes_inkb(&raw).map_err(|e| corrupt_pkg(e.to_string()))?;
        if decoded.len() as u64 != u64::from(layer.stroke_count) {
            return Err(ColdCoreError::IntegrityMismatch {
                expected_strokes: u64::from(layer.stroke_count),
                actual_strokes: decoded.len() as u64,
            });
        }
        used_bytes = decoded.iter().fold(used_bytes, |sum, rec| {
            sum.saturating_add(stroke_bytes(rec.points.len()))
        });
        check_budget(used_bytes, ceiling_bytes)?;
        out.try_reserve(decoded.len())
            .map_err(|_| ColdCoreError::OomBudgetExceeded {
                requested_bytes: used_bytes,
                ceiling_bytes,
            })?;
        for rec in decoded {
            let brush_blob = match rec.brush_blob {
                Some(blob) => blob.to_vec(),
                None => derive_v1_brush_blob(&rec)?,
            };
            let (stroke_id_lo, stroke_id_hi) = stroke_id_to_u64_pair(rec.id);
            out.push(PageStrokeRecord {
                stroke_id_lo,
                stroke_id_hi,
                layer_id,
                brush_blob,
                created_at_ms: rec.created_at_ms,
                shape_flags: rec.shape_flags,
                points: rec
                    .points
                    .into_iter()
                    .map(StrokePointRecord::from)
                    .collect(),
            });
        }
    }
    if out.len() as u64 != u64::from(page.stroke_count_before_saving) {
        return Err(ColdCoreError::IntegrityMismatch {
            expected_strokes: u64::from(page.stroke_count_before_saving),
            actual_strokes: out.len() as u64,
        });
    }
    Ok(out)
}

fn validate_brush_blob_for_write(
    blob: &[u8],
) -> Result<(DocBrushKind, BrushConfigC, [u8; BRUSH_BLOB_V1_LEN]), ColdCoreError> {
    let arr: [u8; BRUSH_BLOB_V1_LEN] = blob
        .try_into()
        .map_err(|_| invalid_arg(format!("brush_blob must be {BRUSH_BLOB_V1_LEN} bytes")))?;
    let c = decode_brush_blob(&arr).map_err(|e| invalid_arg(e.to_string()))?;
    if c.reserved != 0 || (c.flags & BRUSH_FLAGS_RESERVED_MASK) != 0 {
        return Err(invalid_arg("brush_blob has non-zero reserved bits"));
    }
    let kind = DocBrushKind::try_from(c.brush_kind)
        .map_err(|e| invalid_arg(format!("unsupported brush_kind: {e}")))?;
    let floats = [
        c.base_width,
        c.min_width_mul,
        c.max_width_mul,
        c.nib_angle_rad,
        c.nib_thin,
        c.streamline,
        c.opacity,
        c.stamp_spacing,
    ];
    if c.width_source > 4
        || c.nib_rule > 2
        || c.rotation_mode > 4
        || !floats.into_iter().all(f32::is_finite)
        || !(0.0..=MAX_WIDTH_PT).contains(&c.base_width)
        || c.min_width_mul < 0.0
        || c.max_width_mul < c.min_width_mul
        || !(0.0..=1.0).contains(&c.nib_thin)
        || !(0.0..=1.0).contains(&c.streamline)
        || !(0.0..=1.0).contains(&c.opacity)
        || c.stamp_spacing < 0.0
    {
        return Err(invalid_arg("brush_blob field out of valid range"));
    }
    Ok((kind, c, arr))
}

fn validate_page_strokes_for_write(
    strokes: &[PageStrokeRecord],
    valid_layers: &HashSet<u32>,
) -> Result<(), ColdCoreError> {
    if strokes.len() > MAX_STROKES_PER_BLOB as usize {
        return Err(invalid_arg("stroke count exceeds MAX_STROKES_PER_BLOB"));
    }
    let mut seen = HashSet::with_capacity(strokes.len());
    for s in strokes {
        if !valid_layers.contains(&s.layer_id) {
            return Err(invalid_arg(format!("layer-{} does not exist", s.layer_id)));
        }
        if !seen.insert((s.stroke_id_lo, s.stroke_id_hi)) {
            return Err(invalid_arg("duplicate stroke_id in page write"));
        }
        let _ = validate_brush_blob_for_write(&s.brush_blob)?;
        if s.points.len() > MAX_POINTS_PER_STROKE as usize {
            return Err(invalid_arg("point count exceeds MAX_POINTS_PER_STROKE"));
        }
        for pt in &s.points {
            if !pt.x.is_finite()
                || !pt.y.is_finite()
                || pt.x.abs() > MAX_ABS_COORD_PT
                || pt.y.abs() > MAX_ABS_COORD_PT
                || !pt.width.is_finite()
                || !(0.0..=MAX_WIDTH_PT).contains(&pt.width)
                || !pt.force.is_finite()
                || !(0.0..=1.0).contains(&pt.force)
            {
                return Err(invalid_arg("stroke point out of finite codec range"));
            }
        }
    }
    Ok(())
}

type PriorStrokeMeta = HashMap<[u8; 16], (u64, usize, Option<Vec<u8>>)>;

/// Author and point opacities of the strokes on disk, which the caller does not know.
///
/// A missing or damaged chunk gives none: the caller has every stroke of the page, and losing
/// these details is better than never being able to save the page again.
fn load_prior_stroke_meta(
    pkg_dir: &Path,
    page: &PageRecord,
    package: &mut Option<SealedPackage<'_>>,
) -> Result<PriorStrokeMeta, ColdCoreError> {
    let mut prior = HashMap::new();
    for layer in &page.layers {
        let Some(ref hash) = layer.stroke_chunk else {
            continue;
        };
        // Damaged old ink must not keep new ink off the disk.
        let raw = if let Some(p) = package {
            let Ok(raw) = p.read_chunk(hash) else {
                continue;
            };
            raw
        } else {
            match chunk_store::read_chunk(pkg_dir, hash) {
                Ok(raw) => raw,
                Err(DocError::MissingChunk(_) | DocError::ChunkChecksumMismatch { .. }) => continue,
                Err(err) => return Err(err.into()),
            }
        };
        let Ok(strokes) = decode_strokes_inkb(&raw) else {
            continue;
        };
        for r in strokes {
            prior.insert(r.id, (r.author_replica, r.points.len(), r.point_opacities));
        }
    }
    Ok(prior)
}

#[allow(clippy::type_complexity)]
fn build_dirty_pages_and_chunks(
    state: &OpenDocumentState,
    now_ms: i64,
    package: &mut Option<SealedPackage<'_>>,
) -> Result<(Vec<PageRecord>, Vec<(String, Vec<u8>)>), ColdCoreError> {
    let mut dirty_pages = Vec::with_capacity(state.pending_strokes.len());
    let mut new_chunks = Vec::new();
    let mut chunk_hashes = HashSet::new();

    for page_id in &state.basenote.page_order {
        let template = state.pending_templates.get(page_id);
        let strokes = state.pending_strokes.get(page_id);
        if template.is_none() && strokes.is_none() {
            continue;
        }
        let mut page = state
            .pages
            .get(page_id)
            .ok_or_else(|| corrupt_pkg(format!("missing page '{page_id}'")))?
            .clone();
        if let Some(value) = template {
            page.template_override.clone_from(value);
        }
        let Some(pending) = strokes else {
            page.edited_at_ms = now_ms;
            dirty_pages.push(page);
            continue;
        };
        let _ = parse_page_layers(&page)?;
        let prior = if !pending.is_empty() && page.layers.iter().any(|l| l.stroke_chunk.is_some()) {
            load_prior_stroke_meta(&state.package_dir, &page, package)?
        } else {
            HashMap::new()
        };
        let mut by_layer: HashMap<u32, Vec<&PageStrokeRecord>> = HashMap::new();
        for stroke in pending {
            by_layer.entry(stroke.layer_id).or_default().push(stroke);
        }

        for layer in &mut page.layers {
            let lid = parse_canonical_layer_id(&layer.id)?;
            let Some(strokes) = by_layer.get(&lid).filter(|v| !v.is_empty()) else {
                layer.stroke_chunk = None;
                layer.stroke_count = 0;
                continue;
            };
            let mut records = Vec::with_capacity(strokes.len());
            for s in strokes {
                let (brush, cfg, blob) = validate_brush_blob_for_write(&s.brush_blob)?;
                let id = stroke_id_from_u64_pair(s.stroke_id_lo, s.stroke_id_hi);
                let (author_replica, point_opacities) = match prior.get(&id) {
                    Some((r, len, ops)) => {
                        (*r, (*len == s.points.len()).then(|| ops.clone()).flatten())
                    }
                    None => (0, None),
                };
                records.push(StrokeRecord {
                    id,
                    brush,
                    color_rgba8: cfg.rgba_packed,
                    base_width_pt: cfg.base_width,
                    created_at_ms: s.created_at_ms,
                    author_replica,
                    shape_flags: s.shape_flags,
                    brush_blob: Some(blob),
                    points: s.points.iter().map(StrokePoint::from).collect(),
                    point_opacities,
                });
            }
            let raw = encode_strokes_inkb(&records)?;
            let hash = chunk_store::sha256_hex(&raw);
            if chunk_hashes.insert(hash.clone()) {
                new_chunks.push((hash.clone(), raw));
            }
            layer.stroke_chunk = Some(hash);
            layer.stroke_count = u32::try_from(records.len())
                .map_err(|_| invalid_arg("layer stroke count exceeds u32::MAX"))?;
        }
        page.stroke_count_before_saving = page.total_stroke_count();
        page.edited_at_ms = now_ms;
        page.ocr_dirty = true;
        dirty_pages.push(page);
    }
    Ok((dirty_pages, new_chunks))
}

/// Generates a monotonic 26-character Crockford Base32 ULID using pure `std`.
fn generate_ulid() -> String {
    const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    const MASK_80: u128 = (1u128 << 80) - 1;
    static STATE: OnceLock<Mutex<(u64, u128)>> = OnceLock::new();

    let now_ms = u64::try_from(MetaDatabase::now_unix_ms()).unwrap_or(0) & ((1u64 << 48) - 1);
    let mut g = STATE
        .get_or_init(|| Mutex::new((0, 0)))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (ts, rand80) = if now_ms > g.0 {
        let hi = u128::from(RandomState::new().hash_one(now_ms));
        let lo = u128::from(RandomState::new().hash_one(std::process::id()));
        *g = (now_ms, ((hi << 16) ^ lo) & MASK_80);
        *g
    } else {
        g.1 = g.1.wrapping_add(1) & MASK_80;
        if g.1 == 0 {
            g.0 = g.0.saturating_add(1) & ((1u64 << 48) - 1);
        }
        *g
    };
    drop(g);

    let val: u128 = (u128::from(ts) << 80) | rand80;
    (0..26)
        .map(|i| char::from(CROCKFORD[((val >> (125 - i * 5)) & 0x1F) as usize]))
        .collect()
}

/// Cold-path `UniFFI` store for all `CONTRACTS.md` §8 UI, pen-case, toolbar, eraser,
/// tool-isolated palette, and appearance/eye-care preferences.
///
/// Dev A's editor UI (`T-019`..`T-023`) and Dev B's Settings UI share this zero-SQLite-coupling
/// handle without ever touching `rusqlite` directly.
#[derive(Debug, uniffi::Object)]
pub struct UiPreferencesStore {
    engine: Mutex<StorageEngine>,
}

#[uniffi::export]
impl UiPreferencesStore {
    /// Opens (or initializes) a WAL-enabled `meta.sqlite` database at `db_path` and seeds defaults.
    #[uniffi::constructor]
    pub fn open(db_path: String) -> Result<Arc<Self>, ColdCoreError> {
        let engine = StorageEngine::open(db_path)?;
        Ok(Arc::new(Self {
            engine: Mutex::new(engine),
        }))
    }

    /// Opens an isolated in-memory `meta.sqlite` store seeded with factory-default UI preferences.
    #[uniffi::constructor]
    pub fn open_in_memory() -> Result<Arc<Self>, ColdCoreError> {
        let engine = StorageEngine::open_in_memory()?;
        Ok(Arc::new(Self {
            engine: Mutex::new(engine),
        }))
    }

    /// Reads the canonical JSON payload for a `CONTRACTS.md` §8.6 preference key.
    #[allow(clippy::needless_pass_by_value)]
    pub fn get_ui_preference_json(&self, key: String) -> Result<Option<String>, ColdCoreError> {
        let guard = self
            .engine
            .lock()
            .map_err(|_| ColdCoreError::from(StorageError::LockPoisoned))?;
        Ok(guard.get_ui_preference_json(&key)?)
    }

    /// Validates and atomically persists a canonical `CONTRACTS.md` §8.6 JSON preference payload.
    #[allow(clippy::needless_pass_by_value)]
    pub fn set_ui_preference_json(
        &self,
        key: String,
        schema_version: u16,
        payload_json: String,
    ) -> Result<(), ColdCoreError> {
        let guard = self
            .engine
            .lock()
            .map_err(|_| ColdCoreError::from(StorageError::LockPoisoned))?;
        guard.set_ui_preference_json(&key, schema_version, &payload_json)?;
        Ok(())
    }

    /// Resets all 6 canonical UI preference records back to factory defaults.
    pub fn reset_ui_preferences(&self) -> Result<(), ColdCoreError> {
        let mut guard = self
            .engine
            .lock()
            .map_err(|_| ColdCoreError::from(StorageError::LockPoisoned))?;
        guard.reset_ui_preferences()?;
        Ok(())
    }

    /// Exports a named color palette as canonical `NamedColorPalette` JSON.
    #[allow(clippy::needless_pass_by_value)]
    pub fn export_palette_json(&self, palette_id: String) -> Result<String, ColdCoreError> {
        let guard = self
            .engine
            .lock()
            .map_err(|_| ColdCoreError::from(StorageError::LockPoisoned))?;
        Ok(guard.export_palette_json(&palette_id)?)
    }

    /// Validates and imports a `NamedColorPalette` JSON string, returning its `palette_id`.
    #[allow(clippy::needless_pass_by_value)]
    pub fn import_palette_json(&self, raw_json: String) -> Result<String, ColdCoreError> {
        let guard = self
            .engine
            .lock()
            .map_err(|_| ColdCoreError::from(StorageError::LockPoisoned))?;
        Ok(guard.import_palette_json(&raw_json)?)
    }
}

/// Returns the compiled shared ABI contract version via the `UniFFI` cold path.
#[uniffi::export]
#[must_use]
pub fn cold_path_abi_version() -> u32 {
    ink_contracts::ABI_VERSION
}

/// Returns the `.lnote` (`packageV2`) document container format version via `UniFFI`.
#[uniffi::export]
#[must_use]
pub fn cold_path_format_version() -> u32 {
    ink_doc::FORMAT_VERSION
}

/// Computes the canonical lowercase hex SHA-256 content address for a compressed `.lchunk` blob.
#[uniffi::export]
#[must_use]
pub fn cold_path_chunk_hash(bytes: &[u8]) -> String {
    ink_sync::chunk_content_hash(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cold_path_smoke_exports_match_workspace_contracts() {
        assert_eq!(cold_path_abi_version(), ink_contracts::ABI_VERSION);
        assert_eq!(cold_path_format_version(), ink_doc::FORMAT_VERSION);
        assert_eq!(
            cold_path_chunk_hash(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn ink_core_error_maps_to_cold_core_error() {
        let mapped = ColdCoreError::from(InkCoreError::UnsupportedMinReader {
            required: 3,
            current: 2,
        });
        assert_eq!(
            mapped,
            ColdCoreError::UnsupportedMinReader {
                required: 3,
                current: 2,
            }
        );
    }

    #[test]
    fn ui_preferences_store_in_memory_roundtrip_and_reset() {
        let store = UiPreferencesStore::open_in_memory().expect("in-memory store");
        let initial_json = store
            .get_ui_preference_json("appearance_eye_care".to_owned())
            .expect("read seeded appearance")
            .expect("seeded row exists");
        assert!(initial_json.contains("\"accent_theme_id\":\"inkBlue\""));

        let updated = r#"{
            "schema_version": 1,
            "color_scheme": "dark",
            "accent_theme_id": "forestGreen",
            "alternate_app_icon_name": "InkForgeEmerald",
            "smart_dark_paper_enabled": true,
            "paper_warmth": 0.65,
            "export_with_original_light_paper": true,
            "all_masking_tapes_hidden": false
        }"#;
        store
            .set_ui_preference_json("appearance_eye_care".to_owned(), 1, updated.to_owned())
            .expect("save updated appearance");

        let read_back = store
            .get_ui_preference_json("appearance_eye_care".to_owned())
            .expect("read updated")
            .expect("updated row exists");
        assert!(read_back.contains("\"forestGreen\""));
        assert!(read_back.contains("\"smart_dark_paper_enabled\": true"));

        store.reset_ui_preferences().expect("reset defaults");
        let reset_back = store
            .get_ui_preference_json("appearance_eye_care".to_owned())
            .expect("read reset")
            .expect("reset row exists");
        assert!(reset_back.contains("\"accent_theme_id\":\"inkBlue\""));
    }

    #[test]
    fn ui_preferences_store_rejects_empty_pen_case_with_invalid_argument() {
        let store = UiPreferencesStore::open_in_memory().expect("in-memory store");
        let empty_pen_case = r#"{
            "schema_version": 1,
            "max_slots": 16,
            "active_slot_id": "none",
            "previous_writing_slot_id": null,
            "global_stability": 3,
            "slots": []
        }"#;
        let err = store
            .set_ui_preference_json("pen_case".to_owned(), 1, empty_pen_case.to_owned())
            .expect_err("0-pen case must fail");
        assert!(matches!(err, ColdCoreError::InvalidArgument { .. }));
    }

    #[test]
    fn ui_preferences_store_palette_json_export_and_import() {
        let store = UiPreferencesStore::open_in_memory().expect("in-memory store");
        let custom_palette = r#"{
            "palette_id": "custom-autumn-study",
            "name": "Sonbahar Notları",
            "is_builtin": false,
            "swatches_rgba_packed": [4278190080, 4280431576, 4282086364]
        }"#;
        let imported_id = store
            .import_palette_json(custom_palette.to_owned())
            .expect("import custom palette");
        assert_eq!(imported_id, "custom-autumn-study");

        let exported = store
            .export_palette_json("custom-autumn-study".to_owned())
            .expect("export custom palette");
        assert!(exported.contains("\"Sonbahar Notları\""));
        assert!(exported.contains("4282086364"));
    }

    use std::sync::atomic::{AtomicU64, Ordering};

    use ink_contracts::pack_premul_rgba8;
    use ink_doc::{encode_stroke_points_inks, ChannelMask, InkbBatchHeader};

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("inkforge-cold-{label}-{}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create test dir");
            Self(dir)
        }
        fn path_str(&self) -> String {
            self.0.to_string_lossy().into_owned()
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn fountain_blob() -> Vec<u8> {
        let mut d = BrushDescriptor::preset(EngineBrushKind::Fountain);
        d.base_width_pt = 3.75;
        d.streamline = 0.42;
        let mut c = d.to_brush_config_c();
        c.rgba_packed = pack_premul_rgba8(20, 60, 210, 255);
        c.nib_thin = 0.31;
        c.nib_angle_rad = 0.62;
        encode_brush_blob(&c).to_vec()
    }

    fn pencil_blob() -> Vec<u8> {
        let mut d = BrushDescriptor::preset(EngineBrushKind::GraphitePencil);
        d.base_width_pt = 5.25;
        d.opacity = 0.78;
        d.stamp_spacing_ratio = 0.24;
        let mut c = d.to_brush_config_c();
        c.rgba_packed = pack_premul_rgba8(85, 85, 95, 220);
        encode_brush_blob(&c).to_vec()
    }

    fn sample_pts(dx: f32) -> Vec<StrokePointRecord> {
        let mk = |x, y, width, force, tilt_packed, dt_micros| StrokePointRecord {
            x,
            y,
            width,
            force,
            tilt_packed,
            dt_micros,
        };
        vec![
            mk(12.34 + dx, 45.67, 2.50, 0.45, 0x0123_4567, 0),
            mk(24.68 + dx, 67.89, 3.15, 0.72, 0x0246_8ACF, 4_167),
            mk(41.12 + dx, 92.35, 2.80, 0.58, 0x0369_CF12, 8_334),
        ]
    }

    fn mk_stroke(
        id: (u64, u64),
        layer_id: u32,
        brush_blob: Vec<u8>,
        created_at_ms: i64,
        shape_flags: u8,
        points: Vec<StrokePointRecord>,
    ) -> PageStrokeRecord {
        PageStrokeRecord {
            stroke_id_lo: id.0,
            stroke_id_hi: id.1,
            layer_id,
            brush_blob,
            created_at_ms,
            shape_flags,
            points,
        }
    }

    fn save_disk_page(
        dir: &Path,
        doc_id: &str,
        page: PageRecord,
        chunks: &[(String, Vec<u8>)],
    ) -> ink_doc::LnoteManifest {
        let pkg = dir.join(format!("{doc_id}.lnote"));
        let base = LnotePackager::open_basenote(&pkg).expect("basenote");
        LnotePackager::save_dirty_pages(&pkg, &base, &[page], chunks, &dir.join(".recovery"))
            .expect("save disk page")
    }

    fn assert_pts_eq(
        got: &[StrokePointRecord],
        want: &[StrokePointRecord],
        check_force_tilt: bool,
    ) {
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            assert!((g.x - w.x).abs() <= 0.01 && (g.y - w.y).abs() <= 0.01);
            assert!((g.width - w.width).abs() <= 0.01);
            assert_eq!(g.dt_micros, w.dt_micros);
            if check_force_tilt {
                assert!((g.force - w.force).abs() <= 0.001);
                assert_eq!(g.tilt_packed, w.tilt_packed);
            }
        }
    }

    #[test]
    fn e2e_create_two_layers_two_brushes_save_drop_reopen() {
        let dir = TestDir::new("e2e");
        let (fb, pb) = (fountain_blob(), pencil_blob());
        let (p1, p2) = (sample_pts(0.0), sample_pts(100.0));
        let (doc_id, pid) = {
            let store = WorkspaceStore::open(dir.path_str()).expect("store");
            let sess = DocumentSession::open(dir.path_str()).expect("sess");
            let doc = sess
                .create_document("Linear Algebra".into(), None)
                .expect("c");
            let pid = sess.list_pages(doc.doc_id.clone()).expect("p")[0]
                .page_id
                .clone();

            let pkg = dir.0.join(format!("{}.lnote", doc.doc_id));
            let mut page_rec = LnotePackager::load_page(&pkg, &pid).expect("page");
            page_rec.layers.push(LayerRecord {
                id: "layer-2".into(),
                name: "Pencil".into(),
                visible: true,
                locked: false,
                opacity: 0.85,
                stroke_chunk: None,
                stroke_count: 0,
            });
            save_disk_page(&dir.0, &doc.doc_id, page_rec, &[]);
            sess.open_document(doc.doc_id.clone()).expect("reopen 2L");

            let s1 = mk_stroke(
                (0x1111, 0xAAAA),
                1,
                fb.clone(),
                1_765_000_111,
                1,
                p1.clone(),
            );
            let s2 = mk_stroke(
                (0x5555, 0x1234),
                2,
                pb.clone(),
                1_765_000_222,
                0,
                p2.clone(),
            );
            sess.write_page_strokes(doc.doc_id.clone(), pid.clone(), vec![s1, s2])
                .expect("write");
            assert!(sess.save_document_atomic(doc.doc_id.clone()).expect("save") >= 2);
            assert_eq!(
                store.list_documents(false).expect("docs")[0].stroke_count,
                2
            );
            (doc.doc_id, pid)
        };

        let store2 = WorkspaceStore::open(dir.path_str()).expect("store2");
        let sess2 = DocumentSession::open(dir.path_str()).expect("sess2");
        let docs = store2.list_documents(false).expect("docs2");
        assert_eq!(docs.len(), 1);
        assert_eq!(
            (
                docs[0].doc_id.as_str(),
                docs[0].title.as_str(),
                docs[0].stroke_count
            ),
            (doc_id.as_str(), "Linear Algebra", 2)
        );
        assert_eq!(
            sess2
                .open_document(doc_id.clone())
                .expect("open2")
                .stroke_count,
            2
        );
        let pages = sess2.list_pages(doc_id.clone()).expect("pages2");
        assert_eq!(pages[0].page_id, pid);
        assert!((pages[0].width_pt - ISO_A4_PT.width_pt).abs() < 1e-3);

        let back = sess2.read_page_strokes(doc_id, pid).expect("read2");
        assert_eq!(back.len(), 2);
        assert_eq!(
            (
                back[0].layer_id,
                back[0].stroke_id_lo,
                back[0].stroke_id_hi,
                back[0].shape_flags
            ),
            (1, 0x1111, 0xAAAA, 1)
        );
        assert_eq!(back[0].brush_blob, fb);
        assert_pts_eq(&back[0].points, &p1, false);
        assert_eq!(
            (back[1].layer_id, back[1].stroke_id_lo, back[1].stroke_id_hi),
            (2, 0x5555, 0x1234)
        );
        assert_eq!(back[1].brush_blob, pb);
        assert_pts_eq(&back[1].points, &p2, true);
    }

    #[test]
    fn workspace_store_folders_docs_rename_move_reorder_favorite() {
        let dir = TestDir::new("ws_meta");
        let store = WorkspaceStore::open(dir.path_str()).expect("store");
        let sess = DocumentSession::open(dir.path_str()).expect("sess");

        let fa = store
            .create_folder("School".into(), None, "#112233".into())
            .expect("fa");
        let fb = store
            .create_folder("Work".into(), None, "#445566".into())
            .expect("fb");
        let ch = store
            .create_folder(
                "Physics".into(),
                Some(fa.folder_id.clone()),
                "#778899".into(),
            )
            .expect("ch");
        assert_eq!(
            (
                fa.folder_id.len(),
                store.list_folders(false).expect("lf").len()
            ),
            (26, 3)
        );
        let fk = store
            .reorder_folder(fb.folder_id.clone(), None, Some(fa.order_key.clone()))
            .expect("rf");
        assert!(fk < fa.order_key);

        let d1 = sess
            .create_document("Initial".into(), Some(ch.folder_id))
            .expect("d1");
        let d2 = sess.create_document("Second".into(), None).expect("d2");
        assert!(matches!(
            store.update_title(d1.doc_id.clone(), "  ".into()),
            Err(ColdCoreError::InvalidArgument { .. })
        ));

        // Open session save must NOT overwrite workspace title update.
        store
            .update_title(d1.doc_id.clone(), "Renamed".into())
            .expect("rename");
        let pid1 = sess.list_pages(d1.doc_id.clone()).expect("p1")[0]
            .page_id
            .clone();
        let st = mk_stroke((1, 2), 1, fountain_blob(), 1000, 0, sample_pts(0.0));
        sess.write_page_strokes(d1.doc_id.clone(), pid1, vec![st])
            .expect("w1");
        sess.save_document_atomic(d1.doc_id.clone()).expect("s1");
        assert_eq!(
            sess.open_document(d1.doc_id).expect("reopen").title,
            "Renamed"
        );

        store.set_favorite(d2.doc_id.clone(), true).expect("fav");
        let mv = store
            .move_documents_batch(vec![d2.doc_id.clone()], Some(fb.folder_id.clone()))
            .expect("mv");
        assert_eq!(mv, 1);
        let dk = store
            .reorder_document(d2.doc_id.clone(), None, Some(d1.order_key.clone()))
            .expect("rd");
        assert!(dk < d1.order_key);
        let found = store
            .list_documents(false)
            .expect("ld")
            .into_iter()
            .find(|d| d.doc_id == d2.doc_id)
            .expect("d2");
        assert_eq!(
            (found.folder_id, found.is_favorite),
            (Some(fb.folder_id), true)
        );
    }

    #[test]
    fn trash_delete_is_atomic_and_invalidates_all_open_sessions() {
        let dir = TestDir::new("trash_batch");
        let (session, id, pid, _) = pending_note(&dir);
        let other = DocumentSession::open(dir.path_str()).unwrap();
        other.open_document(id.clone()).unwrap();
        let store = WorkspaceStore::open(dir.path_str()).unwrap();
        let create = || session.create_document("Note".into(), None).unwrap().doc_id;
        let second = create();
        let keep = create();
        let package = |id: &str| dir.0.join(format!("{id}.lnote"));
        let snapshot = || {
            let mut files = BTreeMap::new();
            let mut dirs = vec![package(&keep)];
            while let Some(path) = dirs.pop() {
                for entry in fs::read_dir(path).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        dirs.push(path);
                    } else {
                        files.insert(path.clone(), fs::read(path).unwrap());
                    }
                }
            }
            files
        };
        let before = snapshot();
        let mut db = StorageEngine::open(dir.0.join("meta.sqlite")).unwrap();
        db.index_fts_text(&id, &pid, "handwriting", "hello")
            .unwrap();
        db.insert_spatial_region(&ink_storage::SpatialRegionInput {
            page_id: pid.clone(),
            kind: "ocr_word".into(),
            ref_id: "word".into(),
            min_x: 0.,
            max_x: 1.,
            min_y: 0.,
            max_y: 1.,
        })
        .unwrap();
        store.soft_delete_document(id.clone()).unwrap();
        assert!(store
            .delete_trashed_documents(vec![id.clone(), keep.clone()])
            .is_err());
        assert!(package(&id).exists());
        assert_eq!(db.list_trashed_documents().unwrap().len(), 1);
        store.soft_delete_document(second.clone()).unwrap();
        db.set_locked(&second, true, Some("v1")).unwrap();
        let ids = vec![id.clone(), second.clone()];
        assert!(store.delete_trashed_documents(ids.clone()).is_err());
        db.set_locked(&second, false, None).unwrap();
        store.delete_trashed_documents(ids).unwrap();
        for table in ["ocr_fts5", "spatial_regions", "spatial_region_meta"] {
            let sql = format!("SELECT count(*) FROM {table}");
            assert_eq!(
                db.conn()
                    .query_row(&sql, [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
        assert_eq!(db.list_pages(&id).unwrap(), Vec::<PageRow>::new());
        assert!(session.save_document_atomic(id.clone()).is_err());
        assert!(other.write_page_strokes(id.clone(), pid, vec![]).is_err());
        assert!(!package(&id).exists() && !package(&second).exists());
        assert_eq!(snapshot(), before);
        let reopened = WorkspaceStore::open(dir.path_str()).unwrap();
        let notes = reopened.list_documents(true).unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].doc_id, keep);
    }

    #[test]
    fn trash_clears_stale_job_before_deleting_same_id() {
        let dir = TestDir::new("trash_same_id");
        let (session, id, _, _) = pending_note(&dir);
        let store = WorkspaceStore::open(dir.path_str()).unwrap();
        store.soft_delete_document(id.clone()).unwrap();
        store.purge_expired_trash().unwrap();
        sql(
            &session,
            &format!("INSERT INTO pending_package_deletes(id) VALUES ('{id}')"),
        );
        store.delete_trashed_documents(vec![id.clone()]).unwrap();
        assert!(!dir.0.join(format!("{id}.lnote")).exists());
    }

    #[cfg(windows)]
    #[test]
    fn trash_refuses_transient_manifest_io_errors() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = TestDir::new("trash_io");
        let (_session, id, _, _) = pending_note(&dir);
        let store = WorkspaceStore::open(dir.path_str()).unwrap();
        store.soft_delete_document(id.clone()).unwrap();
        let path = dir.0.join(format!("{id}.lnote/manifest.lnm"));
        let _busy = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        assert!(store.delete_trashed_documents(vec![id]).is_err());
        assert_eq!(store.list_documents(true).unwrap().len(), 1);
    }

    #[test]
    fn trash_deletes_damaged_and_healthy_notes_together() {
        let dir = TestDir::new("trash_damaged");
        let (session, id, _, _) = pending_note(&dir);
        let store = WorkspaceStore::open(dir.path_str()).unwrap();
        let second = session
            .create_document("Second".into(), None)
            .unwrap()
            .doc_id;
        let ids = vec![id.clone(), second];
        for note in &ids {
            store.soft_delete_document(note.clone()).unwrap();
        }
        fs::write(dir.0.join(format!("{id}.lnote/manifest.lnm")), b"broken").unwrap();
        store.delete_trashed_documents(ids.clone()).unwrap();
        assert_eq!(store.list_documents(true).unwrap(), Vec::new());
        for note in ids {
            assert!(!dir.0.join(format!("{note}.lnote")).exists());
        }
    }

    #[test]
    fn trash_rejects_unsafe_ids_paths_and_links() {
        let dir = TestDir::new("trash_path");
        let ws = dir.0.join("store");
        fs::create_dir(&ws).unwrap();
        let outside = dir.0.join("victim.lnote");
        fs::create_dir(&outside).unwrap();
        let victim = outside.join("data");
        fs::write(&victim, b"safe").unwrap();
        let mut db = StorageEngine::open(ws.join("meta.sqlite")).unwrap();
        link_dir(&outside, &ws.join("link.lnote"));
        for (id, rel) in [
            ("../victim", "../victim.lnote"),
            ("bad", "./../victim.lnote"),
            ("link", "link.lnote"),
        ] {
            db.create_document(&NewDocument::new(id, None, "Test", rel))
                .unwrap();
            db.soft_delete_document(id, 1).unwrap();
            assert!(db.delete_trashed_documents(&[id.to_owned()]).is_err());
            assert!(db.get_document(id).unwrap().is_some());
            assert_eq!(fs::read(&victim).unwrap(), b"safe");
        }
    }

    #[test]
    fn trash_retries_interrupted_cleanup_without_scanning_or_deleting_live_packages() {
        let dir = TestDir::new("trash_retry");
        let (session, id, _, _) = pending_note(&dir);
        let keep = session.create_document("Keep".into(), None).unwrap().doc_id;
        let unknown = dir.0.join("unknown.lnote");
        fs::create_dir(&unknown).unwrap();
        let path = dir.0.join(format!("{id}.lnote"));
        {
            let mut db = StorageEngine::open(dir.0.join("meta.sqlite")).unwrap();
            db.purge_expired_trash(0).unwrap();
            db.soft_delete_document(&id, 1).unwrap();
            // Simulate a crash immediately after the metadata transaction. Also simulate
            // an old cleanup entry whose path has since been claimed by a live note.
            let tx = db.conn_mut().transaction().unwrap();
            tx.execute("DELETE FROM documents WHERE id = ?1", [&id])
                .unwrap();
            for key in [&id, &keep] {
                tx.execute("INSERT INTO pending_package_deletes(id) VALUES (?1)", [key])
                    .unwrap();
            }
            tx.commit().unwrap();
        }
        drop(session);
        assert!(path.is_dir());
        let store = WorkspaceStore::open(dir.path_str()).unwrap();
        store.purge_expired_trash().unwrap();
        assert!(!path.exists());
        assert!(unknown.is_dir());
        DocumentSession::open(dir.path_str())
            .unwrap()
            .open_document(keep)
            .unwrap();
    }

    #[test]
    fn trash_resumes_partial_removal_without_following_nested_links() {
        let dir = TestDir::new("trash_staged");
        let mut db = StorageEngine::open(dir.0.join("meta.sqlite")).unwrap();
        db.purge_expired_trash(0).unwrap();
        db.conn()
            .execute("INSERT INTO pending_package_deletes(id) VALUES ('old')", [])
            .unwrap();
        let token: String = db
            .conn()
            .query_row("SELECT token FROM pending_package_deletes", [], |r| {
                r.get(0)
            })
            .unwrap();
        let staged = dir.0.join(format!(".trash-{token}"));
        fs::create_dir(&staged).unwrap();
        fs::write(staged.join("chunk"), b"left over").unwrap();
        let outside = dir.0.join("keep");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("file"), b"safe").unwrap();
        link_dir(&outside, &staged.join("link"));
        db.purge_expired_trash(0).unwrap();
        assert!(!staged.exists());
        assert_eq!(fs::read(outside.join("file")).unwrap(), b"safe");
    }

    #[test]
    fn trash_selected_folders_must_be_trashed_and_empty_after_the_batch() {
        use ink_storage::trash_repo::delete_trashed_items;
        let mut db = StorageEngine::open_in_memory().unwrap();
        db.create_folder(&NewFolder::new("folder", None, "Folder"))
            .unwrap();
        let folders = ["folder".to_owned()];
        assert!(delete_trashed_items(db.conn_mut(), &[], &folders).is_err());
        db.create_document(&NewDocument::new(
            "note",
            Some("folder".into()),
            "Note",
            "note.lnote",
        ))
        .unwrap();
        db.soft_delete_folder("folder", 1).unwrap();
        assert!(delete_trashed_items(db.conn_mut(), &[], &folders).is_err());
        let report = delete_trashed_items(db.conn_mut(), &["note".into()], &folders).unwrap();
        assert_eq!((report.purged_documents, report.purged_folders), (1, 1));
    }

    #[test]
    fn trash_purge_removes_only_expired_packages() {
        let dir = TestDir::new("trash_expiry");
        let store = WorkspaceStore::open(dir.path_str()).unwrap();
        let session = DocumentSession::open(dir.path_str()).unwrap();
        let create = || session.create_document("Note".into(), None).unwrap().doc_id;
        let old = create();
        let recent = create();
        let mut db = StorageEngine::open(dir.0.join("meta.sqlite")).unwrap();
        db.create_document(&NewDocument::new("../bad", None, "Bad", "../bad.lnote"))
            .unwrap();
        db.soft_delete_document("../bad", 1).unwrap();
        db.soft_delete_document(&old, 1).unwrap();
        store.soft_delete_document(recent.clone()).unwrap();
        store.purge_expired_trash().unwrap();
        assert!(!dir.0.join(format!("{old}.lnote")).exists());
        assert!(db.get_document(&old).unwrap().is_none());
        assert!(db.get_document("../bad").unwrap().is_some());
        assert!(db.get_document(&recent).unwrap().is_some());
        session.open_document(recent).unwrap();
    }

    #[test]
    fn workspace_store_trash_locked_guard_and_restore_rules() {
        let dir = TestDir::new("ws_trash");
        let store = WorkspaceStore::open(dir.path_str()).expect("store");
        let sess = DocumentSession::open(dir.path_str()).expect("sess");

        let fa = store
            .create_folder("School".into(), None, "#112233".into())
            .expect("fa");
        let fb = store
            .create_folder("Work".into(), None, "#445566".into())
            .expect("fb");
        let ch = store
            .create_folder(
                "Physics".into(),
                Some(fa.folder_id.clone()),
                "#778899".into(),
            )
            .expect("ch");
        let d1 = sess
            .create_document("Locked".into(), Some(ch.folder_id))
            .expect("d1");
        let d2 = sess
            .create_document("Active".into(), Some(fb.folder_id.clone()))
            .expect("d2");

        // Locked descendant blocks soft_delete_folder without mutating.
        let mut db = StorageEngine::open(dir.0.join("meta.sqlite")).expect("db");
        db.set_locked(&d1.doc_id, true, Some("v1")).expect("lock");
        assert!(matches!(
            store.soft_delete_folder(fa.folder_id.clone()),
            Err(ColdCoreError::InvalidArgument { .. })
        ));
        assert_eq!(store.list_folders(false).expect("3").len(), 3);

        db.set_locked(&d1.doc_id, false, None).expect("unlock");
        store
            .soft_delete_folder(fa.folder_id.clone())
            .expect("trash fa");
        assert_eq!(
            (
                store.list_folders(false).expect("a").len(),
                store.list_folders(true).expect("t").len()
            ),
            (1, 3)
        );
        assert_eq!(
            (
                store.list_documents(false).expect("a").len(),
                store.list_documents(true).expect("t").len()
            ),
            (1, 2)
        );

        // Restore d1 while parent folder is still trashed -> moves to root (None).
        store
            .restore_document(d1.doc_id.clone())
            .expect("restore d1");
        let r1 = store
            .list_documents(false)
            .expect("ld")
            .into_iter()
            .find(|d| d.doc_id == d1.doc_id)
            .expect("r1");
        assert_eq!((r1.folder_id, r1.trashed_at_ms), (None, None));

        store.restore_folder(fa.folder_id).expect("restore fa");
        assert_eq!(store.list_folders(false).expect("3").len(), 3);

        // Restore d2 inside active folder -> preserves folder_id.
        store
            .soft_delete_document(d2.doc_id.clone())
            .expect("trash d2");
        store
            .restore_document(d2.doc_id.clone())
            .expect("restore d2");
        let r2 = store
            .list_documents(false)
            .expect("ld")
            .into_iter()
            .find(|d| d.doc_id == d2.doc_id)
            .expect("r2");
        assert_eq!(r2.folder_id, Some(fb.folder_id));
    }

    include!("cold_path/vault_tests.rs");

    fn template_json(style: &str) -> String {
        r#"{"schemaVersion":1,"id":"test","style":"STYLE","paperSize":{"kind":"custom","width_pt":400,"height_pt":600},"orientation":"landscape","backgroundRgba":4294967295,"primaryLineRgba":3520453631,"accentLineRgba":4014220441,"spacingPt":22.68,"lineWidthPt":0.5,"marginsPt":[24,24,24,24]}"#.replace("STYLE",style)
    }

    #[test]
    fn template_create_all_styles() {
        let dir = TestDir::new("templates");
        let s = DocumentSession::open(dir.path_str()).unwrap();
        for style in [
            "blank",
            "ruled",
            "collegeRule",
            "grid",
            "dotGrid",
            "cornellRuled",
            "cornellGrid",
            "mcKinsey",
            "singleColumnMargin",
            "twoColumnEqual",
            "twoColumnLeft",
            "threeColumn",
            "musicStaff",
            "isometricGrid",
            "hexGrid",
            "ebbinghausReview",
        ] {
            let json = template_json(style);
            let id = s
                .create_document_with_template("Paper".into(), None, json.clone(), false)
                .unwrap()
                .doc_id;
            s.save_document_atomic(id.clone()).unwrap();
            let reopened = DocumentSession::open(dir.path_str()).unwrap();
            reopened.open_document(id.clone()).unwrap();
            let p = &reopened.list_pages(id.clone()).unwrap()[0];
            assert_eq!((p.width_pt, p.height_pt), (600., 400.));
            let pkg = dir.0.join(format!("{id}.lnote"));
            assert!(LnotePackager::load_page(&pkg, &p.page_id)
                .unwrap()
                .template_override
                .is_none());
            let base = LnotePackager::open_basenote(&pkg).unwrap();
            assert_eq!(base.default_template["style"], style);
            assert_eq!(p.template_spec_json, base.default_template.to_string());
        }
    }

    #[test]
    fn template_create_rejects_bad_input_before_reserving_a_package() {
        let dir = TestDir::new("bad_paper");
        let s = DocumentSession::open(dir.path_str()).unwrap();
        let json = template_json("grid");
        for bad in [
            "{".into(),
            "{}".into(),
            template_json("unknown"),
            json.replace("400", "0"),
            json.replace("22.68", "-1"),
            json.replace("24,24", "400,400"),
            json.replace("Version\":1", "Version\":2"),
        ] {
            assert!(
                matches!(
                    s.create_document_with_template("Bad".into(), None, bad.clone(), false),
                    Err(ColdCoreError::InvalidArgument { .. })
                ),
                "accepted {bad}"
            );
        }
        assert!(matches!(
            s.create_document_with_template("Vault".into(), None, json, true),
            Err(ColdCoreError::InvalidArgument { .. })
        ));
        assert!(s.sessions.lock().unwrap().is_empty());
    }

    fn styles(s: &DocumentSession, id: &str) -> Vec<String> {
        s.list_pages(id.into())
            .unwrap()
            .into_iter()
            .map(|p| {
                let value: TemplateValue = p.template_spec_json.parse().unwrap();
                value["style"].as_str().unwrap_or("empty").to_owned()
            })
            .collect()
    }

    #[test]
    fn template_legacy_precedence_and_first_save() {
        let dir = TestDir::new("legacy_template");
        let (s, id, pid, _) = pending_note(&dir);
        for empty in ["", "  ", "null", "{}"] {
            sql(&s, &format!("UPDATE pages SET template_json = '{empty}'"));
            assert_eq!(styles(&s, &id), ["empty"]);
        }
        sql(
            &s,
            &format!("UPDATE pages SET template_json='{}'", template_json("grid")),
        );
        assert_eq!(styles(&s, &id), ["grid"]);
        s.save_document_atomic(id.clone()).unwrap();
        let pkg = dir.0.join(format!("{id}.lnote"));
        assert_eq!(
            LnotePackager::load_page(&pkg, &pid)
                .unwrap()
                .template_override
                .unwrap()["style"],
            "grid"
        );
        sql(&s, "UPDATE pages SET template_json='bad'");
        assert_eq!(styles(&s, &id), ["grid"]);
    }

    fn change(
        s: &DocumentSession,
        id: &str,
        pid: &str,
        scope: TemplateApplyScope,
        style: &str,
    ) -> Result<UndoSummaryRecord, ColdCoreError> {
        s.apply_template(
            id.into(),
            pid.into(),
            scope,
            template_json(style),
            "writer".into(),
        )
    }

    #[test]
    fn template_that_cannot_be_read_never_blocks_the_ink() {
        let dir = TestDir::new("bad_template");
        let (s, id, pid, stroke) = pending_note(&dir);
        sql(&s, "UPDATE pages SET template_json = 'bad'");
        assert_eq!(styles(&s, &id), ["empty"]);
        s.save_document_atomic(id.clone()).unwrap();

        // The same inside the package: a template of a later version, for the page and the note.
        let pkg = dir.0.join(format!("{id}.lnote"));
        let newer: TemplateValue = r#"{"schemaVersion":2,"style":"holograms"}"#.parse().unwrap();
        let mut base = LnotePackager::open_basenote(&pkg).unwrap();
        base.default_template = newer.clone();
        let mut page = LnotePackager::load_page(&pkg, &pid).unwrap();
        page.template_override = Some(newer.clone());
        LnotePackager::save_dirty_pages(&pkg, &base, &[page], &[], &dir.0.join("rec")).unwrap();

        let s = DocumentSession::open(dir.0.to_string_lossy().into_owned()).unwrap();
        s.open_document(id.clone()).unwrap();
        assert_eq!(styles(&s, &id), ["empty"]);
        let mut ink = s.read_page_strokes(id.clone(), pid.clone()).unwrap();
        assert_eq!(ink.len(), 1);
        ink.push(PageStrokeRecord {
            stroke_id_lo: 77,
            ..stroke
        });
        s.write_page_strokes(id.clone(), pid.clone(), ink).unwrap();
        s.save_document_atomic(id.clone()).unwrap();
        assert_eq!(s.read_page_strokes(id, pid.clone()).unwrap().len(), 2);
        let page = LnotePackager::load_page(&pkg, &pid).unwrap();
        assert_eq!(page.template_override, Some(newer));
    }

    #[test]
    fn template_scopes_and_history_preserve_legacy_and_ink() {
        use TemplateApplyScope::{AllPages, CurrentPage};
        let dir = TestDir::new("paper_history");
        let (s, id, pid, _) = pending_note(&dir);
        s.save_document_atomic(id.clone()).unwrap();
        add_disk_page(&dir, &id, &pid, "two");
        s.open_document(id.clone()).unwrap();
        let ink = s.read_page_strokes(id.clone(), pid.clone()).unwrap();
        sql(
            &s,
            &format!(
                "UPDATE pages SET template_json='{}' WHERE id='two'",
                template_json("ruled")
            ),
        );
        assert_eq!(
            change(&s, &id, &pid, CurrentPage, "grid")
                .unwrap()
                .undo_depth,
            1
        );
        assert_eq!(styles(&s, &id), ["grid", "ruled"]);
        assert_eq!(
            change(&s, &id, "two", AllPages, "blank")
                .unwrap()
                .undo_depth,
            2
        );
        s.open_document(id.clone()).unwrap();
        assert_eq!(styles(&s, &id), ["blank", "blank"]);
        assert!(!s.undo_scoped(id.clone(), "other".into()).unwrap().can_redo);
        assert_eq!(styles(&s, &id), ["blank", "blank"]);
        s.save_document_atomic(id.clone()).unwrap();
        assert!(s
            .storage
            .lock()
            .unwrap()
            .list_pages(&id)
            .unwrap()
            .iter()
            .all(|p| p.template_json.is_none()));
        let undo = s.undo_scoped(id.clone(), "writer".into()).unwrap();
        assert_eq!((undo.undo_depth, undo.redo_depth), (1, 1));
        assert_eq!(styles(&s, &id), ["grid", "ruled"]);
        s.save_document_atomic(id.clone()).unwrap();
        let reopened = DocumentSession::open(dir.path_str()).unwrap();
        reopened.open_document(id.clone()).unwrap();
        assert_eq!(styles(&reopened, &id), ["grid", "ruled"]);
        assert!(
            !reopened
                .undo_scoped(id.clone(), "writer".into())
                .unwrap()
                .can_undo
        );
        s.redo_scoped(id.clone(), "writer".into()).unwrap();
        s.save_document_atomic(id.clone()).unwrap();
        reopened.open_document(id.clone()).unwrap();
        assert_eq!(styles(&reopened, &id), ["blank", "blank"]);
        assert_eq!(reopened.read_page_strokes(id.clone(), pid).unwrap(), ink);
        assert_eq!(
            reopened.list_pages(id).unwrap()[0].width_pt,
            ISO_A4_PT.width_pt
        );
    }

    #[test]
    fn template_discard_returns_to_the_saved_paper() {
        use TemplateApplyScope::{AllPages, CurrentPage};
        let dir = TestDir::new("paper_discard");
        let (s, id, pid, _) = pending_note(&dir);
        s.save_document_atomic(id.clone()).unwrap();
        add_disk_page(&dir, &id, &pid, "two");
        s.open_document(id.clone()).unwrap();
        change(&s, &id, &pid, CurrentPage, "grid").unwrap();
        s.save_document_atomic(id.clone()).unwrap();
        let saved = styles(&s, &id);
        assert_eq!(saved[0], "grid");

        for scope in [CurrentPage, AllPages] {
            change(&s, &id, &pid, scope, "ruled").unwrap();
            assert_ne!(styles(&s, &id), saved);
            s.discard_pending_changes(id.clone()).unwrap();
            assert_eq!(styles(&s, &id), saved);
            // Neither undo nor a later save may bring the discarded paper back.
            let undo = s.undo_scoped(id.clone(), "writer".into()).unwrap();
            assert!(!undo.can_undo && !undo.can_redo);
            s.save_document_atomic(id.clone()).unwrap();
            assert_eq!(styles(&s, &id), saved);
        }
        let reopened = DocumentSession::open(dir.path_str()).unwrap();
        reopened.open_document(id.clone()).unwrap();
        assert_eq!(styles(&reopened, &id), saved);

        // A new edit after a discard still works and can be undone.
        let again = change(&s, &id, &pid, CurrentPage, "ruled").unwrap();
        assert_eq!(again.undo_depth, 1);
        s.undo_scoped(id.clone(), "writer".into()).unwrap();
        assert_eq!(styles(&s, &id), saved);
    }

    #[test]
    fn discarding_pending_strokes_preserves_saved_template_history() {
        let dir = TestDir::new("paper_keep_on_ink_discard");
        let (s, id, pid, stroke) = pending_note(&dir);
        s.save_document_atomic(id.clone()).unwrap();
        change(&s, &id, &pid, TemplateApplyScope::CurrentPage, "grid").unwrap();
        s.save_document_atomic(id.clone()).unwrap();
        assert_eq!(styles(&s, &id), ["grid"]);

        s.write_page_strokes(id.clone(), pid.clone(), vec![stroke])
            .unwrap();
        s.discard_pending_changes(id.clone()).unwrap();

        let undone = s.undo_scoped(id.clone(), "writer".into()).unwrap();
        assert!(undone.last_action_tag.is_some());
        assert_eq!(styles(&s, &id), ["empty"]);
    }

    #[test]
    fn template_retry_before_manifest_swap_keeps_history_and_override() {
        let dir = TestDir::new("paper_before_swap");
        let (s, id, pid, _) = pending_note(&dir);
        s.save_document_atomic(id.clone()).unwrap();
        change(&s, &id, &pid, TemplateApplyScope::CurrentPage, "grid").unwrap();
        let manifest = dir.0.join(format!("{id}.lnote")).join("manifest.lnm");
        let bytes = fs::read(&manifest).unwrap();
        fs::write(&manifest, b"broken").unwrap();
        assert!(s.save_document_atomic(id.clone()).is_err());
        assert_eq!(styles(&s, &id), ["grid"]);
        fs::write(&manifest, bytes).unwrap();
        s.save_document_atomic(id.clone()).unwrap();
        s.open_document(id.clone()).unwrap();
        assert_eq!(styles(&s, &id), ["grid"]);
        s.undo_scoped(id.clone(), "writer".into()).unwrap();
        assert_eq!(styles(&s, &id), ["empty"]);
        s.save_document_atomic(id.clone()).unwrap();
        let reopened = DocumentSession::open(dir.path_str()).unwrap();
        reopened.open_document(id.clone()).unwrap();
        assert_eq!(styles(&reopened, &id), ["empty"]);
    }

    #[test]
    fn template_failure_after_manifest_swap_retains_edits_for_retry() {
        use TemplateApplyScope::{AllPages, CurrentPage};
        let dir = TestDir::new("paper_retry");
        let (s, id, pid, stroke) = pending_note(&dir);
        assert!(matches!(
            change(&s, &id, "missing", AllPages, "grid"),
            Err(ColdCoreError::InvalidArgument { .. })
        ));
        assert!(matches!(
            change(&s, &id, &pid, CurrentPage, "bogus"),
            Err(ColdCoreError::InvalidArgument { .. })
        ));
        assert_eq!(
            change(&s, &id, &pid, AllPages, "grid").unwrap().undo_depth,
            1
        );
        sql(&s,"CREATE TRIGGER fail_save BEFORE UPDATE ON pages BEGIN SELECT RAISE(ABORT, 'injected'); END");
        assert!(matches!(
            s.save_document_atomic(id.clone()),
            Err(ColdCoreError::StorageIo { .. })
        ));
        assert_eq!(styles(&s, &id), ["grid"]);
        s.undo_scoped(id.clone(), "writer".into()).unwrap();
        assert_eq!(styles(&s, &id), ["empty"]);
        assert_eq!(
            s.read_page_strokes(id.clone(), pid.clone()).unwrap(),
            vec![stroke]
        );
        change(&s, &id, &pid, AllPages, "musicStaff").unwrap();
        sql(&s, "DROP TRIGGER fail_save");
        s.save_document_atomic(id.clone()).unwrap();
        let reopened = DocumentSession::open(dir.path_str()).unwrap();
        reopened.open_document(id.clone()).unwrap();
        assert_eq!(styles(&reopened, &id), ["musicStaff"]);
        assert_eq!(reopened.read_page_strokes(id, pid).unwrap().len(), 1);
    }

    #[test]
    fn template_pdf_pages_never_inherit_or_change() {
        use TemplateApplyScope::{AllPages, CurrentPage};
        let dir = TestDir::new("paper_pdf");
        let (s, id, pid, _) = pending_note(&dir);
        s.save_document_atomic(id.clone()).unwrap();
        let pkg = dir.0.join(format!("{id}.lnote"));
        let mut pdf = LnotePackager::load_page(&pkg, &pid).unwrap();
        pdf.pdf_pointer = Some(ink_doc::PdfPagePointer {
            pdf_hash: "a".repeat(64),
            page_index: 0,
        });
        save_disk_page(&dir.0, &id, pdf.clone(), &[]);
        s.open_document(id.clone()).unwrap();
        for scope in [CurrentPage, AllPages] {
            assert!(matches!(
                change(&s, &id, &pid, scope, "grid"),
                Err(ColdCoreError::InvalidArgument { .. })
            ));
        }
        pdf.id = "paper".into();
        pdf.pdf_pointer = None;
        save_disk_page(&dir.0, &id, pdf, &[]);
        s.open_document(id.clone()).unwrap();
        let initial = s.list_pages(id.clone()).unwrap()[0].clone();
        change(&s, &id, &pid, AllPages, "grid").unwrap();
        assert_eq!(styles(&s, &id), ["empty", "grid"]);
        s.save_document_atomic(id.clone()).unwrap();
        assert_eq!(s.list_pages(id.clone()).unwrap()[0], initial);
        sql(
            &s,
            &format!(
                "UPDATE pages SET template_json='{}' WHERE id='{pid}'",
                template_json("ruled")
            ),
        );
        let legacy = s.list_pages(id.clone()).unwrap()[0].clone();
        change(&s, &id, "paper", AllPages, "blank").unwrap();
        s.save_document_atomic(id.clone()).unwrap();
        assert_eq!(s.list_pages(id).unwrap()[0], legacy);
    }

    fn pending_note(dir: &TestDir) -> (Arc<DocumentSession>, String, String, PageStrokeRecord) {
        let session = DocumentSession::open(dir.path_str()).unwrap();
        let doc = session.create_document("Note".into(), None).unwrap().doc_id;
        let pid = session.list_pages(doc.clone()).unwrap()[0].page_id.clone();
        let stroke = mk_stroke((10, 20), 1, fountain_blob(), 5000, 0, sample_pts(0.));
        session
            .write_page_strokes(doc.clone(), pid.clone(), vec![stroke.clone()])
            .unwrap();
        (session, doc, pid, stroke)
    }

    #[test]
    fn guard_reopen_retains_pending_ink() {
        let dir = TestDir::new("pending");
        let (s, id, pid, stroke) = pending_note(&dir);
        s.open_document(id.clone()).unwrap();
        assert_eq!(s.read_page_strokes(id, pid).unwrap(), vec![stroke]);
    }

    #[test]
    fn guard_stale_session_cannot_replace_committed_ink() {
        let dir = TestDir::new("stale");
        let (s, id, pid, _) = pending_note(&dir);
        let other = DocumentSession::open(dir.path_str()).unwrap();
        other.open_document(id.clone()).unwrap();
        other
            .write_page_strokes(id.clone(), pid.clone(), vec![])
            .unwrap();
        s.save_document_atomic(id.clone()).unwrap();
        assert!(other.save_document_atomic(id.clone()).is_err());
        assert_eq!(other.pending_page_count(&id), 1);
        assert_eq!(s.read_page_strokes(id, pid).unwrap().len(), 1);
    }

    #[test]
    fn guard_missing_active_base_blocks_save() {
        let dir = TestDir::new("missing_base");
        let (s, id, _, _) = pending_note(&dir);
        let pkg = dir.0.join(format!("{id}.lnote"));
        fs::remove_file(pkg.join("basenote.v1.json")).unwrap();
        assert!(s.save_document_atomic(id.clone()).is_err());
        assert_eq!(s.pending_page_count(&id), 1);
        assert_eq!(
            LnotePackager::open_manifest(&pkg)
                .unwrap()
                .active_generation,
            Some(1)
        );
    }

    #[test]
    fn guard_five_thousand_stroke_save() {
        let mut times = Vec::new();
        for _ in 0..5 {
            let dir = TestDir::new("save_5000");
            let (s, id, pid, stroke) = pending_note(&dir);
            let input = (0..5000)
                .map(|i| PageStrokeRecord {
                    stroke_id_lo: i,
                    ..stroke.clone()
                })
                .collect();
            let start = std::time::Instant::now();
            s.write_page_strokes(id.clone(), pid.clone(), input)
                .unwrap();
            s.save_document_atomic(id.clone()).unwrap();
            times.push(start.elapsed());
            assert_eq!(s.read_page_strokes(id, pid).unwrap().len(), 5000);
        }
        times.sort();
        eprintln!("5000 strokes median {:?}, samples {times:?}", times[2]);
    }

    /// Creates a directory link without special privileges.
    fn link_dir(target: &Path, link: &Path) {
        #[cfg(windows)]
        {
            let out = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .args([link, target])
                .output()
                .unwrap();
            assert!(out.status.success(), "mklink failed: {out:?}");
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    #[test]
    fn guard_links_in_a_package_are_refused_and_outside_files_survive() {
        for name in ["pages", "chunks", ""] {
            let dir = TestDir::new("links");
            let ws = dir.0.join("workspace");
            fs::create_dir(&ws).unwrap();
            let inner = TestDir(ws.clone());
            let (s, id, _, _) = pending_note(&inner);
            let pkg = ws.join(format!("{id}.lnote"));
            let linked = if name.is_empty() {
                pkg.clone()
            } else {
                pkg.join(name)
            };
            let outside = dir.0.join("outside");
            fs::rename(&linked, &outside).unwrap();
            link_dir(&outside, &linked);
            let victim = outside.join("pvictim.v1.lpage");
            fs::write(&victim, b"not ours").unwrap();

            let is_corrupt = |e: &ColdCoreError| matches!(e, ColdCoreError::CorruptPackage { detail } if detail.contains("link"));
            let err = s.save_document_atomic(id.clone()).unwrap_err();
            assert!(is_corrupt(&err), "'{name}' save: {err:?}");
            assert_eq!(s.pending_page_count(&id), 1);
            let other = DocumentSession::open(inner.path_str()).unwrap();
            let err = other.open_document(id).unwrap_err();
            assert!(is_corrupt(&err), "'{name}' open: {err:?}");
            assert_eq!(fs::read(&victim).unwrap(), b"not ours");
        }
    }

    #[test]
    fn guard_linked_folder_above_a_package_is_refused() {
        let dir = TestDir::new("linked_parent");
        let ws = dir.0.join("workspace");
        // The link stays inside the workspace, so only looking for links finds it.
        fs::create_dir_all(ws.join("real/note.lnote")).unwrap();
        link_dir(&ws.join("real"), &ws.join("alias"));
        assert!(resolve_package_dir(&ws, "real/note.lnote").is_ok());
        assert!(resolve_package_dir(&ws, "missing.lnote").is_ok());
        assert!(matches!(
            resolve_package_dir(&ws, "alias/note.lnote"),
            Err(ColdCoreError::CorruptPackage { .. })
        ));
    }

    #[test]
    fn guard_untrusted_stroke_count_does_not_allocate() {
        let dir = TestDir::new("count");
        let (s, id, pid, _) = pending_note(&dir);
        s.write_page_strokes(id.clone(), pid.clone(), vec![])
            .unwrap();
        s.save_document_atomic(id.clone()).unwrap();
        let file = dir.0.join(format!("{id}.lnote/pages/p{pid}.v2.lpage"));
        let honest = fs::read_to_string(&file).unwrap();
        let claim = |count: u32| {
            let lie = honest
                .replace("\"strokeCount\":0", &format!("\"strokeCount\":{count}"))
                .replace(
                    "\"strokeCountBeforeSaving\":0",
                    &format!("\"strokeCountBeforeSaving\":{count}"),
                );
            assert_ne!(lie, honest);
            fs::write(&file, lie).unwrap();
            s.read_page_strokes(id.clone(), pid.clone()).unwrap_err()
        };
        assert!(matches!(
            claim(3),
            ColdCoreError::IntegrityMismatch {
                expected_strokes: 3,
                actual_strokes: 0
            }
        ));
        assert!(matches!(
            claim(u32::MAX),
            ColdCoreError::OomBudgetExceeded { .. }
        ));
    }

    #[test]
    fn guard_page_over_the_memory_budget_is_refused() {
        let dir = TestDir::new("budget");
        let (s, id, pid, stroke) = pending_note(&dir);
        s.save_document_atomic(id.clone()).unwrap();
        let pkg = dir.0.join(format!("{id}.lnote"));
        let need = stroke_bytes(stroke.points.len());
        assert_eq!(
            read_page_strokes_from_disk(&pkg, &pid, need, &mut None)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            read_page_strokes_from_disk(&pkg, &pid, need - 1, &mut None).unwrap_err(),
            ColdCoreError::OomBudgetExceeded {
                requested_bytes: need,
                ceiling_bytes: need - 1
            }
        );
    }

    fn sql(s: &DocumentSession, batch: &str) {
        let guard = s.storage.lock().unwrap();
        guard.conn().execute_batch(batch).unwrap();
    }

    fn listed(dir: &TestDir) -> (u32, u64) {
        let docs = WorkspaceStore::open(dir.path_str())
            .unwrap()
            .list_documents(true)
            .unwrap();
        assert_eq!(docs.len(), 1);
        (docs[0].page_count, docs[0].stroke_count)
    }

    #[test]
    fn guard_reopen_reconciles_storage_after_a_failed_sync() {
        let dir = TestDir::new("reconcile");
        let (s, id, pid, stroke) = pending_note(&dir);
        s.save_document_atomic(id.clone()).unwrap();
        let mut second = stroke.clone();
        second.stroke_id_lo = 11;
        s.write_page_strokes(id.clone(), pid.clone(), vec![stroke, second])
            .unwrap();

        // Another connection holds the write lock while the manifest is being replaced.
        let later = DocumentSession::open(dir.path_str()).unwrap();
        for session in [&s, &later] {
            sql(session, "PRAGMA busy_timeout = 0");
        }
        let writer = StorageEngine::open(dir.0.join("meta.sqlite")).unwrap();
        writer.conn().execute_batch("BEGIN IMMEDIATE").unwrap();
        assert!(matches!(
            s.save_document_atomic(id.clone()),
            Err(ColdCoreError::StorageIo { .. })
        ));
        assert_eq!(s.pending_page_count(&id), 1);
        drop(s);

        // Reading must not depend on the write lock, and the counts must be the real ones.
        let s = later;
        assert_eq!(s.open_document(id.clone()).unwrap().stroke_count, 2);
        assert_eq!(s.read_page_strokes(id.clone(), pid).unwrap().len(), 2);
        writer.conn().execute_batch("ROLLBACK").unwrap();

        assert_eq!(listed(&dir), (1, 1));
        assert_eq!(s.open_document(id.clone()).unwrap().stroke_count, 2);
        assert_eq!(listed(&dir), (1, 2));
        s.save_document_atomic(id).unwrap();
        assert_eq!(listed(&dir), (1, 2));
    }

    /// Adds a page behind the session's back, as a sync or an interrupted save would.
    fn add_disk_page(dir: &TestDir, id: &str, pid: &str, new_pid: &str) {
        let pkg = dir.0.join(format!("{id}.lnote"));
        let mut page = LnotePackager::load_page(&pkg, pid).unwrap();
        new_pid.clone_into(&mut page.id);
        save_disk_page(&dir.0, id, page, &[]);
    }

    #[test]
    fn guard_reopen_reconciles_missing_and_extra_page_rows() {
        let dir = TestDir::new("page_rows");
        let (s, id, pid, _) = pending_note(&dir);
        s.save_document_atomic(id.clone()).unwrap();
        add_disk_page(&dir, &id, &pid, "second");
        sql(
            &s,
            &format!(
                "INSERT INTO pages (id, document_id, order_key, width_pt, height_pt, stroke_count, updated_at_ms)
                 VALUES ('gone', '{id}', '0|zzzzzz:', 1, 1, 7, 1)"
            ),
        );
        let meta = s.open_document(id.clone()).unwrap();
        assert_eq!((meta.page_count, meta.stroke_count), (2, 2));
        assert_eq!(listed(&dir), (2, 2));
        assert_eq!(s.list_pages(id).unwrap().len(), 2);
    }

    #[test]
    fn guard_page_rows_are_written_all_or_nothing() {
        let dir = TestDir::new("rows_tx");
        let (s, id, pid, _) = pending_note(&dir);
        s.save_document_atomic(id.clone()).unwrap();
        add_disk_page(&dir, &id, &pid, "second");
        s.open_document(id.clone()).unwrap();
        for page in [pid.as_str(), "second"] {
            s.write_page_strokes(id.clone(), page.to_owned(), vec![])
                .unwrap();
        }
        sql(
            &s,
            "CREATE TRIGGER fail_second BEFORE UPDATE ON pages WHEN NEW.id = 'second'
             BEGIN SELECT RAISE(ABORT, 'injected'); END",
        );
        assert!(s.save_document_atomic(id.clone()).is_err());
        assert_eq!(listed(&dir), (2, 2), "half of the rows were written");
        sql(&s, "DROP TRIGGER fail_second");
        s.save_document_atomic(id.clone()).unwrap();
        assert_eq!(listed(&dir), (2, 0));
        assert_eq!(s.pending_page_count(&id), 0);
    }

    #[test]
    fn guard_package_dir_is_reserved_atomically() {
        let dir = TestDir::new("reserve");
        let db = StorageEngine::open(dir.0.join("meta.sqlite")).unwrap();
        let taken = dir.0.join("A.lnote");
        fs::create_dir(&taken).unwrap();
        fs::write(taken.join("manifest.lnm"), b"someone else's").unwrap();
        let mut ids = ["A", "B"].into_iter();
        let (id, _, path) =
            reserve_package_dir(&dir.0, &db, || ids.next().unwrap().to_owned()).unwrap();
        assert_eq!((id.as_str(), path.is_dir()), ("B", true));
        assert_eq!(
            fs::read(taken.join("manifest.lnm")).unwrap(),
            b"someone else's"
        );
        // The directory of B exists from the moment it is reserved, so it is never given out twice.
        let mut ids = ["B", "C"].into_iter();
        let (id, _, _) =
            reserve_package_dir(&dir.0, &db, || ids.next().unwrap().to_owned()).unwrap();
        assert_eq!(id, "C");
    }

    #[test]
    fn guard_failed_create_leaves_no_document() {
        let dir = TestDir::new("ghost");
        let s = DocumentSession::open(dir.path_str()).unwrap();
        sql(
            &s,
            "CREATE TRIGGER fail_page BEFORE INSERT ON pages
             BEGIN SELECT RAISE(ABORT, 'injected'); END",
        );
        assert!(s.create_document("Ghost".into(), None).is_err());
        let store = WorkspaceStore::open(dir.path_str()).unwrap();
        assert_eq!(store.list_documents(true).unwrap(), Vec::new());
        let packages = fs::read_dir(&dir.0)
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_type().unwrap().is_dir())
            .count();
        assert_eq!(packages, 0);
        sql(&s, "DROP TRIGGER fail_page");
        s.create_document("Real".into(), None).unwrap();
        assert_eq!(listed(&dir), (1, 0));
    }

    #[test]
    fn guard_damaged_page_does_not_block_ink_on_another_page() {
        let dir = TestDir::new("damaged_page");
        let (s, id, pid, stroke) = pending_note(&dir);
        s.save_document_atomic(id.clone()).unwrap();
        add_disk_page(&dir, &id, &pid, "second");
        s.open_document(id.clone()).unwrap();
        let mut other = stroke;
        other.stroke_id_lo = 77;
        // The pages share a chunk until the second one gets its own.
        s.write_page_strokes(id.clone(), "second".into(), vec![other.clone()])
            .unwrap();
        s.save_document_atomic(id.clone()).unwrap();
        fs::remove_file(first_chunk(&dir.0.join(format!("{id}.lnote")), &pid)).unwrap();

        other.stroke_id_lo = 78;
        s.write_page_strokes(id.clone(), "second".into(), vec![other])
            .unwrap();
        s.save_document_atomic(id.clone()).unwrap();
        assert_eq!(s.pending_page_count(&id), 0);

        let s = DocumentSession::open(dir.path_str()).unwrap();
        assert_eq!(s.open_document(id.clone()).unwrap().stroke_count, 2);
        let back = s.read_page_strokes(id.clone(), "second".into()).unwrap();
        assert_eq!(back[0].stroke_id_lo, 78);
        assert!(matches!(
            s.read_page_strokes(id, pid),
            Err(ColdCoreError::CorruptPackage { .. })
        ));
    }

    #[test]
    fn guard_page_file_lost_while_open_does_not_block_a_retry() {
        let dir = TestDir::new("lost_page");
        let (s, id, pid, stroke) = pending_note(&dir);
        s.save_document_atomic(id.clone()).unwrap();
        add_disk_page(&dir, &id, &pid, "second");
        s.open_document(id.clone()).unwrap();
        fs::remove_file(dir.0.join(format!("{id}.lnote/pages/p{pid}.v2.lpage"))).unwrap();

        let ink = vec![stroke.clone(), {
            let mut more = stroke;
            more.stroke_id_lo = 77;
            more
        }];
        s.write_page_strokes(id.clone(), "second".into(), ink)
            .unwrap();
        // The first try fails after the manifest swap, so the second one has to reconcile.
        sql(
            &s,
            "CREATE TRIGGER fail_page BEFORE UPDATE ON pages
             BEGIN SELECT RAISE(ABORT, 'injected'); END",
        );
        assert!(s.save_document_atomic(id.clone()).is_err());
        sql(&s, "DROP TRIGGER fail_page");
        s.save_document_atomic(id.clone()).unwrap();
        assert_eq!(listed(&dir), (2, 3));
        assert_eq!(s.pending_page_count(&id), 0);
        assert_eq!(
            s.read_page_strokes(id.clone(), "second".into())
                .unwrap()
                .len(),
            2
        );
        assert!(s.read_page_strokes(id, pid).is_err());
    }

    #[test]
    fn guard_two_sessions_saving_at_once_never_lose_ink() {
        let dir = TestDir::new("race");
        let (first, id, pid, stroke) = pending_note(&dir);
        first.save_document_atomic(id.clone()).unwrap();
        for round in 0..10u64 {
            let sessions: Vec<_> = (0..2)
                .map(|n| {
                    let s = DocumentSession::open(dir.path_str()).unwrap();
                    s.open_document(id.clone()).unwrap();
                    let mut ink = stroke.clone();
                    ink.stroke_id_lo = 1000 + round * 2 + n;
                    s.write_page_strokes(id.clone(), pid.clone(), vec![ink])
                        .unwrap();
                    s
                })
                .collect();
            let start = std::sync::Barrier::new(2);
            let results: Vec<_> = std::thread::scope(|scope| {
                let threads: Vec<_> = sessions
                    .iter()
                    .map(|s| {
                        scope.spawn(|| {
                            start.wait();
                            s.save_document_atomic(id.clone())
                        })
                    })
                    .collect();
                threads.into_iter().map(|t| t.join().unwrap()).collect()
            });

            let winner = results.iter().position(Result::is_ok).expect("one save");
            let loser = 1 - winner;
            assert!(
                matches!(results[loser], Err(ColdCoreError::SyncConflict { .. })),
                "{results:?}"
            );
            assert_eq!(sessions[winner].pending_page_count(&id), 0);
            assert_eq!(sessions[loser].pending_page_count(&id), 1);
            let reader = DocumentSession::open(dir.path_str()).unwrap();
            reader.open_document(id.clone()).unwrap();
            let back = reader.read_page_strokes(id.clone(), pid.clone()).unwrap();
            assert_eq!(back[0].stroke_id_lo, 1000 + round * 2 + winner as u64);
        }
    }

    #[test]
    fn guard_panic_during_a_save_does_not_lock_other_sessions_out() {
        let dir = TestDir::new("gate");
        let (s, id, _, _) = pending_note(&dir);
        let gate_id = id.clone();
        std::thread::spawn(move || {
            let _gate = document_gate(&gate_id);
            panic!("expected by this test");
        })
        .join()
        .unwrap_err();
        s.save_document_atomic(id).unwrap();
    }

    fn first_chunk(pkg: &Path, pid: &str) -> PathBuf {
        let page = LnotePackager::load_page(pkg, pid).unwrap();
        chunk_store::chunk_path(pkg, page.layers[0].stroke_chunk.as_ref().unwrap()).unwrap()
    }

    #[test]
    fn guard_saving_again_repairs_a_damaged_chunk() {
        let dir = TestDir::new("repair");
        let (s, id, pid, a) = pending_note(&dir);
        let pkg = dir.0.join(format!("{id}.lnote"));
        s.save_document_atomic(id.clone()).unwrap();
        let chunk_a = first_chunk(&pkg, &pid);

        let mut b = a.clone();
        b.stroke_id_lo = 99;
        s.write_page_strokes(id.clone(), pid.clone(), vec![b])
            .unwrap();
        s.save_document_atomic(id.clone()).unwrap();

        // A write that was cut short leaves a file with the right name and half the bytes.
        let bytes = fs::read(&chunk_a).unwrap();
        fs::write(&chunk_a, &bytes[..bytes.len() / 2]).unwrap();
        s.write_page_strokes(id.clone(), pid.clone(), vec![a.clone()])
            .unwrap();
        s.save_document_atomic(id.clone()).unwrap();
        assert_eq!(first_chunk(&pkg, &pid), chunk_a);
        assert_eq!(s.pending_page_count(&id), 0);
        let back = s.read_page_strokes(id, pid).unwrap();
        assert_eq!(back[0].stroke_id_lo, a.stroke_id_lo);
    }

    #[test]
    fn guard_unreadable_chunk_keeps_pending_ink() {
        let dir = TestDir::new("unreadable");
        let (s, id, pid, stroke) = pending_note(&dir);
        let pkg = dir.0.join(format!("{id}.lnote"));
        let (_, chunks) = {
            let doc = s.get_open_doc_lock(&id).unwrap();
            let state = doc.lock().unwrap();
            build_dirty_pages_and_chunks(&state, 0, &mut None).unwrap()
        };
        // Nothing can be written over a directory, so the chunk can never be read back.
        let target = chunk_store::chunk_path(&pkg, &chunks[0].0).unwrap();
        fs::create_dir(&target).unwrap();
        assert!(s.save_document_atomic(id.clone()).is_err());
        assert_eq!(s.pending_page_count(&id), 1);
        assert_eq!(
            s.read_page_strokes(id.clone(), pid.clone()).unwrap(),
            vec![stroke]
        );
        fs::remove_dir(&target).unwrap();
        s.save_document_atomic(id.clone()).unwrap();
        assert_eq!(s.pending_page_count(&id), 0);
        assert_eq!(s.read_page_strokes(id, pid).unwrap().len(), 1);
    }

    #[test]
    fn guard_discarded_ink_does_not_come_back() {
        let dir = TestDir::new("discard");
        let (s, id, pid, saved) = pending_note(&dir);
        s.save_document_atomic(id.clone()).unwrap();
        s.discard_pending_changes(id.clone()).unwrap();

        let rejected = PageStrokeRecord {
            stroke_id_lo: 99,
            ..saved.clone()
        };
        s.write_page_strokes(
            id.clone(),
            pid.clone(),
            vec![saved.clone(), rejected.clone()],
        )
        .unwrap();
        let chunks = dir.0.join(format!("{id}.lnote")).join("chunks");
        let aside = chunks.with_extension("aside");
        fs::rename(&chunks, &aside).unwrap();
        fs::write(&chunks, b"not a folder").unwrap();
        assert!(s.save_document_atomic(id.clone()).is_err());
        fs::remove_file(&chunks).unwrap();
        fs::rename(&aside, &chunks).unwrap();

        let generation = |s: &DocumentSession| {
            let pkg = dir.0.join(format!("{id}.lnote"));
            assert_eq!(s.pending_page_count(&id), 0);
            LnotePackager::open_manifest(&pkg)
                .unwrap()
                .active_generation
        };
        s.discard_pending_changes(id.clone()).unwrap();
        let before = generation(&s);
        s.open_document(id.clone()).unwrap();
        let ids = |strokes: Vec<PageStrokeRecord>| -> Vec<u64> {
            strokes.iter().map(|r| r.stroke_id_lo).collect()
        };
        let read = s.read_page_strokes(id.clone(), pid.clone()).unwrap();
        assert_eq!(ids(read), vec![saved.stroke_id_lo]);
        assert_eq!(generation(&s), before);

        s.write_page_strokes(id.clone(), pid.clone(), vec![rejected])
            .unwrap();
        s.save_document_atomic(id.clone()).unwrap();
        let read = s.read_page_strokes(id.clone(), pid).unwrap();
        assert_eq!(ids(read), vec![99]);

        assert!(matches!(
            s.discard_pending_changes("not-open".into()),
            Err(ColdCoreError::InvalidArgument { .. })
        ));
    }

    #[test]
    fn guard_page_can_be_saved_when_its_old_chunk_is_damaged() {
        let dir = TestDir::new("old_chunk");
        let (s, id, pid, stroke) = pending_note(&dir);
        let pkg = dir.0.join(format!("{id}.lnote"));
        s.save_document_atomic(id.clone()).unwrap();
        for damaged in [true, false] {
            let old = first_chunk(&pkg, &pid);
            if damaged {
                fs::write(&old, b"bad").unwrap();
            } else {
                fs::remove_file(&old).unwrap();
            }
            let ink = vec![
                stroke.clone(),
                PageStrokeRecord {
                    stroke_id_lo: if damaged { 71 } else { 72 },
                    ..stroke.clone()
                },
            ];
            s.write_page_strokes(id.clone(), pid.clone(), ink.clone())
                .unwrap();
            s.save_document_atomic(id.clone()).unwrap();
            assert_eq!(s.pending_page_count(&id), 0);
            let read = s.read_page_strokes(id.clone(), pid.clone()).unwrap();
            assert_eq!(read.len(), 2);
            assert_eq!(read[1].stroke_id_lo, ink[1].stroke_id_lo);
        }
    }

    /// Timing probe: `cargo test --release -p ink-ffi -- --ignored --nocapture edit_one_stroke`.
    #[test]
    #[ignore = "timing probe, run in release"]
    fn guard_edit_one_stroke_on_a_full_page_speed() {
        let dir = TestDir::new("edit_speed");
        let (s, id, pid, stroke) = pending_note(&dir);
        let points: Vec<_> = (0..100)
            .map(|i| StrokePointRecord {
                x: 10.0 + (i as f32) * 1.37,
                y: 20.0 + ((i * i) % 97) as f32,
                dt_micros: i * 4_167,
                ..stroke.points[0].clone()
            })
            .collect();
        let mut page: Vec<_> = (0..5000)
            .map(|i| PageStrokeRecord {
                stroke_id_lo: i,
                points: points.clone(),
                ..stroke.clone()
            })
            .collect();
        s.write_page_strokes(id.clone(), pid.clone(), page.clone())
            .unwrap();
        s.save_document_atomic(id.clone()).unwrap();
        let mut times = Vec::new();
        for i in 0..15 {
            page[2500].points[50].x = 100.0 + i as f32;
            let input = page.clone();
            let start = std::time::Instant::now();
            s.write_page_strokes(id.clone(), pid.clone(), input)
                .unwrap();
            s.save_document_atomic(id.clone()).unwrap();
            times.push(start.elapsed());
        }
        times.sort();
        eprintln!("edit 1 of 5000x100: median {:?}, {times:?}", times[7]);
    }

    #[test]
    fn session_releases_pending_memory_after_save_and_continues() {
        let dir = TestDir::new("pending_release");
        let sess = DocumentSession::open(dir.path_str()).expect("open");
        let doc = sess
            .create_document("Scratchpad".into(), None)
            .expect("create");
        let pid = sess.list_pages(doc.doc_id.clone()).expect("pages")[0]
            .page_id
            .clone();
        assert_eq!(
            sess.read_page_strokes(doc.doc_id.clone(), pid.clone())
                .expect("empty init"),
            Vec::new()
        );

        let st = mk_stroke((10, 20), 1, fountain_blob(), 5000, 0, sample_pts(0.0));
        sess.write_page_strokes(doc.doc_id.clone(), pid.clone(), vec![st])
            .expect("w");
        assert_eq!(sess.pending_page_count(&doc.doc_id), 1);
        let pkg = dir.0.join(format!("{}.lnote", doc.doc_id));
        assert_eq!(
            LnotePackager::load_page(&pkg, &pid)
                .expect("disk")
                .total_stroke_count(),
            0
        );

        let g1 = sess
            .save_document_atomic(doc.doc_id.clone())
            .expect("save 1");
        assert_eq!(sess.pending_page_count(&doc.doc_id), 0);
        assert_eq!(
            sess.read_page_strokes(doc.doc_id.clone(), pid.clone())
                .expect("r")
                .len(),
            1
        );

        sess.write_page_strokes(doc.doc_id.clone(), pid.clone(), vec![])
            .expect("clear");
        let g2 = sess
            .save_document_atomic(doc.doc_id.clone())
            .expect("save 2");
        assert!(g2 > g1);
        assert_eq!(sess.pending_page_count(&doc.doc_id), 0);
        assert_eq!(
            sess.read_page_strokes(doc.doc_id, pid).expect("empty"),
            Vec::new()
        );
    }

    #[test]
    fn session_rejects_unsupported_min_reader_on_open_and_save_without_overwrite() {
        let dir = TestDir::new("min_reader");
        let sess = DocumentSession::open(dir.path_str()).expect("open");
        let doc = sess.create_document("Future".into(), None).expect("create");
        let pid = sess.list_pages(doc.doc_id.clone()).expect("pages")[0]
            .page_id
            .clone();

        let mpath = dir
            .0
            .join(format!("{}.lnote", doc.doc_id))
            .join("manifest.lnm");
        let future = fs::read_to_string(&mpath)
            .expect("r")
            .replace("\"minReader\":2", "\"minReader\":99");
        fs::write(&mpath, &future).expect("w");

        let expected = ColdCoreError::UnsupportedMinReader {
            required: 99,
            current: ink_doc::MAX_READABLE_FORMAT_VERSION,
        };
        let sess2 = DocumentSession::open(dir.path_str()).expect("s2");
        assert_eq!(
            sess2.open_document(doc.doc_id.clone()).expect_err("open"),
            expected
        );
        assert_eq!(fs::read_to_string(&mpath).expect("unchanged"), future);

        let st = mk_stroke((1, 1), 1, fountain_blob(), 100, 0, sample_pts(0.0));
        sess.write_page_strokes(doc.doc_id.clone(), pid, vec![st])
            .expect("stage");
        assert_eq!(
            sess.save_document_atomic(doc.doc_id.clone())
                .expect_err("save"),
            expected
        );
        assert_eq!(fs::read_to_string(&mpath).expect("still unchanged"), future);
        assert_eq!(sess.pending_page_count(&doc.doc_id), 1);
    }

    #[test]
    fn session_reads_v1_inkb_and_derives_brush_blob() {
        let dir = TestDir::new("v1_inkb");
        let sess = DocumentSession::open(dir.path_str()).expect("open");
        let doc = sess
            .create_document("Legacy V1".into(), None)
            .expect("create");
        let pid = sess.list_pages(doc.doc_id.clone()).expect("pages")[0]
            .page_id
            .clone();

        let color = pack_premul_rgba8(180, 40, 20, 255);
        let pt = StrokePoint {
            x: 10.0,
            y: 20.0,
            width: 3.5,
            force: 0.6,
            tilt_packed: 0,
            dt_micros: 1234,
        };
        let inks =
            encode_stroke_points_inks(&[pt], ChannelMask::for_brush(DocBrushKind::Ballpoint), None)
                .expect("inks");
        let mut raw_v1 = Vec::new();
        InkbBatchHeader::new_v1(1).expect("hdr").encode(&mut raw_v1);
        raw_v1.extend_from_slice(&stroke_id_from_u64_pair(0xCAFE, 0xBABE));
        raw_v1.extend_from_slice(&[DocBrushKind::Ballpoint as u8, 0x02]);
        raw_v1.extend_from_slice(&color.to_le_bytes());
        raw_v1.extend_from_slice(&[0xDE, 0x02, 0x00, 0x05, inks.len() as u8]);
        raw_v1.extend_from_slice(&inks);

        let hash = chunk_store::sha256_hex(&raw_v1);
        let pkg = dir.0.join(format!("{}.lnote", doc.doc_id));
        let mut page_rec = LnotePackager::load_page(&pkg, &pid).expect("page");
        page_rec.layers[0].stroke_chunk = Some(hash.clone());
        page_rec.layers[0].stroke_count = 1;
        page_rec.stroke_count_before_saving = 1;
        assert_eq!(
            save_disk_page(&dir.0, &doc.doc_id, page_rec, &[(hash, raw_v1)]).min_reader,
            2
        );

        let sess2 = DocumentSession::open(dir.path_str()).expect("s2");
        sess2.open_document(doc.doc_id.clone()).expect("open v1");
        let strokes = sess2.read_page_strokes(doc.doc_id, pid).expect("read v1");
        let mut expected = BrushDescriptor::preset(EngineBrushKind::Ballpoint).to_brush_config_c();
        expected.rgba_packed = color;
        expected.base_width = 3.5;
        assert_eq!(strokes.len(), 1);
        assert_eq!(
            (
                strokes[0].stroke_id_lo,
                strokes[0].stroke_id_hi,
                strokes[0].points[0].dt_micros
            ),
            (0xCAFE, 0xBABE, 1234)
        );
        assert_eq!(strokes[0].brush_blob, encode_brush_blob(&expected));
    }

    #[test]
    fn session_validation_and_corruption_errors() {
        let dir = TestDir::new("errors");
        let sess = DocumentSession::open(dir.path_str()).expect("open");
        assert!(matches!(
            sess.create_document(" ".into(), None),
            Err(ColdCoreError::InvalidArgument { .. })
        ));
        assert!(matches!(
            sess.list_pages("missing".into()),
            Err(ColdCoreError::InvalidArgument { .. })
        ));

        let doc = sess.create_document("Valid".into(), None).expect("create");
        let pid = sess.list_pages(doc.doc_id.clone()).expect("pages")[0]
            .page_id
            .clone();
        let ok = fountain_blob();
        let laser = encode_brush_blob(
            &BrushDescriptor::preset(EngineBrushKind::LaserPointer).to_brush_config_c(),
        )
        .to_vec();
        let dup = mk_stroke((7, 8), 1, ok.clone(), 0, 0, sample_pts(0.0));
        let mut bad_flags_cfg = decode_brush_blob(&ok).expect("cfg");
        bad_flags_cfg.flags = 1 << 13;
        let bad_flags_blob = encode_brush_blob(&bad_flags_cfg).to_vec();
        let mut bad_pts = sample_pts(0.0);
        bad_pts[0].x = f32::NAN;

        for bad in [
            sess.write_page_strokes(doc.doc_id.clone(), "bad-page".into(), vec![]),
            sess.write_page_strokes(
                doc.doc_id.clone(),
                pid.clone(),
                vec![mk_stroke((1, 0), 99, ok.clone(), 0, 0, sample_pts(0.0))],
            ),
            sess.write_page_strokes(doc.doc_id.clone(), pid.clone(), vec![dup.clone(), dup]),
            sess.write_page_strokes(
                doc.doc_id.clone(),
                pid.clone(),
                vec![mk_stroke((2, 0), 1, laser, 0, 0, sample_pts(0.0))],
            ),
            sess.write_page_strokes(
                doc.doc_id.clone(),
                pid.clone(),
                vec![mk_stroke((3, 0), 1, ok.clone(), 0, 0, bad_pts)],
            ),
            sess.write_page_strokes(
                doc.doc_id.clone(),
                pid.clone(),
                vec![mk_stroke((4, 0), 1, bad_flags_blob, 0, 0, sample_pts(0.0))],
            ),
            sess.write_page_strokes(
                doc.doc_id.clone(),
                pid.clone(),
                vec![mk_stroke((5, 0), 1, vec![1; 48], 0, 0, sample_pts(0.0))],
            ),
        ] {
            assert!(matches!(bad, Err(ColdCoreError::InvalidArgument { .. })));
        }

        // Corrupt chunk -> CorruptPackage; invalid layer_id -> CorruptPackage; traversal -> CorruptPackage.
        sess.write_page_strokes(
            doc.doc_id.clone(),
            pid.clone(),
            vec![mk_stroke((9, 9), 1, ok, 0, 0, sample_pts(0.0))],
        )
        .expect("w");
        sess.save_document_atomic(doc.doc_id.clone()).expect("s");
        let pkg = dir.0.join(format!("{}.lnote", doc.doc_id));
        let h = LnotePackager::load_page(&pkg, &pid).expect("p").layers[0]
            .stroke_chunk
            .clone()
            .expect("h");
        fs::write(pkg.join("chunks").join(format!("{h}.zst")), b"corrupted").expect("corrupt");
        assert!(matches!(
            sess.read_page_strokes(doc.doc_id.clone(), pid.clone()),
            Err(ColdCoreError::CorruptPackage { .. })
        ));

        let mut page_rec = LnotePackager::load_page(&pkg, &pid).expect("page");
        page_rec.layers[0].id = "layer-01".into();
        page_rec.layers[0].stroke_chunk = None;
        page_rec.layers[0].stroke_count = 0;
        page_rec.stroke_count_before_saving = 0;
        save_disk_page(&dir.0, &doc.doc_id, page_rec, &[]);
        let sess2 = DocumentSession::open(dir.path_str()).expect("s2");
        assert!(matches!(
            sess2.open_document(doc.doc_id),
            Err(ColdCoreError::CorruptPackage { .. })
        ));
        assert!(matches!(
            resolve_package_dir(&dir.0, "../escape.lnote"),
            Err(ColdCoreError::CorruptPackage { .. })
        ));
    }

    #[test]
    fn session_preserves_author_replica_and_opacities_on_rewrite() {
        let dir = TestDir::new("preserve_meta");
        let sess = DocumentSession::open(dir.path_str()).expect("open");
        let doc = sess
            .create_document("Replica".into(), None)
            .expect("create");
        let pid = sess.list_pages(doc.doc_id.clone()).expect("pages")[0]
            .page_id
            .clone();

        let pb = pencil_blob();
        let cfg = decode_brush_blob(&pb).expect("cfg");
        let arr: [u8; BRUSH_BLOB_V1_LEN] = pb.as_slice().try_into().expect("49B");
        let two_pts: Vec<StrokePoint> =
            sample_pts(0.0)[..2].iter().map(StrokePoint::from).collect();
        let mk_seed = |lo, hi, replica, ops| StrokeRecord {
            id: stroke_id_from_u64_pair(lo, hi),
            brush: DocBrushKind::Pencil,
            color_rgba8: cfg.rgba_packed,
            base_width_pt: cfg.base_width,
            created_at_ms: 1000,
            author_replica: replica,
            shape_flags: 0,
            brush_blob: Some(arr),
            points: two_pts.clone(),
            point_opacities: Some(ops),
        };
        let raw = encode_strokes_inkb(&[
            mk_seed(101, 201, 77, vec![120, 200]),
            mk_seed(102, 202, 88, vec![90, 180]),
        ])
        .expect("enc");
        let hash = chunk_store::sha256_hex(&raw);
        let pkg = dir.0.join(format!("{}.lnote", doc.doc_id));
        let mut page_rec = LnotePackager::load_page(&pkg, &pid).expect("page");
        page_rec.layers[0].stroke_chunk = Some(hash.clone());
        page_rec.layers[0].stroke_count = 2;
        page_rec.stroke_count_before_saving = 2;
        save_disk_page(&dir.0, &doc.doc_id, page_rec, &[(hash, raw)]);

        sess.open_document(doc.doc_id.clone()).expect("reopen");
        let pts2 = sample_pts(0.0)[..2].to_vec();
        let updated = vec![
            mk_stroke((101, 201), 1, pb.clone(), 1000, 0, pts2.clone()),
            mk_stroke((102, 202), 1, pb.clone(), 2000, 0, sample_pts(50.0)),
            mk_stroke((303, 403), 1, pb, 3000, 0, pts2),
        ];
        sess.write_page_strokes(doc.doc_id.clone(), pid.clone(), updated)
            .expect("write");
        sess.save_document_atomic(doc.doc_id).expect("save");

        let sh = LnotePackager::load_page(&pkg, &pid).expect("p").layers[0]
            .stroke_chunk
            .clone()
            .expect("h");
        let dec = decode_strokes_inkb(&chunk_store::read_chunk(&pkg, &sh).expect("c")).expect("d");
        assert_eq!(dec.len(), 3);
        assert_eq!(
            (dec[0].author_replica, dec[0].point_opacities.as_deref()),
            (77, Some(&[120u8, 200][..]))
        );
        assert_eq!(
            (dec[1].author_replica, dec[1].point_opacities.as_deref()),
            (88, Some(&[255u8, 255, 255][..]))
        );
        assert_eq!(
            (dec[2].author_replica, dec[2].point_opacities.as_deref()),
            (0, Some(&[255u8, 255][..]))
        );
    }
}
