//! A vault generation commits only after all staged records authenticate.
use super::{
    build_manifest, build_updated_basenote, check_page_count, cleanup_old_generations,
    collect_page_blob_refs, compute_schema_checksum, ensure_package_dirs, HEADER,
};
use crate::atomic_io::write_atomic;
use crate::chunk_store::{chunk_path, pdf_path, sha256_hex};
use crate::recovery::RecoveryCleanupGuard;
use crate::DocError::{CorruptPackage, CryptoAuthFailed};
use crate::{
    atomic_io,
    basenote::{basenote_filename, page_filename},
    chunk_store,
    manifest::validate_raw_inkb_stroke_chunk,
    path_guard, BaseNoteMeta, DocError, LnoteManifest, LnotePackager, PageRecord, Sha256Hex,
};
use std::io::Read;
use std::path::PathBuf;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

#[derive(Debug, Clone, Copy)]
pub enum RecordKind {
    BaseNote,
    Page,
    Chunk,
    Attachment,
}

/// Bound to one document. Implementations authenticate the wrapped DEK before opening content.
pub trait ContentSealer {
    fn document_id(&self) -> &str;
    fn header(&self) -> Vec<u8>;
    fn seal(&mut self, kind: RecordKind, bytes: &[u8]) -> Result<Vec<u8>>;
    fn open(&mut self, kind: RecordKind, bytes: &[u8]) -> Result<Vec<u8>>;
}

type Pages = BTreeMap<String, PageRecord>;
type Blobs = [(Sha256Hex, Vec<u8>)];
type Result<T> = std::result::Result<T, DocError>;

/// Plaintext digests are ephemeral. Pages on disk always point at authenticated ciphertext.
#[derive(Default)]
struct Index {
    chunks: BTreeMap<String, String>,
    pdfs: BTreeMap<String, String>,
}

#[derive(Default)]
struct References {
    chunks: BTreeSet<String>,
    pdfs: BTreeSet<String>,
    strokes: BTreeMap<String, u32>,
}

impl References {
    fn add(&mut self, page: &PageRecord) -> Result<()> {
        collect_page_blob_refs(page, &mut self.chunks, &mut self.pdfs);
        for layer in &page.layers {
            if let Some(hash) = &layer.stroke_chunk {
                if self
                    .strokes
                    .insert(hash.clone(), layer.stroke_count)
                    .is_some_and(|old| old != layer.stroke_count)
                {
                    return Err(CorruptPackage);
                }
            } else if layer.stroke_count != 0 {
                return Err(CorruptPackage);
            }
        }
        Ok(())
    }

    fn check_ink(&self, hash: &str, raw: &[u8]) -> Result<()> {
        if let Some(&count) = self.strokes.get(hash) {
            validate_raw_inkb_stroke_chunk(raw).map_err(|_| CorruptPackage)?;
            if crate::decode_strokes_inkb(raw)
                .map_err(|_| CorruptPackage)?
                .len()
                != count as usize
            {
                return Err(CorruptPackage);
            }
        }
        Ok(())
    }
}

pub struct SealedPackage<'a> {
    root: PathBuf,
    key: Box<dyn ContentSealer + 'a>,
    committed: bool,
}

impl std::fmt::Debug for SealedPackage<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SealedPackage([REDACTED])")
    }
}

fn blob_path(root: &Path, hash: &str, pdf: bool) -> Result<PathBuf> {
    let path = if pdf { pdf_path } else { chunk_path };
    path(root, hash)
}

fn json(value: &impl serde::Serialize) -> Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|_| CorruptPackage)
}

