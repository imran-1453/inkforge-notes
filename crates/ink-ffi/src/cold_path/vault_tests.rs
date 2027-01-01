const SECRET: &str = "Private-title-782403";
const PAPER: &str = "Secret-paper-927451";
const INK: &[u8; 16] = b"stroke-marker-01";
const PASS: &str = "Gökyüzü7";

fn pass(text: &str) -> VaultCredential {
    VaultCredential::Passphrase {
        utf8: text.as_bytes().to_vec(),
    }
}

fn biometric() -> VaultCredential {
    VaultCredential::Biometric {
        device_key: vec![42; 32],
    }
}

fn scan(dir: &Path) {
    for file in fs::read_dir(dir).unwrap() {
        let path = file.unwrap().path();
        if path.is_dir() {
            scan(&path);
        } else {
            assert_ne!(path.file_name().unwrap(), "thumb.webp");
            let bytes = fs::read(path).unwrap();
            for marker in [SECRET.as_bytes(), PAPER.as_bytes(), INK, b"INKB"] {
                assert!(!bytes.windows(marker.len()).any(|w| w == marker));
            }
        }
    }
}

#[test]
fn vault_damaged_header_is_never_replaced() {
    let dir = TestDir::new("damaged_vault");
    let path = dir.0.join("vault.inkv");
    fs::write(&path, b"INKV broken").unwrap();
    let s = DocumentSession::open(dir.path_str()).unwrap();
    assert!(matches!(
        s.create_vault(PASS.as_bytes().to_vec(), None),
        Err(ColdCoreError::CorruptPackage { .. })
    ));
    assert_eq!(fs::read(path).unwrap(), b"INKV broken");
    s.create_document("Plain".into(), None).unwrap();
}

