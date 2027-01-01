use ink_storage::vault::{
    ContentKind, Credential, VaultError, VaultKeyHeader, VaultSession, VaultStatus,
};

#[test]
fn vault_real_argon2id_chacha20_roundtrip() {
    let mut vault = VaultSession::default();
    let pass = "not-a-real-passphrase7";
    let recovery = vault.create(pass).unwrap();
    assert_eq!(recovery.as_bytes().len(), 24);
    let bytes = vault.header().unwrap().to_bytes();
    assert_eq!(&bytes[..6], b"INKV\x01\x00");
    assert_eq!(&bytes[6..18], &[0, 0, 1, 0, 3, 0, 0, 0, 4, 0, 0, 0]);
    let note = vault.wrap_new_note_dek("doc").unwrap();
    let plain = vec![0x27; 65536];
    let sealed = vault
        .encrypt(&note, "doc", ContentKind::Chunk, &plain)
        .unwrap();
    assert_eq!(&sealed[..6], b"INKE\x01\x00");
    assert!(!sealed.windows(32).any(|w| w == &plain[..32]));
    vault.lock();
    let mut loaded = VaultSession::from_header(VaultKeyHeader::from_bytes(&bytes).unwrap());
    assert_eq!(loaded.status(), VaultStatus::Locked);
    loaded.unlock(Credential::Passphrase(pass)).unwrap();
    assert_eq!(
        *loaded
            .decrypt(&note, "doc", ContentKind::Chunk, &sealed)
            .unwrap(),
        plain
    );
}

#[test]
fn vault_weak_passphrase_rejected_before_kdf() {
    for pass in ["1234567", "abcdefgh", "Üç1", "12345678", "!@#$%^&*"] {
        let mut vault = VaultSession::default();
        assert_eq!(vault.create(pass).unwrap_err(), VaultError::WeakPassphrase);
        assert_eq!(vault.status(), VaultStatus::NotCreated);
    }
}

use ink_doc::{
    chunk_store::sha256_hex, BaseNoteMeta, DocError, HlcTimestamp, LnotePackager as Pack,
    PageRecord,
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn snapshot_tree_bytes(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(snapshot_tree_bytes(&path));
        } else {
            files.insert(path.clone(), fs::read(path).unwrap());
        }
    }
    files
}

fn assert_sealed(root: &Path) {
    for (name, bytes) in snapshot_tree_bytes(root) {
        assert!(!name.to_string_lossy().contains(".tmp."));
        let leaked = bytes.windows(7).any(|w| w == b"secret-");
        assert!(!leaked, "{}", name.display());
        if !name.ends_with("manifest.lnm") && !name.ends_with("note.inkd") {
            assert!(bytes.starts_with(b"INKE"), "{}", name.display());
        }
    }
}

