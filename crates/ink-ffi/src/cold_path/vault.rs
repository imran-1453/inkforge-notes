//! The process registry only resolves workspace identity. Never take its lock under a
//! workspace lock. Order: workspace -> document stripe -> session map -> note -> SQLite.
//! Release SQLite before visiting a session map. A timer uses the same path as manual lock.
use super::{
    build_dirty_pages_and_chunks, corrupt_pkg, document_gate, fs, invalid_arg, lock_or_err,
    path_guard, resolve_package_dir, Arc, BaseNoteMeta, ColdCoreError, DocumentMetaRecord,
    DocumentRow, DocumentSession, HashMap, HashSet, LnotePackager, MetaDatabase, Mutex, OnceLock,
    OpenDocumentState, PageMetaRecord, Path, PathBuf, StorageEngine, WorkspaceStore,
};
use ink_doc::{atomic_io, SealedPackage};
use ink_storage::vault::{
    Credential, DeviceEnvelope, SecretBytes, VaultError, VaultKeyHeader, VaultSession,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    RwLock, Weak,
};
use std::time::Instant;

const HEADER: &str = "vault.inkv";
const DEVICE: &str = ".device-envelope";
pub(super) const PLACEHOLDER: &str = "Locked note";
type Result<T> = std::result::Result<T, ColdCoreError>;
pub(super) type Sessions = Mutex<HashMap<String, Arc<Mutex<OpenDocumentState>>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum VaultStatus {
    NotCreated,
    Locked,
    Unlocked,
}

#[derive(uniffi::Enum)]
pub enum VaultCredential {
    Passphrase { utf8: Vec<u8> },
    Recovery { key: Vec<u8> },
    Biometric { device_key: Vec<u8> },
}

impl From<VaultError> for ColdCoreError {
    fn from(error: VaultError) -> Self {
        match error {
            VaultError::WeakPassphrase | VaultError::InvalidArgument => {
                invalid_arg("invalid credential or vault state")
            }
            VaultError::MalformedEnvelope => corrupt_pkg("invalid vault envelope"),
            _ => Self::CryptoAuthFailed,
        }
    }
}

fn redacted(e: ColdCoreError) -> ColdCoreError {
    match e {
        ColdCoreError::StorageIo { .. } => io_error(),
        ColdCoreError::CorruptPackage { .. } => corrupt_pkg("invalid vault data"),
        ColdCoreError::InvalidArgument { .. } => invalid_arg("invalid vault request"),
        other => other,
    }
}

fn io_error() -> ColdCoreError {
    ColdCoreError::StorageIo {
        detail: "vault storage unavailable".into(),
    }
}

fn read(root: &Path, name: &str) -> Result<Option<Vec<u8>>> {
    let path = root.join(name);
    let Some(meta) = path_guard::metadata_without_links(&path)? else {
        return Ok(None);
    };
    if !meta.is_file() || meta.len() > 1024 {
        return Err(corrupt_pkg("invalid envelope"));
    }
    fs::read(path).map(Some).map_err(|_| io_error())
}

fn pass(bytes: &[u8]) -> Result<&str> {
    std::str::from_utf8(bytes).map_err(|_| invalid_arg("invalid UTF-8"))
}

impl VaultCredential {
    fn use_once<T>(
        self,
        root: &Path,
        change: bool,
        f: impl FnOnce(Credential<'_>) -> Result<T>,
    ) -> Result<T> {
        match self {
            Self::Passphrase { utf8 } => f(Credential::Passphrase(pass(&SecretBytes::new(utf8))?)),
            Self::Recovery { key } => f(Credential::Recovery(&SecretBytes::new(key))),
            Self::Biometric { device_key } => {
                let key = SecretBytes::new(device_key);
                if change || key.len() != 32 {
                    return Err(invalid_arg("invalid device credential"));
                }
                let bytes = read(root, DEVICE)?.ok_or(ColdCoreError::CryptoAuthFailed)?;
                f(Credential::Device(
                    &key,
                    &DeviceEnvelope::from_bytes(&bytes)?,
                ))
            }
        }
    }
}

pub(super) struct WorkspaceVault {
    pub(super) state: Mutex<State>,
    plain_documents: RwLock<()>,
    locking: AtomicUsize,
    root: PathBuf,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) keys: VaultSession,
    pub(super) deadline: Option<Instant>,
    #[cfg(test)]
    pub(super) timeout: Option<std::time::Duration>,
    timer: Option<std::thread::Thread>,
    failure: Option<ColdCoreError>,
    windows: Vec<Weak<Sessions>>,
    members: HashSet<String>,
    titles: HashMap<String, String>,
    created: bool,
}