#[test]
#[allow(clippy::too_many_lines)]
fn vault_bridge_lifecycle() {
    use ColdCoreError::{CryptoAuthFailed, InvalidArgument};
    use VaultStatus::{Locked, NotCreated, Unlocked};
    let dir = TestDir::new("vault_bridge");
    let s = DocumentSession::open(dir.path_str()).unwrap();
    let other = DocumentSession::open(dir.0.join(".").to_string_lossy().into()).unwrap();
    let store = WorkspaceStore::open(dir.path_str()).unwrap();
    assert_eq!(s.vault_status().unwrap(), NotCreated);
    assert!(matches!(
        s.create_vault(vec![255; 9], None),
        Err(InvalidArgument { .. })
    ));
    let key = s
        .create_vault(PASS.as_bytes().to_vec(), Some(vec![42; 32]))
        .unwrap();
    assert_eq!(key.len(), 24);
    assert_eq!(other.vault_status().unwrap(), Unlocked);
    let folder = store
        .create_folder("Folder".into(), None, "#112233".into())
        .unwrap()
        .folder_id;
    let paper = template_json("grid").replace("test", PAPER);
    sql(&s, "CREATE TRIGGER fail_page BEFORE INSERT ON pages BEGIN SELECT RAISE(ABORT, 'injected'); END");
    assert!(s
        .create_document_with_template(SECRET.into(), None, paper.clone(), true)
        .is_err());
    sql(&s, "DROP TRIGGER fail_page");
    assert_eq!(store.list_documents(true).unwrap(), Vec::new());
    assert!(!fs::read_dir(&dir.0)
        .unwrap()
        .any(|e| e.unwrap().path().is_dir()));
    let doc = s
        .create_document_with_template(SECRET.into(), Some(folder.clone()), paper.clone(), true)
        .unwrap();
    assert!(doc.is_vault_encrypted);
    assert!(!format!("{doc:?}").contains(SECRET));
    let id = doc.doc_id;
    let page = s.list_pages(id.clone()).unwrap()[0].page_id.clone();
    let deadline = || s.vault.state.lock().unwrap().deadline.unwrap();
    let before = deadline();
    store.list_documents(true).unwrap();
    s.vault_status().unwrap();
    assert!(s.read_page_strokes(id.clone(), "missing".into()).is_err());
    assert_eq!(deadline(), before);
    s.read_page_strokes(id.clone(), page.clone()).unwrap();
    assert!(deadline() > before);
    let (lo, hi) = stroke_id_to_u64_pair(*INK);
    let stroke = mk_stroke((lo, hi), 1, fountain_blob(), 5000, 0, sample_pts(0.));
    let draw = || s.write_page_strokes(id.clone(), page.clone(), vec![stroke.clone()]);
    let read = || s.read_page_strokes(id.clone(), page.clone());
    let save = || s.save_document_atomic(id.clone());
    let apply = || {
        s.apply_template(
            id.clone(),
            page.clone(),
            TemplateApplyScope::CurrentPage,
            paper.replace("grid", "ruled"),
            "a".into(),
        )
    };
    draw().unwrap();
    apply().unwrap();
    assert!(s.undo_scoped(id.clone(), "a".into()).unwrap().can_redo);
    s.redo_scoped(id.clone(), "a".into()).unwrap();
    let title = format!("{SECRET}-new");
    store.update_title(id.clone(), title.clone()).unwrap();
    save().unwrap();
    assert_eq!(store.list_documents(false).unwrap()[0].title, title);
    assert!(matches!(
        store.soft_delete_document(id.clone()),
        Err(InvalidArgument { .. })
    ));
    assert!(matches!(
        store.soft_delete_folder(folder),
        Err(InvalidArgument { .. })
    ));
    let package = dir.0.join(format!("{id}.lnote"));
    assert_eq!(
        LnotePackager::open_manifest(&package).unwrap().min_reader,
        4
    );
    assert!(LnotePackager::open_manifest_with_max_reader(&package, 3).is_err());
    scan(&dir.0);
    let mut pending = stroke.clone();
    pending.stroke_id_lo = 27;
    s.write_page_strokes(id.clone(), page.clone(), vec![pending])
        .unwrap();
    other.lock_vault().unwrap();
    assert_eq!(s.vault_status().unwrap(), Locked);
    assert!(!s.sessions.lock().unwrap().contains_key(&id));
    assert_ne!(store.list_documents(false).unwrap()[0].title, title);
    macro_rules! locked {
        ($e:expr) => {
            assert!(matches!($e, Err(CryptoAuthFailed)))
        };
    }
    locked!(s.open_document(id.clone()));
    locked!(s.list_pages(id.clone()));
    locked!(read());
    locked!(draw());
    locked!(apply());
    locked!(s.undo_scoped(id.clone(), "a".into()));
    locked!(s.redo_scoped(id.clone(), "a".into()));
    locked!(s.discard_pending_changes(id.clone()));
    locked!(save());
    locked!(store.update_title(id.clone(), SECRET.into()));
    locked!(s.create_document_with_template(SECRET.into(), None, paper.clone(), true));
    let header = dir.0.join("vault.inkv");
    let bytes = fs::read(&header).unwrap();
    assert!(ink_doc::atomic_io::create_atomic(&header, b"do not overwrite").is_err());
    assert_eq!(fs::read(&header).unwrap(), bytes);
    let plain = s.create_document("Plain".into(), None).unwrap();
    s.save_document_atomic(plain.doc_id).unwrap();
    locked!(s.unlock_vault(pass("WrongPass7")));
    assert_eq!(other.vault_status().unwrap(), Locked);
    other.unlock_vault(pass(PASS)).unwrap();
    assert_eq!(
        store
            .list_documents(false)
            .unwrap()
            .into_iter()
            .find(|m| m.is_vault_encrypted)
            .unwrap()
            .title,
        title
    );
    let copy = fs::read_dir(dir.0.join(".recovery"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| LnotePackager::open_manifest(p).is_ok_and(|m| m.encrypted_vault))
        .unwrap();
    {
        let mut vault = s.vault.state.lock().unwrap();
        let mut snapshot = vault.keys.open_package(&copy, &id).unwrap();
        let saved = snapshot.page(&page).unwrap();
        let hash = saved.layers[0].stroke_chunk.as_ref().unwrap();
        let records = decode_strokes_inkb(&snapshot.read_chunk(hash).unwrap()).unwrap();
        assert_eq!(stroke_id_to_u64_pair(records[0].id).0, 27);
    }
    for credential in [VaultCredential::Recovery { key }, biometric()] {
        s.lock_vault().unwrap();
        s.unlock_vault(credential).unwrap();
        assert_eq!(s.open_document(id.clone()).unwrap().title, title);
        assert_eq!(read().unwrap()[0].stroke_id_lo, stroke.stroke_id_lo);
        assert_eq!(styles(&s, &id), ["ruled"]);
    }
    draw().unwrap();
    let gate = document_gate(&id);
    std::thread::scope(|scope| {
        let saver = scope.spawn(save);
        let start = std::time::Instant::now();
        while s.vault.state.try_lock().is_ok() {
            assert!(start.elapsed().as_secs() < 5);
            std::thread::yield_now();
        }
        let locker = scope.spawn(|| other.lock_vault());
        drop(gate);
        assert!(matches!(
            saver.join().unwrap(),
            Ok(_) | Err(CryptoAuthFailed)
        ));
        locker.join().unwrap().unwrap();
        assert!(start.elapsed().as_secs() < 5);
    });
    locked!(read());
    s.unlock_vault(biometric()).unwrap();
    s.open_document(id.clone()).unwrap();
    draw().unwrap();
    s.vault.state.lock().unwrap().deadline = Some(std::time::Instant::now());
    locked!(read());
    assert_eq!(other.vault_status().unwrap(), Locked);
    assert!(!s.sessions.lock().unwrap().contains_key(&id));
    scan(&package);
    scan(&dir.0.join(".recovery"));
    s.unlock_vault(biometric()).unwrap();
    s.open_document(id.clone()).unwrap();
    draw().unwrap();
    let recovery = dir.0.join(".recovery");
    fs::rename(&recovery, dir.0.join("saved")).unwrap();
    fs::write(&recovery, b"blocked").unwrap();
    assert!(s.lock_vault().is_err());
    assert_eq!(s.vault_status().unwrap(), Locked);
    locked!(read());
    // No public call drives expiration while idle.
    s.vault.state.lock().unwrap().timeout = Some(std::time::Duration::from_millis(25));
    s.unlock_vault(biometric()).unwrap();
    let start = std::time::Instant::now();
    while s.vault.state.lock().unwrap().deadline.is_some() {
        assert!(start.elapsed().as_secs() < 3);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let new_pass = "Ağustos8";
    other
        .change_vault_passphrase(pass(PASS), new_pass.as_bytes().to_vec())
        .unwrap();
    assert_eq!(s.vault_status().unwrap(), Locked);
    drop((s, other, store));
    let reopened = DocumentSession::open(dir.path_str()).unwrap();
    assert_eq!(reopened.vault_status().unwrap(), Locked);
    locked!(reopened.open_document(id.clone()));
    reopened.unlock_vault(pass(new_pass)).unwrap();
    assert_eq!(reopened.open_document(id.clone()).unwrap().title, title);
    assert_eq!(
        reopened.read_page_strokes(id, page).unwrap()[0].stroke_id_lo,
        lo
    );
}

#[test]
fn vault_damage_stays_with_the_damaged_note() {
    let dir = TestDir::new("vault_damage");
    // Left over from a creation that stopped before the header was written.
    fs::write(dir.0.join(".device-envelope"), b"old").unwrap();
    let s = DocumentSession::open(dir.path_str()).unwrap();
    let store = WorkspaceStore::open(dir.path_str()).unwrap();
    s.create_vault(PASS.as_bytes().to_vec(), Some(vec![42; 32]))
        .unwrap();
    s.lock_vault().unwrap();
    s.unlock_vault(biometric()).unwrap();

    let make = |title: &str| {
        s.create_document_with_template(title.into(), None, template_json("grid"), true)
            .unwrap()
            .doc_id
    };
    let (good, bad) = (make("Good"), make("Bad"));
    let page = s.list_pages(good.clone()).unwrap()[0].page_id.clone();
    let draw = |lo: u64| {
        let stroke = mk_stroke((lo, 1), 1, fountain_blob(), 5000, 0, sample_pts(0.));
        s.write_page_strokes(good.clone(), page.clone(), vec![stroke])
    };
    draw(1).unwrap();
    s.save_document_atomic(good.clone()).unwrap();

    // New ink is saved although the old ink of the page is damaged.
    for entry in fs::read_dir(dir.0.join(format!("{good}.lnote/chunks"))).unwrap() {
        fs::write(entry.unwrap().path(), b"INKE damaged").unwrap();
    }
    draw(2).unwrap();
    s.save_document_atomic(good.clone()).unwrap();
    let read = s.read_page_strokes(good.clone(), page.clone()).unwrap();
    assert_eq!(read[0].stroke_id_lo, 2);

    // One unreadable note does not hide the others.
    for entry in fs::read_dir(dir.0.join(format!("{bad}.lnote"))).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().unwrap().to_string_lossy().starts_with("basenote") {
            fs::write(path, b"INKE damaged").unwrap();
        }
    }
    s.lock_vault().unwrap();
    s.unlock_vault(biometric()).unwrap();
    let mut titles: Vec<_> = store
        .list_documents(false)
        .unwrap()
        .into_iter()
        .map(|d| d.title)
        .collect();
    titles.sort();
    assert_eq!(titles, ["Good", PLACEHOLDER]);

    // A lock that cannot save its recovery copy is no trouble of a plain note.
    let plain = s.create_document("Plain".into(), None).unwrap().doc_id;
    s.open_document(good.clone()).unwrap();
    draw(3).unwrap();
    let recovery = dir.0.join(".recovery");
    let _ = fs::remove_dir_all(&recovery);
    fs::write(&recovery, b"blocked").unwrap();
    s.vault.state.lock().unwrap().deadline = Some(std::time::Instant::now());
    s.save_document_atomic(plain).unwrap();
    assert!(s.vault_status().is_err());
    assert_eq!(s.vault_status().unwrap(), VaultStatus::Locked);
}