#[test]
fn sealed_generations_recovery_and_authentication() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let temp = Scratch(std::env::temp_dir().join(format!("sealed-{}-{now}", std::process::id())));
    let root = temp.0.join("note.lnote");
    let recovery = temp.0.join(".recovery");
    let mut vault = VaultSession::default();
    vault.create("example-pass1").unwrap();
    let mut base: BaseNoteMeta = serde_json::from_value(serde_json::json!({
        "documentId":"doc","title":"secret-title","docKind":"notebook","orderKey":"a",
        "tags":[],"strokeCountBeforeSaving":2,"pageOrder":["one","two"],"isLocked":true,
        "defaultTemplate":{"kind":"secret-template"},"createdAtMs":1,
        "updatedHlc":HlcTimestamp{wall_ms:1,logical:0,replica_id:1}
    }))
    .unwrap();
    let mut ink = b"INKB\x01\0\x01\0\0\0secret-stroke123".to_vec();
    ink.extend([0; 9]);
    ink.extend(b"\x0bINKS\x01\x21\x01\0\0\0\0");
    let blob = |data: &[u8]| (sha256_hex(data), data.to_vec());
    let chunks = [blob(&ink), blob(b"secret-attachment")];
    let pdfs = [blob(b"secret-pdf")];
    let page: PageRecord = serde_json::from_value(serde_json::json!({
        "id":"one","widthPt":595,"heightPt":842,"rotationDeg":0,"expandMarginsPt":[0,0,0,0],
        "layers":[{"id":"ink","name":"secret-layer","visible":true,"locked":false,
        "opacity":1,"strokeChunk":chunks[0].0,"strokeCount":1}],"strokeCountBeforeSaving":1,
        "attachmentChunk":chunks[1].0,"ocrDirty":false,"editedAtMs":1,
        "pdfPointer":ink_doc::PdfPagePointer{pdf_hash:pdfs[0].0.clone(),page_index:0}
    }))
    .unwrap();
    let mut second = page.clone();
    second.id = "two".into();
    let pages = [page, second];
    let mut pkg = vault.new_package(&root, "doc").unwrap();
    let first = pkg.save(&base, &pages, &chunks, &pdfs).unwrap();
    assert!(first.encrypted_vault);
    assert_eq!(first.min_reader, 4);
    assert_eq!(first.pdf_count, 1);
    pkg.verify_full().unwrap();
    assert!(matches!(
        Pack::open_manifest_with_max_reader(&root, 3),
        Err(DocError::UnsupportedFormat { .. })
    ));
    let old = snapshot_tree_bytes(&root.join("chunks"));
    assert_eq!(old.len(), 2);
    for (name, bytes) in &old {
        assert!(name.ends_with(format!("{}.zst", sha256_hex(bytes))));
    }
    let times = || {
        old.keys()
            .map(|p| fs::metadata(p).unwrap().modified().unwrap())
            .collect::<Vec<_>>()
    };
    let before = times();
    base.title.push_str("-two");
    pkg.save(&base, &pages, &chunks, &pdfs).unwrap();
    assert_eq!(snapshot_tree_bytes(&root.join("chunks")), old);
    assert_eq!(before, times());
    assert_eq!(pkg.gc().unwrap(), 0);
    base.title.push_str("-dirty");
    let personal = pkg.snapshot(&recovery, &base, &[], &[], &[]).unwrap();
    let marker = personal.join("recovery-sealed");
    fs::remove_file(marker).unwrap();
    let live = pkg.snapshot(&recovery, &base, &[], &[], &[]).unwrap();
    drop(pkg);
    verify_snapshot_retention(&mut vault, &recovery, &base, &personal, &live);
    let mut pkg = vault.open_package(&root, "doc").unwrap();
    assert_eq!(pkg.base().unwrap().title, "secret-title-two");
    assert_eq!(pkg.base().unwrap().default_template, base.default_template);
    let stored = pkg.page("one").unwrap();
    assert_eq!(stored.layers[0].name, "secret-layer");
    let hash = stored.layers[0].stroke_chunk.as_ref().unwrap();
    assert_ne!(hash, &chunks[0].0);
    assert_eq!(pkg.read_chunk(hash).unwrap(), ink);
    let attachment = stored.attachment_chunk.unwrap();
    let pdf = stored.pdf_pointer.unwrap().pdf_hash;
    assert_eq!(pkg.read_chunk(&attachment).unwrap(), chunks[1].1);
    assert_eq!(pkg.read_pdf(&pdf).unwrap(), pdfs[0].1);
    fs::create_dir(root.join("basenote.v3.json")).unwrap();
    assert!(pkg.save(&base, &pages, &chunks, &pdfs).is_err());
    drop(pkg);
    let mut previous = vault.open_package(&root, "doc").unwrap();
    assert_eq!(previous.base().unwrap().title, "secret-title-two");
    verify_partial_save(&root, &mut previous, &base);
    drop(previous);
    assert_sealed(&temp.0);
    verify_access(&temp.0, &mut vault, base, &pages, &chunks, &pdfs);
}