impl WorkspaceVault {
    pub(super) fn shared(dir: &Path, storage: &StorageEngine) -> Result<Arc<Self>> {
        static REGISTRY: OnceLock<Mutex<HashMap<PathBuf, Weak<WorkspaceVault>>>> = OnceLock::new();
        let root = fs::canonicalize(dir).map_err(|_| io_error())?;
        let mut registry = lock_or_err(REGISTRY.get_or_init(Default::default))?;
        if let Some(vault) = registry.get(&root).and_then(Weak::upgrade) {
            return Ok(vault);
        }
        registry.retain(|_, v| v.strong_count() > 0);
        let mut query = storage
            .conn()
            .prepare("SELECT id FROM documents WHERE is_locked != 0")
            .map_err(|_| io_error())?;
        let members = query
            .query_map([], |r| r.get(0))
            .map_err(|_| io_error())?
            .collect::<std::result::Result<_, _>>()
            .map_err(|_| io_error())?;
        let vault = Arc::new(Self {
            root: root.clone(),
            plain_documents: RwLock::new(()),
            locking: AtomicUsize::new(0),
            state: Mutex::new(State {
                members,
                created: fs::symlink_metadata(root.join(HEADER)).is_ok(),
                ..State::default()
            }),
        });
        registry.insert(root, Arc::downgrade(&vault));
        Ok(vault)
    }

    pub(super) fn register(&self, sessions: &Arc<Sessions>) -> Result<()> {
        let mut state = lock_or_err(&self.state)?;
        state.windows.retain(|w| w.strong_count() > 0);
        state.windows.push(Arc::downgrade(sessions));
        Ok(())
    }

    fn start(self: &Arc<Self>, state: &mut State, keys: &VaultSession) -> Result<()> {
        let weak = Arc::downgrade(self);
        let deadline = keys.deadline().ok_or(ColdCoreError::CryptoAuthFailed)?;
        #[cfg(test)]
        let deadline = state
            .timeout
            .map_or(deadline, |duration| Instant::now() + duration);
        let mut wake_at = deadline;
        let timer = std::thread::Builder::new()
            .spawn(move || loop {
                std::thread::park_timeout(wake_at.saturating_duration_since(Instant::now()));
                let Some(vault) = weak.upgrade() else { return };
                let Ok(mut state) = vault.state.lock() else {
                    return;
                };
                if state.timer.as_ref().map(std::thread::Thread::id)
                    != Some(std::thread::current().id())
                {
                    return;
                }
                // Activity only moves the deadline forward. Reuse the same sleeper.
                let Some(next) = state.deadline else { return };
                wake_at = next;
                if state.expired() {
                    state.failure = state.lock(&vault.root).err();
                    return;
                }
            })
            .map_err(|_| io_error())?;
        state.timer = Some(timer.thread().clone());
        state.deadline = Some(deadline);
        Ok(())
    }