fn read_header(root: &Path) -> Result<Vec<u8>> {
    // INKD prefix, wrapped key, then up to 256 bytes of document ID.
    const MAX_HEADER: u64 = 8 + 60 + 256;
    let (file, len) = path_guard::open_file(&root.join(HEADER))?.ok_or(CorruptPackage)?;
    if len > MAX_HEADER {
        return Err(CorruptPackage);
    }
    let mut bytes = Vec::new();
    file.take(MAX_HEADER + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

impl<'a> SealedPackage<'a> {
    fn check_empty(root: &Path) -> Result<()> {
        super::require_plain(root)?;
        if root.try_exists()? && fs::read_dir(root)?.next().is_some() {
            return Err(CorruptPackage);
        }
        Ok(())
    }

    pub fn header(root: &Path, id: &str) -> Result<(LnoteManifest, Vec<u8>)> {
        let m = LnotePackager::open_manifest(root)?;
        if !m.encrypted_vault {
            return Err(CorruptPackage);
        }
        if m.document_id != id {
            return Err(CryptoAuthFailed);
        }
        Ok((m, read_header(root)?))
    }

    pub fn new(
        root: &Path,
        make_key: impl FnOnce() -> Result<Box<dyn ContentSealer + 'a>>,
    ) -> Result<Self> {
        Self::check_empty(root)?;
        Ok(Self {
            root: root.into(),
            key: make_key()?,
            committed: false,
        })
    }

    pub fn open(root: &Path, key: Box<dyn ContentSealer + 'a>) -> Result<Self> {
        let mut pkg = Self {
            root: root.into(),
            key,
            committed: true,
        };
        pkg.base()?;
        Ok(pkg)
    }

    fn manifest(&self) -> Result<LnoteManifest> {
        let (m, header) = Self::header(&self.root, self.key.document_id())?;
        if header != self.key.header() {
            return Err(CryptoAuthFailed);
        }
        Ok(m)
    }

    fn read_base(&mut self, root: &Path, m: &LnoteManifest) -> Result<BaseNoteMeta> {
        let bytes = path_guard::read_file(&root.join(basenote_filename(m.active_generation)))?
            .ok_or(DocError::MissingBaseNote)?;
        let raw = self.key.open(RecordKind::BaseNote, &bytes)?;
        let base: BaseNoteMeta = serde_json::from_slice(&raw).map_err(|_| CorruptPackage)?;
        base.validate()?;
        if !base.is_locked
            || base.vault_header_chunk.is_some()
            || base.document_id != m.document_id
            || m.active_generation.is_none()
            || base.page_generations.len() != base.page_order.len()
            || base.page_order.iter().collect::<BTreeSet<_>>().len() != base.page_order.len()
            || base
                .page_order
                .iter()
                .any(|id| !base.page_generations.contains_key(id))
            || m.page_count as usize != base.page_order.len()
            || m.schema_checksum.as_ref()
                != Some(&compute_schema_checksum(&bytes, &base.page_order))
        {
            return Err(CorruptPackage);
        }
        Ok(base)
    }

    pub fn base(&mut self) -> Result<BaseNoteMeta> {
        let m = self.manifest()?;
        self.read_base(&self.root.clone(), &m)
    }

    fn read_page(&mut self, root: &Path, id: &str, base: &BaseNoteMeta) -> Result<PageRecord> {
        let generation = *base.page_generations.get(id).ok_or(CorruptPackage)?;
        let path = root.join("pages").join(page_filename(id, Some(generation)));
        let bytes =
            path_guard::read_file(&path)?.ok_or_else(|| DocError::MissingPage(id.into()))?;
        let raw = self.key.open(RecordKind::Page, &bytes)?;
        let page: PageRecord = serde_json::from_slice(&raw).map_err(|_| CorruptPackage)?;
        page.validate()?;
        if page.id != id {
            return Err(CorruptPackage);
        }
        check_page_count(&page)?;
        Ok(page)
    }

    pub fn page(&mut self, id: &str) -> Result<PageRecord> {
        let base = self.base()?;
        self.read_page(&self.root.clone(), id, &base)
    }

    fn blob(&mut self, root: &Path, hash: &str, pdf: bool) -> Result<Vec<u8>> {
        let path = blob_path(root, hash, pdf)?;
        let (file, len) = path_guard::open_file(&path)?.ok_or(CorruptPackage)?;
        let cap = if pdf {
            u64::MAX
        } else {
            chunk_store::MAX_COMPRESSED_CHUNK_BYTES + 34
        };
        if len > cap {
            return Err(CorruptPackage);
        }
        let mut bytes = Vec::new();
        file.take(cap).read_to_end(&mut bytes)?;
        let kind = if pdf {
            RecordKind::Attachment
        } else {
            RecordKind::Chunk
        };
        let plain = self.key.open(kind, &bytes)?;
        if sha256_hex(&bytes) != hash {
            return Err(CorruptPackage);
        }
        if pdf {
            Ok(plain)
        } else {
            chunk_store::decompress_zstd_capped(&plain).map_err(|_| CorruptPackage)
        }
    }

    pub fn read_chunk(&mut self, hash: &str) -> Result<Vec<u8>> {
        self.manifest()?;
        self.blob(&self.root.clone(), hash, false)
    }

    pub fn read_pdf(&mut self, hash: &str) -> Result<Vec<u8>> {
        self.manifest()?;
        self.blob(&self.root.clone(), hash, true)
    }

    /// Authenticate all active records. Ordinary opens and saves leave clean pages alone.
    pub fn verify_full(&mut self) -> Result<()> {
        self.checked_references().map(drop)
    }

    fn checked_references(&mut self) -> Result<References> {
        let base = self.base()?;
        let root = self.root.clone();
        let mut refs = References::default();
        let mut total = 0u64;
        for id in &base.page_order {
            let page = self.read_page(&root, id, &base)?;
            total += u64::from(page.stroke_count_before_saving);
            refs.add(&page)?;
        }
        if total != base.stroke_count_before_saving {
            return Err(CorruptPackage);
        }
        for hash in &refs.chunks {
            refs.check_ink(hash, &self.blob(&root, hash, false)?)?;
        }
        for hash in &refs.pdfs {
            self.blob(&root, hash, true)?;
        }
        Ok(refs)
    }

    pub fn gc(&mut self) -> Result<usize> {
        let refs = self.checked_references()?;
        chunk_store::gc_checked(&self.root, &refs.chunks, &refs.pdfs)
    }

    /// Search only the previous versions of edited pages, and only for supplied raw digests. An old
    /// blob that cannot be read is no reuse: damage there must not keep new ink off the disk.
    fn reuse(
        &mut self,
        old: &BTreeSet<String>,
        supplied: &Blobs,
        pdf: bool,
    ) -> BTreeMap<String, String> {
        let mut wanted: BTreeSet<_> = supplied.iter().map(|(h, _)| h.as_str()).collect();
        let mut found = BTreeMap::new();
        for hash in old {
            if wanted.is_empty() {
                break;
            }
            let Ok(raw) = self.blob(&self.root.clone(), hash, pdf) else {
                continue;
            };
            let digest = sha256_hex(&raw);
            if wanted.remove(digest.as_str()) {
                found.insert(digest, hash.clone());
            }
        }
        found
    }

    fn put(
        &mut self,
        root: &Path,
        blobs: &Blobs,
        index: &mut BTreeMap<String, String>,
        written: &mut BTreeSet<String>,
        pdf: bool,
    ) -> Result<()> {
        for (hash, bytes) in blobs {
            if (!pdf && bytes.len() > chunk_store::MAX_DECOMPRESSED_CHUNK_BYTES)
                || sha256_hex(bytes) != *hash
            {
                return Err(CorruptPackage);
            }
            if index.contains_key(hash) {
                continue;
            }
            let sealed = if pdf {
                self.key.seal(RecordKind::Attachment, bytes)?
            } else {
                self.key
                    .seal(RecordKind::Chunk, &chunk_store::compress_zstd(bytes)?)?
            };
            let name = sha256_hex(&sealed);
            write_atomic(&blob_path(root, &name, pdf)?, &sealed)?;
            written.insert(name.clone());
            index.insert(hash.clone(), name);
        }
        Ok(())
    }

    /// Supply raw SHA-256 references for new blobs, or existing sealed references from `page()`.
    pub fn save(
        &mut self,
        base: &BaseNoteMeta,
        dirty: &[PageRecord],
        chunks: &Blobs,
        pdfs: &Blobs,
    ) -> Result<LnoteManifest> {
        self.commit(&self.root.clone(), base, dirty, chunks, pdfs)
    }

    /// Standalone encrypted backup, including unsaved edits and all referenced blobs.
    pub fn snapshot(
        &mut self,
        dir: &Path,
        base: &BaseNoteMeta,
        dirty: &[PageRecord],
        chunks: &Blobs,
        pdfs: &Blobs,
    ) -> Result<PathBuf> {
        path_guard::metadata_without_links(dir)?;
        let target = crate::recovery::next_snapshot_path(dir, "")?;
        self.commit(&target, base, dirty, chunks, pdfs)?;
        let mut guard = RecoveryCleanupGuard::new(target.clone());
        let source = std::mem::replace(&mut self.root, target.clone());
        let verified = self.verify_full();
        self.root = source;
        verified?;
        guard.defuse();
        self.mark_and_prune(dir, &target, &base.document_id);
        Ok(target)
    }

    fn mark_and_prune(&mut self, dir: &Path, target: &Path, id: &str) {
        const MARKER: &str = "recovery-sealed";
        let Ok(live) = self.root.canonicalize() else {
            return;
        };
        let marker = |path: &Path| {
            format!(
                "snapshot:{}",
                path.file_name().unwrap_or_default().to_string_lossy()
            )
        };
        let Ok(bytes) = self
            .key
            .seal(RecordKind::Attachment, marker(target).as_bytes())
        else {
            return;
        };
        if write_atomic(&target.join(MARKER), &bytes).is_err() {
            return;
        }
        let header = self.key.header();
        crate::recovery::prune_snapshots(dir, target, id, "", false, |path| {
            if !path.canonicalize().is_ok_and(|p| p != live)
                || !Self::header(path, id).is_ok_and(|(_, h)| h == header)
            {
                return false;
            }
            let Ok(Some((file, len))) = path_guard::open_file(&path.join(MARKER)) else {
                return false;
            };
            if len != bytes.len() as u64 {
                return false;
            }
            let mut data = Vec::new();
            file.take(len).read_to_end(&mut data).is_ok()
                && self
                    .key
                    .open(RecordKind::Attachment, &data)
                    .is_ok_and(|plain| plain == marker(path).as_bytes())
        });
    }

    fn check_blobs(
        &mut self,
        target: &Path,
        refs: &References,
        written: &References,
    ) -> Result<()> {
        for (pdf, names, new) in [
            (false, &refs.chunks, &written.chunks),
            (true, &refs.pdfs, &written.pdfs),
        ] {
            for hash in new {
                let raw = self.blob(target, hash, pdf)?;
                if !pdf {
                    refs.check_ink(hash, &raw)?;
                }
            }
            for hash in names.difference(new) {
                let path = blob_path(&self.root, hash, pdf)?;
                if target == self.root {
                    if !path_guard::metadata_without_links(&path)?.is_some_and(|m| m.is_file()) {
                        return Err(CorruptPackage);
                    }
                } else {
                    // The authenticated page supplies the digest of the sealed bytes.
                    let bytes = path_guard::read_file(&path)?.ok_or(CorruptPackage)?;
                    if !bytes.starts_with(b"INKE") || sha256_hex(&bytes) != *hash {
                        return Err(CorruptPackage);
                    }
                    write_atomic(&blob_path(target, hash, pdf)?, &bytes)?;
                }
            }
        }
        Ok(())
    }

    fn prepare_pages(
        &mut self,
        previous: Option<&BaseNoteMeta>,
        updated: &mut BaseNoteMeta,
        dirty: &[PageRecord],
        snapshot: bool,
    ) -> Result<(Pages, References)> {
        let mut pages = Pages::new();
        let mut old = References::default();
        let ids: BTreeSet<_> = updated.page_order.iter().collect();
        if ids.len() != updated.page_order.len() {
            return Err(CorruptPackage);
        }
        let mut total = previous.map_or(0, |b| b.stroke_count_before_saving);
        for p in dirty {
            p.validate()?;
            check_page_count(p)?;
            if pages.insert(p.id.clone(), p.clone()).is_some() {
                return Err(CorruptPackage);
            }
        }
        // Subtract only replaced or deleted pages from the authenticated previous total.
        if let Some(base) = previous {
            let root = self.root.clone();
            for id in &base.page_order {
                if pages.contains_key(id) || !ids.contains(id) {
                    let page = self.read_page(&root, id, base)?;
                    total = total
                        .checked_sub(u64::from(page.stroke_count_before_saving))
                        .ok_or(CorruptPackage)?;
                    if pages.contains_key(id) {
                        old.add(&page)?;
                    }
                } else if snapshot {
                    pages.insert(id.clone(), self.read_page(&root, id, base)?);
                }
            }
        }
        // A retained sealed name needs only an existence check, even if another layer changed.
        for p in dirty {
            for hash in p
                .layers
                .iter()
                .filter_map(|l| l.stroke_chunk.as_ref())
                .chain(&p.attachment_chunk)
            {
                old.chunks.remove(hash);
            }
            if let Some(ptr) = &p.pdf_pointer {
                old.pdfs.remove(&ptr.pdf_hash);
            }
            total = total
                .checked_add(u64::from(p.stroke_count_before_saving))
                .ok_or(CorruptPackage)?;
        }
        for id in ids {
            if !pages.contains_key(id)
                && !previous.is_some_and(|b| b.page_generations.contains_key(id))
            {
                return Err(CorruptPackage);
            }
        }
        updated.stroke_count_before_saving = total;
        Ok((pages, old))
    }

    fn write_pages(
        &mut self,
        target: &Path,
        updated: &mut BaseNoteMeta,
        pages: &mut Pages,
        generation: u64,
        index: &Index,
    ) -> Result<References> {
        let mut refs = References::default();
        for (id, p) in pages {
            updated.page_generations.insert(id.clone(), generation);
            for hash in p
                .layers
                .iter_mut()
                .filter_map(|l| l.stroke_chunk.as_mut())
                .chain(&mut p.attachment_chunk)
            {
                if let Some(name) = index.chunks.get(hash) {
                    hash.clone_from(name);
                }
            }
            if let Some(ptr) = &mut p.pdf_pointer {
                if let Some(name) = index.pdfs.get(&ptr.pdf_hash) {
                    ptr.pdf_hash.clone_from(name);
                }
            }
            let path = target
                .join("pages")
                .join(page_filename(id, Some(generation)));
            refs.add(p)?;
            let plain = json(p)?;
            let bytes = self.key.seal(RecordKind::Page, &plain)?;
            write_atomic(&path, &bytes)?;
            let stored = path_guard::read_file(&path)?.ok_or(CorruptPackage)?;
            if self.key.open(RecordKind::Page, &stored)? != plain {
                return Err(CorruptPackage);
            }
        }
        Ok(refs)
    }

    fn commit(
        &mut self,
        target: &Path,
        base: &BaseNoteMeta,
        dirty: &[PageRecord],
        chunks: &Blobs,
        pdfs: &Blobs,
    ) -> Result<LnoteManifest> {
        let snapshot = target != self.root;
        let (previous, old_gen) = if self.committed {
            let m = self.manifest()?;
            (
                Some(self.read_base(&self.root.clone(), &m)?),
                m.active_generation.ok_or(CorruptPackage)?,
            )
        } else {
            Self::check_empty(&self.root)?;
            (None, 0)
        };
        let generation = if snapshot {
            1
        } else {
            old_gen.checked_add(1).ok_or(CorruptPackage)?
        };
        if base.document_id != self.key.document_id() {
            return Err(CryptoAuthFailed);
        }
        let mut updated = build_updated_basenote(base, previous.as_ref(), dirty, generation);
        updated.is_locked = true;
        updated.vault_header_chunk = None;
        updated.thumb_file = None;
        updated.validate()?;
        let (mut pages, old) =
            self.prepare_pages(previous.as_ref(), &mut updated, dirty, snapshot)?;
        let mut index = Index {
            chunks: self.reuse(&old.chunks, chunks, false),
            pdfs: self.reuse(&old.pdfs, pdfs, true),
        };
        let required = chunks
            .iter()
            .chain(pdfs)
            .fold(4096u64, |n, (_, b)| n.saturating_add(b.len() as u64));
        atomic_io::ensure_disk_space(target, required)?;
        let mut guard = None;
        if snapshot || !target.try_exists()? {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::create_dir(target)?;
            guard = Some(RecoveryCleanupGuard::new(target.to_owned()));
        }
        ensure_package_dirs(target)?;
        if generation == 1 {
            write_atomic(&target.join(HEADER), &self.key.header())?;
        }
        let mut written = References::default();
        self.put(
            target,
            chunks,
            &mut index.chunks,
            &mut written.chunks,
            false,
        )?;
        self.put(target, pdfs, &mut index.pdfs, &mut written.pdfs, true)?;
        let refs = self.write_pages(target, &mut updated, &mut pages, generation, &index)?;
        self.check_blobs(target, &refs, &written)?;
        let bytes = self.key.seal(RecordKind::BaseNote, &json(&updated)?)?;
        write_atomic(&target.join(basenote_filename(Some(generation))), &bytes)?;
        let m = build_manifest(
            target,
            &updated,
            &bytes,
            Some(generation),
            None,
            crate::VAULT_READER,
        )?;
        self.read_base(target, &m)?;
        write_atomic(&target.join("manifest.lnm"), &json(&m)?)?;
        if !snapshot {
            self.committed = true;
        }
        if let Some(g) = &mut guard {
            g.defuse();
        }
        // The manifest swap is durable. A later save can retry stale file removal.
        let _ = cleanup_old_generations(target, &updated, generation);
        Ok(m)
    }
}