fn verify_snapshot_retention(
    vault: &mut VaultSession,
    recovery: &Path,
    base: &BaseNoteMeta,
    personal: &Path,
    live: &Path,
) {
    let alias = recovery
        .join("..")
        .join(recovery.file_name().unwrap())
        .join(live.file_name().unwrap());
    let mut pkg = vault.open_package(&alias, "doc").unwrap();
    let oldest = pkg.snapshot(recovery, base, &[], &[], &[]).unwrap();
    for _ in 0..4 {
        pkg.snapshot(recovery, base, &[], &[], &[]).unwrap();
    }
    let snap = pkg.snapshot(recovery, base, &[], &[], &[]).unwrap();
    drop(pkg);
    assert!(!oldest.exists());
    assert!(personal.exists() && live.exists());
    assert_eq!(fs::read_dir(recovery).unwrap().count(), 7);
    let mut backup = vault.open_package(&snap, "doc").unwrap();
    assert_eq!(backup.base().unwrap().title, base.title);
    backup.verify_full().unwrap();
    assert_eq!(backup.base().unwrap().stroke_count_before_saving, 2);
}

fn assert_auth<T>(result: Result<T, DocError>) {
    assert!(matches!(result.err(), Some(DocError::CryptoAuthFailed)));
}

fn verify_access(
    dir: &Path,
    vault: &mut VaultSession,
    mut base: BaseNoteMeta,
    pages: &[PageRecord],
    chunks: &[(String, Vec<u8>)],
    pdfs: &[(String, Vec<u8>)],
) {
    let root = dir.join("note.lnote");
    let recovery = dir.join(".recovery");
    let before = snapshot_tree_bytes(&root);
    assert_auth(Pack::open_basenote(&root));
    assert_auth(Pack::save_basenote_only(&root, &base));
    assert!(ink_doc::chunk_store::put_chunk(&root, b"secret-attachment").is_err());
    assert!(Pack::put_pdf_dedup(&root, b"secret-pdf").is_err());
    let mut wrong = VaultSession::default();
    assert_auth(wrong.open_package(&root, "doc"));
    wrong.create("example-pass2").unwrap();
    assert_auth(wrong.open_package(&root, "doc"));
    assert_eq!(before, snapshot_tree_bytes(&root));
    let other = dir.join("other");
    base.document_id = "other".into();
    vault
        .new_package(&other, "other")
        .unwrap()
        .save(&base, pages, chunks, pdfs)
        .unwrap();
    let path = root.join("pages/pone.v4.lpage");
    let mut damaged = fs::read(&path).unwrap();
    damaged[20] ^= 1;
    for bad in [
        damaged,
        fs::read(other.join("pages/pone.v1.lpage")).unwrap(),
    ] {
        fs::write(&path, bad).unwrap();
        let state = snapshot_tree_bytes(&root);
        let mut package = vault.open_package(&root, "doc").unwrap();
        assert_auth(package.page("one"));
        assert_auth(package.verify_full());
        assert_eq!(state, snapshot_tree_bytes(&root));
    }
    fs::write(&path, b"{}").unwrap();
    assert!(matches!(
        vault.open_package(&root, "doc").unwrap().page("one"),
        Err(DocError::CorruptPackage)
    ));
    let mut m = Pack::open_manifest(&root).unwrap();
    m.encrypted_vault = false;
    fs::write(root.join("manifest.lnm"), serde_json::to_vec(&m).unwrap()).unwrap();
    assert!(matches!(
        Pack::open_basenote(&root),
        Err(DocError::CorruptPackage)
    ));
    fs::remove_file(root.join("manifest.lnm")).unwrap();
    assert!(Pack::save_dirty_pages(&root, &base, pages, chunks, &recovery).is_err());
    assert!(ink_doc::recovery::scan_recoverable_pages(&root).is_err());
}