    pub(super) fn enter(&self) -> Result<std::sync::MutexGuard<'_, State>> {
        let mut state = lock_or_err(&self.state)?;
        if state.expired() {
            state.lock(&self.root)?;
        }
        if let Some(e) = state.failure.take() {
            return Err(e);
        }
        Ok(state)
    }

    pub(super) fn finish<T>(&self, state: &mut State, result: Result<T>) -> Result<T> {
        if state.expired() {
            state.lock(&self.root)?;
            return Err(ColdCoreError::CryptoAuthFailed);
        }
        if self.locking.load(Ordering::Acquire) > 0 {
            return Err(ColdCoreError::CryptoAuthFailed);
        }
        result.map_err(redacted)
    }

    fn finish_content<T>(&self, state: &mut State, result: Result<T>) -> Result<T> {
        let value = self.finish(state, result)?;
        let Ok(deadline) = state.keys.record_activity() else {
            state.lock(&self.root)?;
            return Err(ColdCoreError::CryptoAuthFailed);
        };
        #[cfg(test)]
        let deadline = state
            .timeout
            .map_or(deadline, |duration| Instant::now() + duration);
        state.deadline = Some(deadline);
        Ok(value)
    }

    // Plain notes normally run in parallel. Wait for in-flight operations, then close
    // deleted notes in every window before accepting more writes, including pending ink.
    pub(super) fn delete_from_trash(
        &self,
        remove: impl FnOnce() -> Result<ink_storage::TrashPurgeReport>,
    ) -> Result<()> {
        let state = lock_or_err(&self.state)?;
        let _exclusive = self
            .plain_documents
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let report = remove()?;
        for map in state.windows.iter().filter_map(Weak::upgrade) {
            let mut sessions = map
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for id in &report.deleted_ids {
                sessions.remove(id);
            }
        }
        Ok(())
    }

    pub(super) fn document<T>(
        &self,
        id: &str,
        f: impl FnOnce(Option<&mut VaultSession>) -> Result<T>,
    ) -> Result<T> {
        // Trouble with the vault must not reach a plain note.
        if !lock_or_err(&self.state)?.members.contains(id) {
            let _access = self
                .plain_documents
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            return f(None);
        }
        let mut state = self.enter()?;
        if state.deadline.is_none() || self.locking.load(Ordering::Acquire) > 0 {
            return Err(ColdCoreError::CryptoAuthFailed);
        }
        let result = state.keys.finish_io(|keys| f(Some(keys)));
        self.finish_content(&mut state, result)
    }

    pub(super) fn create_note(
        &self,
        f: impl FnOnce(&mut VaultSession) -> Result<DocumentMetaRecord>,
    ) -> Result<DocumentMetaRecord> {
        let mut state = self.enter()?;
        if state.deadline.is_none() {
            if !state.created && state.members.is_empty() {
                self.header(&state)
                    .map_err(redacted)?
                    .ok_or_else(|| invalid_arg("vault not created"))?;
            }
            return Err(ColdCoreError::CryptoAuthFailed);
        }
        if self.locking.load(Ordering::Acquire) > 0 {
            return Err(ColdCoreError::CryptoAuthFailed);
        }
        let result = state.keys.finish_io(f);
        if let Ok(doc) = &result {
            state.members.insert(doc.doc_id.clone());
            state.titles.insert(doc.doc_id.clone(), doc.title.clone());
        }
        self.finish_content(&mut state, result)
    }

    fn header(&self, state: &State) -> Result<Option<VaultKeyHeader>> {
        match read(&self.root, HEADER)? {
            Some(bytes) => Ok(Some(VaultKeyHeader::from_bytes(&bytes)?)),
            None if !state.members.is_empty() || state.created => {
                Err(corrupt_pkg("missing vault header"))
            }
            None => Ok(None),
        }
    }
}

impl Drop for WorkspaceVault {
    fn drop(&mut self) {
        if let Ok(state) = self.state.get_mut() {
            if let Some(timer) = state.timer.take() {
                timer.unpark();
            }
        }
    }
}

impl State {
    fn expired(&self) -> bool {
        self.deadline.is_some_and(|d| Instant::now() >= d)
    }

    fn lock(&mut self, root: &Path) -> Result<()> {
        self.deadline = None;
        if let Some(timer) = self.timer.take() {
            timer.unpark();
        }
        let mut failure = self.failure.take();
        std::mem::take(&mut self.keys).lock_after(|keys| {
            for map in self.windows.iter().filter_map(Weak::upgrade) {
                let mut map = map
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                map.retain(|id, note| {
                    if !self.members.contains(id) {
                        return true;
                    }
                    let state = note
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if !state.pending_strokes.is_empty()
                        || !state.pending_templates.is_empty()
                        || state.pending_default.is_some()
                    {
                        let saved = snapshot(keys, &state, root);
                        if let Err(e) = saved {
                            failure = Some(redacted(e));
                        }
                    }
                    false
                });
            }
            self.titles.clear();
        });
        failure.map_or(Ok(()), Err)
    }
}

