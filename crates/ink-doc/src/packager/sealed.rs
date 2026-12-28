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
        pkg.current()?;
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

    fn current(&mut self) -> Result<(LnoteManifest, BaseNoteMeta, Pages, Index)> {
        let m = self.manifest()?;
        let (base, pages, index) = self.verify(&self.root.clone(), &m)?;
        Ok((m, base, pages, index))
    }

    fn verify(&mut self, root: &Path, m: &LnoteManifest) -> Result<(BaseNoteMeta, Pages, Index)> {
        let base = self.read_base(root, m)?;
        let mut pages = BTreeMap::new();
        let mut index = Index::default();
        let mut total = 0u64;
        for id in &base.page_order {
            let page = self.read_page(root, id, &base)?;
            total += u64::from(page.stroke_count_before_saving);
            for layer in &page.layers {
                if let Some(hash) = &layer.stroke_chunk {
                    let raw = self.blob(root, hash, false)?;
                    validate_raw_inkb_stroke_chunk(&raw).map_err(|_| CorruptPackage)?;
                    if crate::decode_strokes_inkb(&raw)
                        .map_err(|_| CorruptPackage)?
                        .len()
                        != layer.stroke_count as usize
                    {
                        return Err(CorruptPackage);
                    }
                    index.chunks.insert(sha256_hex(&raw), hash.clone());
                } else if layer.stroke_count != 0 {
                    return Err(CorruptPackage);
                }
            }
            if let Some(hash) = &page.attachment_chunk {
                index
                    .chunks
                    .insert(sha256_hex(&self.blob(root, hash, false)?), hash.clone());
            }
            if let Some(ptr) = &page.pdf_pointer {
                index.pdfs.insert(
                    sha256_hex(&self.blob(root, &ptr.pdf_hash, true)?),
                    ptr.pdf_hash.clone(),
                );
            }
            if pages.insert(id.clone(), page).is_some() {
                return Err(CorruptPackage);
            }
        }
        if total != base.stroke_count_before_saving {
            return Err(CorruptPackage);
        }
        Ok((base, pages, index))
    }

    pub fn gc(&mut self) -> Result<usize> {
        let (_, _, pages, _) = self.current()?;
        let (mut chunks, mut pdfs) = (BTreeSet::new(), BTreeSet::new());
        for page in pages.values() {
            collect_page_blob_refs(page, &mut chunks, &mut pdfs);
        }
        chunk_store::gc_checked(&self.root, &chunks, &pdfs)
    }

    fn put(
        &mut self,
        root: &Path,
        blobs: &Blobs,
        index: &mut BTreeMap<String, String>,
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
        let result = self.commit(&self.root.clone(), base, dirty, chunks, pdfs)?;
        self.committed = true;
        Ok(result)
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
        let target = dir.join(format!("{}.lnote", ulid::Ulid::new()));
        self.commit(&target, base, dirty, chunks, pdfs)?;
        Ok(target)
    }

    fn copy_blobs(&self, target: &Path, index: &Index) -> Result<()> {
        let chunks = index
            .chunks
            .values()
            .map(|h| (h, chunk_path(Path::new(""), h)));
        let pdfs = index.pdfs.values().map(|h| (h, pdf_path(Path::new(""), h)));
        for (hash, rel) in chunks.chain(pdfs) {
            let rel = rel?;
            let bytes = path_guard::read_file(&self.root.join(&rel))?.ok_or(CorruptPackage)?;
            if sha256_hex(&bytes) != *hash {
                return Err(CorruptPackage);
            }
            write_atomic(&target.join(rel), &bytes)?;
        }
        Ok(())
    }

    fn write_pages(
        &mut self,
        target: &Path,
        updated: &mut BaseNoteMeta,
        pages: &mut Pages,
        generation: u64,
        index: &Index,
    ) -> Result<()> {
        updated.stroke_count_before_saving = 0;
        for id in &updated.page_order {
            let p = pages.get_mut(id).ok_or(CorruptPackage)?;
            updated.stroke_count_before_saving += u64::from(p.stroke_count_before_saving);
            if target == self.root && updated.page_generations.get(id) != Some(&generation) {
                continue;
            }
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
            let bytes = self.key.seal(RecordKind::Page, &json(p)?)?;
            write_atomic(&path, &bytes)?;
        }
        Ok(())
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
        let (previous, mut pages, mut index, old_gen) = if self.committed {
            let (m, old, pages, index) = self.current()?;
            (
                Some(old),
                pages,
                index,
                m.active_generation.ok_or(CorruptPackage)?,
            )
        } else {
            Self::check_empty(&self.root)?;
            (None, Pages::new(), Index::default(), 0)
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
        let mut changed = BTreeSet::new();
        for p in dirty {
            p.validate()?;
            check_page_count(p)?;
            if !changed.insert(&p.id) {
                return Err(CorruptPackage);
            }
            pages.insert(p.id.clone(), p.clone());
        }
        if updated.page_order.iter().collect::<BTreeSet<_>>().len() != updated.page_order.len() {
            return Err(CorruptPackage);
        }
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
        if snapshot {
            self.copy_blobs(target, &index)?;
        }
        self.put(target, chunks, &mut index.chunks, false)?;
        self.put(target, pdfs, &mut index.pdfs, true)?;
        self.write_pages(target, &mut updated, &mut pages, generation, &index)?;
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
        self.verify(target, &m)?;
        write_atomic(&target.join("manifest.lnm"), &json(&m)?)?;
        if let Some(g) = &mut guard {
            g.defuse();
        }
        cleanup_old_generations(target, &updated, generation)?;
        Ok(m)
    }
}