fn verify_partial_save(
    root: &Path,
    previous: &mut ink_doc::SealedPackage<'_>,
    base: &BaseNoteMeta,
) {
    fs::remove_dir(root.join("basenote.v3.json")).unwrap();
    let broken = root.join("pages/ptwo.v2.lpage");
    let mut bytes = fs::read(&broken).unwrap();
    bytes[20] ^= 1;
    fs::write(&broken, &bytes).unwrap();
    let mut edited = previous.page("one").unwrap();
    edited.layers[0].name = "secret-edit".into();
    #[cfg(windows)]
    let undeletable = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(root.join("basenote.v2.json"))
            .unwrap()
    };
    previous.save(base, &[edited], &[], &[]).unwrap();
    #[cfg(windows)]
    {
        assert!(root.join("basenote.v2.json").exists());
        drop(undeletable);
    }
    assert_eq!(fs::read(&broken).unwrap(), bytes);
    assert_auth(previous.page("two"));
    assert_auth(previous.verify_full());
    bytes[20] ^= 1;
    fs::write(&broken, &bytes).unwrap();
    previous.verify_full().unwrap();
    assert_eq!(previous.page("one").unwrap().layers[0].name, "secret-edit");

    let mut page = previous.page("one").unwrap();
    let pdf = &page.pdf_pointer.as_ref().unwrap().pdf_hash;
    let path = ink_doc::chunk_store::pdf_path(root, pdf).unwrap();
    let mut bytes = fs::read(&path).unwrap();
    fs::remove_file(&path).unwrap();
    let dirty = std::slice::from_ref(&page);
    assert!(previous.save(base, dirty, &[], &[]).is_err());
    assert_eq!(
        Pack::open_manifest(root).unwrap().active_generation,
        Some(3)
    );
    bytes[20] ^= 1;
    fs::write(&path, &bytes).unwrap();
    let attachment =
        ink_doc::chunk_store::chunk_path(root, page.attachment_chunk.as_ref().unwrap()).unwrap();
    let mut data = fs::read(&attachment).unwrap();
    data[20] ^= 1;
    fs::write(&attachment, &data).unwrap();
    let mut ink = previous
        .read_chunk(page.layers[0].stroke_chunk.as_ref().unwrap())
        .unwrap();
    ink[10] ^= 1;
    let hash = sha256_hex(&ink);
    page.layers[0].stroke_chunk = Some(hash.clone());
    previous
        .save(base, std::slice::from_ref(&page), &[(hash, ink)], &[])
        .unwrap();
    data[20] ^= 1;
    fs::write(&attachment, data).unwrap();
    assert_auth(previous.read_pdf(pdf));
    assert_auth(previous.verify_full());
    bytes[20] ^= 1;
    fs::write(&path, bytes).unwrap();
    previous.verify_full().unwrap();
}

#[test]
fn new_ink_is_saved_over_a_damaged_old_chunk() {
    let temp = Scratch(std::env::temp_dir().join(format!("sealed-damage-{}", std::process::id())));
    let root = temp.0.join("note.lnote");
    let mut vault = VaultSession::default();
    vault.create("example-pass1").unwrap();
    let base: BaseNoteMeta = serde_json::from_value(serde_json::json!({
        "documentId":"doc","title":"t","docKind":"notebook","orderKey":"a","tags":[],
        "strokeCountBeforeSaving":0,"pageOrder":["one"],"isLocked":true,"defaultTemplate":{},
        "createdAtMs":1,"updatedHlc":HlcTimestamp{wall_ms:1,logical:0,replica_id:1}
    }))
    .unwrap();
    let page = |attachment: &[u8]| -> PageRecord {
        serde_json::from_value(serde_json::json!({
            "id":"one","widthPt":595,"heightPt":842,"rotationDeg":0,"expandMarginsPt":[0,0,0,0],
            "layers":[],"strokeCountBeforeSaving":0,"attachmentChunk":sha256_hex(attachment),
            "ocrDirty":false,"editedAtMs":1
        }))
        .unwrap()
    };
    let blob = |data: &[u8]| (sha256_hex(data), data.to_vec());
    let mut pkg = vault.new_package(&root, "doc").unwrap();
    pkg.save(&base, &[page(b"old")], &[blob(b"old")], &[])
        .unwrap();
    let old = pkg.page("one").unwrap().attachment_chunk.unwrap();
    let path = root.join("chunks").join(format!("{old}.zst"));
    for damage in [true, false] {
        if damage {
            fs::write(&path, b"INKE damaged").unwrap();
        } else {
            let _ = fs::remove_file(&path);
        }
        let new: &[u8] = if damage { b"new" } else { b"newer" };
        pkg.save(&base, &[page(new)], &[blob(new)], &[]).unwrap();
        let stored = pkg.page("one").unwrap().attachment_chunk.unwrap();
        assert_eq!(pkg.read_chunk(&stored).unwrap(), new);
        pkg.verify_full().unwrap();
        if damage {
            fs::write(root.join("chunks").join(format!("{stored}.zst")), b"x").unwrap();
        }
    }
}