fn snapshot(keys: &mut VaultSession, state: &OpenDocumentState, root: &Path) -> Result<()> {
    let mut pkg = Some(keys.open_package(&state.package_dir, &state.basenote.document_id)?);
    let (pages, chunks) =
        build_dirty_pages_and_chunks(state, MetaDatabase::now_unix_ms(), &mut pkg)?;
    let package = pkg.as_mut().ok_or(ColdCoreError::CryptoAuthFailed)?;
    let mut base = package.base()?;
    base.default_template = state.default_template().clone();
    package.snapshot(&root.join(".recovery"), &base, &pages, &chunks, &[])?;
    Ok(())
}

#[uniffi::export]
impl DocumentSession {
    pub fn vault_status(&self) -> Result<VaultStatus> {
        let state = self.vault.enter()?;
        Ok(if state.deadline.is_some() {
            VaultStatus::Unlocked
        } else if self.vault.header(&state).map_err(redacted)?.is_some() {
            VaultStatus::Locked
        } else {
            VaultStatus::NotCreated
        })
    }

    pub fn create_vault(
        &self,
        passphrase_utf8: Vec<u8>,
        device_key: Option<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        let password = SecretBytes::new(passphrase_utf8);
        let device = device_key.map(SecretBytes::new);
        let vault = &self.vault;
        let mut state = vault.enter()?;
        if vault.header(&state).map_err(redacted)?.is_some()
            || device.as_ref().is_some_and(|k| k.len() != 32)
        {
            return Err(invalid_arg("invalid vault creation"));
        }
        let mut keys = VaultSession::default();
        let recovery = keys.create(pass(&password)?)?;
        let header = keys
            .header()
            .ok_or_else(|| corrupt_pkg("missing header"))?
            .to_bytes();
        if let Some(key) = device {
            let envelope = keys.device_envelope(&key)?;
            // Without a vault header, an old envelope is left from a creation that was cut short.
            atomic_io::write_atomic(&vault.root.join(DEVICE), &envelope.to_bytes())
                .map_err(|_| io_error())?;
        }
        vault.start(&mut state, &keys)?;
        if atomic_io::create_atomic(&vault.root.join(HEADER), &header).is_err() {
            state.lock(&vault.root)?;
            return Err(io_error());
        }
        state.created = true;
        state.keys = keys;
        Ok(recovery.as_bytes().to_vec())
    }

    pub fn unlock_vault(&self, credential: VaultCredential) -> Result<()> {
        let vault = &self.vault;
        credential
            .use_once(&vault.root, false, |c| {
                let mut state = vault.enter()?;
                if state.deadline.is_some() {
                    return Err(invalid_arg("already unlocked"));
                }
                let mut keys = VaultSession::from_header(
                    vault
                        .header(&state)?
                        .ok_or_else(|| invalid_arg("no vault"))?,
                );
                keys.unlock(c)?;
                vault.start(&mut state, &keys)?;
                state.created = true;
                state.keys = keys;
                Ok(())
            })
            .map_err(redacted)
    }

    pub fn lock_vault(&self) -> Result<()> {
        let vault = &self.vault;
        vault.locking.fetch_add(1, Ordering::AcqRel);
        let result = lock_or_err(&vault.state).and_then(|mut s| s.lock(&vault.root));
        vault.locking.fetch_sub(1, Ordering::Release);
        result
    }

    pub fn change_vault_passphrase(
        &self,
        credential: VaultCredential,
        new_passphrase_utf8: Vec<u8>,
    ) -> Result<()> {
        let password = SecretBytes::new(new_passphrase_utf8);
        let vault = &self.vault;
        credential
            .use_once(&vault.root, true, |c| {
                let state = vault.enter()?;
                let mut keys = VaultSession::from_header(
                    vault
                        .header(&state)?
                        .ok_or_else(|| invalid_arg("no vault"))?,
                );
                keys.change_passphrase(c, pass(&password)?)?;
                let bytes = keys
                    .header()
                    .ok_or_else(|| corrupt_pkg("missing header"))?
                    .to_bytes();
                atomic_io::write_atomic(&vault.root.join(HEADER), &bytes)?;
                Ok(())
            })
            .map_err(redacted)
    }
}

pub(super) fn package<'a>(
    keys: Option<&'a mut VaultSession>,
    dir: &Path,
    id: &str,
    member: bool,
    encrypted: bool,
) -> Result<Option<SealedPackage<'a>>> {
    if member != encrypted || member != keys.is_some() {
        return Err(corrupt_pkg("vault flag mismatch"));
    }
    Ok(keys.map(|k| k.open_package(dir, id)).transpose()?)
}

pub(super) fn base(package: &mut Option<SealedPackage<'_>>, root: &Path) -> Result<BaseNoteMeta> {
    Ok(match package {
        Some(p) => p.base()?,
        None => LnotePackager::open_basenote(root)?,
    })
}

impl WorkspaceVault {
    /// Shows the real title of a vault note while the vault is open. A note that cannot be read
    /// keeps the placeholder, so that one damaged note never hides all the others.
    pub(super) fn title(&self, state: &mut State, row: &mut DocumentRow) {
        if !row.is_locked {
            return;
        }
        row.title = PLACEHOLDER.into();
        if state.deadline.is_none() {
            return;
        }
        if let Some(title) = state.titles.get(&row.id) {
            row.title.clone_from(title);
            return;
        }
        let read = state.keys.finish_io(|keys| -> Result<_> {
            let dir = resolve_package_dir(&self.root, &row.package_rel_path)?;
            Ok(keys.open_package(&dir, &row.id)?.base()?.title)
        });
        if let Ok(title) = read {
            row.title.clone_from(&title);
            state.titles.insert(row.id.clone(), title);
        }
    }
}

impl WorkspaceStore {
    fn rename_protected(&self, state: &mut State, id: &str, title: &str) -> Result<()> {
        let _stripe = document_gate(id);
        let row = lock_or_err(&self.engine)?
            .get_document(id)?
            .ok_or_else(|| invalid_arg("missing document"))?;
        if !row.is_locked {
            return Err(corrupt_pkg("vault flag mismatch"));
        }
        let dir = resolve_package_dir(&self.vault.root, &row.package_rel_path)?;
        state.titles.remove(id);
        let generation = state.keys.finish_io(|keys| -> Result<_> {
            let mut p = keys.open_package(&dir, id)?;
            let mut b = p.base()?;
            title.clone_into(&mut b.title);
            Ok(p.save(&b, &[], &[], &[])?
                .active_generation
                .unwrap_or_default())
        })?;
        state.titles.insert(id.into(), title.into());
        // Only advance windows that were current before this metadata-only swap.
        for map in state.windows.iter().filter_map(Weak::upgrade) {
            if let Some(doc) = lock_or_err(&map)?.get(id) {
                let mut doc = lock_or_err(doc)?;
                if doc.active_generation.checked_add(1) == Some(generation) {
                    doc.active_generation = generation;
                    doc.basenote.title = title.into();
                }
            }
        }
        Ok(())
    }

    pub(super) fn rename(&self, id: &str, title: &str) -> Result<()> {
        let mut state = self.vault.enter()?;
        let protected = state.members.contains(id);
        if protected && (state.deadline.is_none() || self.vault.locking.load(Ordering::Acquire) > 0)
        {
            return Err(ColdCoreError::CryptoAuthFailed);
        }
        if title.trim().is_empty() {
            return Err(invalid_arg("empty title"));
        }
        if !protected {
            let engine = lock_or_err(&self.engine)?;
            if engine.get_document(id)?.is_some_and(|r| r.is_locked) {
                return Err(ColdCoreError::CryptoAuthFailed);
            }
            engine.update_title(id, title)?;
            return Ok(());
        }
        let result = self.rename_protected(&mut state, id, title);
        self.vault.finish_content(&mut state, result)
    }
}

macro_rules! private_debug {
    ($($t:ty),+) => {$(
        impl std::fmt::Debug for $t {
            fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {
                f.write_str(concat!(stringify!($t),"([REDACTED])"))
            }
        }
    )+};
}
private_debug!(
    DocumentSession,
    WorkspaceStore,
    DocumentMetaRecord,
    PageMetaRecord,
    VaultCredential
);
