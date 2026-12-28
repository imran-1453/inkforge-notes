//! Comprehensive integration and fault-injection tests for `.lnote` `packageV2` (`T-024`).

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use ink_contracts::{HlcTimestamp, InkCoreError};
use ink_doc::atomic_io::{ensure_disk_space_with_free, MIN_FREE_SPACE_FLOOR_BYTES};
use ink_doc::chunk_store::{put_chunk, read_chunk, sha256_hex};
use ink_doc::manifest::MIN_READER_VERSION_INKB_V2;
use ink_doc::recovery::{
    list_recovery_snapshots, scan_recoverable_pages, write_recovery_snapshot,
    write_recovery_snapshot_with_min_reader,
};
use ink_doc::zip_envelope::{build_raw_zip_bytes, crc32_ieee};
use ink_doc::{
    BaseNoteMeta, DocError, DocumentKind, LayerRecord, LnoteManifest, LnotePackager, OnDiskFormat,
    PageRecord, PdfPagePointer, SaveCrashPoint, ScrollState, FORMAT_ID, FORMAT_VERSION,
    MAX_READABLE_FORMAT_VERSION, MIN_READER_VERSION,
};

fn sample_hlc(wall_ms: u64) -> HlcTimestamp {
    HlcTimestamp {
        wall_ms,
        logical: 0,
        replica_id: 42,
    }
}

fn sample_page(page_id: &str, stroke_chunk: Option<String>, stroke_count: u32) -> PageRecord {
    PageRecord {
        id: page_id.to_string(),
        width_pt: 595.0,
        height_pt: 842.0,
        rotation_deg: 0,
        template_override: None,
        pdf_pointer: None,
        expand_margins_pt: [0.0, 0.0, 0.0, 0.0],
        layers: vec![LayerRecord {
            id: format!("L1_{page_id}"),
            name: "Ink".to_string(),
            visible: true,
            locked: false,
            opacity: 1.0,
            stroke_chunk,
            stroke_count,
        }],
        attachment_chunk: None,
        stroke_count_before_saving: stroke_count,
        ocr_dirty: false,
        edited_at_ms: 1_765_000_000_000,
    }
}

fn sample_basenote(doc_id: &str, title: &str, page_order: Vec<String>) -> BaseNoteMeta {
    BaseNoteMeta {
        document_id: doc_id.to_string(),
        title: title.to_string(),
        doc_kind: DocumentKind::Notebook,
        folder_id: Some("01JFOLDER00000000000000000".to_string()),
        order_key: "a0".to_string(),
        cover_id: Some("classic-navy".to_string()),
        tags: vec!["math".to_string(), "lecture".to_string()],
        stroke_count_before_saving: 0,
        page_order,
        page_generations: BTreeMap::new(),
        default_template: serde_json::json!({ "kind": "lined", "spacingPt": 24.0 }),
        thumb_file: Some("thumb.webp".to_string()),
        is_locked: false,
        vault_header_chunk: None,
        scroll_bookmark: Some(ScrollState {
            page_id: "01JPAGE0000000000000000001".to_string(),
            offset_x: 0.0,
            offset_y: 120.5,
            zoom_scale: 1.25,
        }),
        created_at_ms: 1_765_000_000_000,
        updated_hlc: sample_hlc(1_765_000_000_000),
    }
}

/// Constructs a stored-ZIP archive whose central directory points `entry_count` distinct entries
/// at the same stored local entry, creating an >100x overlapping-entry stored zip-bomb.
fn build_overlapping_zip_bomb(entry_count: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let name = b"f0000.bin";
    let crc = crc32_ieee(payload);
    let data_len = payload.len() as u32;
    let name_len = name.len() as u16;

    // Single Local File Header at offset 0.
    out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    out.extend_from_slice(&20u16.to_le_bytes());
    out.extend_from_slice(&0x0800u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // stored
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0x0021u16.to_le_bytes());
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(&name_len.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(name);
    out.extend_from_slice(payload);

    let cd_offset = out.len() as u32;
    let mut cd = Vec::new();
    for i in 0..entry_count {
        let entry_name = format!("f{i:04}.bin");
        let en = entry_name.as_bytes();
        cd.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        cd.extend_from_slice(&0x0314u16.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&0x0800u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0x0021u16.to_le_bytes());
        cd.extend_from_slice(&crc.to_le_bytes());
        cd.extend_from_slice(&data_len.to_le_bytes());
        cd.extend_from_slice(&data_len.to_le_bytes());
        cd.extend_from_slice(&(en.len() as u16).to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&(0o100_644u32 << 16).to_le_bytes());
        cd.extend_from_slice(&0u32.to_le_bytes()); // overlaps offset 0
        cd.extend_from_slice(en);
    }

    let cd_size = cd.len() as u32;
    out.extend_from_slice(&cd);

    // EOCD
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&entry_count.to_le_bytes());
    out.extend_from_slice(&entry_count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());

    out
}

fn build_two_layer_pages(page_ids: &[String]) -> (Vec<PageRecord>, Vec<(String, Vec<u8>)>) {
    let mut new_chunks = Vec::new();
    let mut pages = Vec::new();
    for (idx, pid) in page_ids.iter().enumerate() {
        let payload_a = raw_inkb_chunk(
            10 + idx as u32,
            0x01,
            format!("layer-a-strokes-page-{idx}").as_bytes(),
        );
        let hash_a = sha256_hex(&payload_a);
        new_chunks.push((hash_a.clone(), payload_a));

        let payload_b = raw_inkb_chunk(
            5 + idx as u32,
            0x01,
            format!("layer-b-highlights-page-{idx}").as_bytes(),
        );
        let hash_b = sha256_hex(&payload_b);
        new_chunks.push((hash_b.clone(), payload_b));

        let stroke_a = 10 + (idx as u32);
        let stroke_b = 5 + (idx as u32);
        let idx_ms = i64::try_from(idx).expect("idx fits i64");
        pages.push(PageRecord {
            id: pid.clone(),
            width_pt: 595.0,
            height_pt: 842.0,
            rotation_deg: if idx % 2 == 0 { 0 } else { 90 },
            template_override: Some(serde_json::json!({ "grid": 16 })),
            pdf_pointer: None,
            expand_margins_pt: [10.0, 20.0, 10.0, 20.0],
            layers: vec![
                LayerRecord {
                    id: format!("LA_{idx}"),
                    name: "Pen".to_string(),
                    visible: true,
                    locked: false,
                    opacity: 1.0,
                    stroke_chunk: Some(hash_a),
                    stroke_count: stroke_a,
                },
                LayerRecord {
                    id: format!("LB_{idx}"),
                    name: "Highlighter".to_string(),
                    visible: true,
                    locked: false,
                    opacity: 0.45,
                    stroke_chunk: Some(hash_b),
                    stroke_count: stroke_b,
                },
            ],
            attachment_chunk: None,
            stroke_count_before_saving: stroke_a + stroke_b,
            ocr_dirty: true,
            edited_at_ms: 1_765_000_001_000 + idx_ms,
        });
    }
    (pages, new_chunks)
}

#[test]
fn test_package_v2_roundtrip() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("roundtrip.lnote");
    let recovery_dir = dir.path().join("recovery");

    let doc_id = "01JROUNDTRIP00000000000001";
    let page_ids: Vec<String> = (1..=5)
        .map(|i| format!("01JPAGE000000000000000000{i}"))
        .collect();

    let first_page = sample_page(&page_ids[0], None, 0);
    let init_base = sample_basenote(doc_id, "Linear Algebra", vec![page_ids[0].clone()]);

    let manifest_v1 =
        LnotePackager::create_empty(&pkg_dir, &init_base, &first_page).expect("create_empty");
    assert_eq!(manifest_v1.format, FORMAT_ID);
    assert_eq!(manifest_v1.format_version, FORMAT_VERSION);
    assert_eq!(manifest_v1.min_reader, MIN_READER_VERSION);
    assert_eq!(manifest_v1.active_generation, Some(1));
    assert_eq!(
        LnotePackager::detect_format(&pkg_dir),
        OnDiskFormat::PackageV2
    );

    let (pages, new_chunks) = build_two_layer_pages(&page_ids);

    let mut updated_base = sample_basenote(doc_id, "Linear Algebra v2", page_ids.clone());
    updated_base.updated_hlc = sample_hlc(1_765_000_002_000);

    let manifest_v2 = LnotePackager::save_dirty_pages(
        &pkg_dir,
        &updated_base,
        &pages,
        &new_chunks,
        &recovery_dir,
    )
    .expect("save_dirty_pages");
    assert_eq!(manifest_v2.active_generation, Some(2));
    assert_eq!(manifest_v2.page_count, 5);

    let reopened_manifest = LnotePackager::open_manifest(&pkg_dir).expect("open_manifest");
    assert_eq!(reopened_manifest, manifest_v2);

    let reopened_base = LnotePackager::open_basenote(&pkg_dir).expect("open_basenote");
    assert_eq!(reopened_base.document_id, updated_base.document_id);
    assert_eq!(reopened_base.title, updated_base.title);
    assert_eq!(reopened_base.page_order, page_ids);
    assert_eq!(
        reopened_base.stroke_count_before_saving,
        pages
            .iter()
            .map(|p| u64::from(p.stroke_count_before_saving))
            .sum::<u64>()
    );

    for expected_page in &pages {
        let loaded = LnotePackager::load_page(&pkg_dir, &expected_page.id).expect("load_page");
        assert_eq!(&loaded, expected_page);
    }

    for (hash, expected_payload) in &new_chunks {
        let actual = read_chunk(&pkg_dir, hash).expect("read_chunk");
        assert_eq!(&actual, expected_payload);
    }

    let health = LnotePackager::verify_health(&pkg_dir, true).expect("verify_health");
    assert!(health.healthy, "expected healthy package, got {health:?}");
    assert_eq!(health.missing_pages, Vec::<String>::new());
    assert_eq!(health.missing_chunks, Vec::<String>::new());
    assert_eq!(health.missing_pdfs, Vec::<String>::new());
    assert_eq!(
        health.stroke_count_mismatches,
        Vec::<(String, u32, u32)>::new()
    );
    assert_eq!(health.orphan_chunks, Vec::<String>::new());
}

#[test]
fn test_min_reader_forward_compat_gate() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("future.lnote");
    fs::create_dir_all(&pkg_dir).expect("mkdir");

    let future_manifest = serde_json::json!({
        "format": FORMAT_ID,
        "formatVersion": 99,
        "minReader": 99,
        "writerVersion": "inkforge-99.0.0",
        "documentId": "01JFUTURE00000000000000000",
        "writtenAt": "2035-01-01T00:00:00Z",
        "pageCount": 1,
        "pdfCount": 0,
        "audioCount": 0,
        "encryptedVault": false
    });
    fs::write(
        pkg_dir.join("manifest.lnm"),
        serde_json::to_vec_pretty(&future_manifest).expect("json"),
    )
    .expect("write manifest");

    // Deliberately omit basenote.json to prove minReader gate fires BEFORE basenote parsing.
    let err = LnotePackager::open_manifest(&pkg_dir).expect_err("must reject minReader 99");
    assert!(matches!(
        err,
        DocError::UnsupportedFormat {
            required_reader: 99,
            max_supported
        } if max_supported == MAX_READABLE_FORMAT_VERSION
    ));

    let err_base = LnotePackager::open_basenote(&pkg_dir).expect_err("must reject minReader 99");
    assert!(matches!(
        err_base,
        DocError::UnsupportedFormat {
            required_reader: 99,
            max_supported
        } if max_supported == MAX_READABLE_FORMAT_VERSION
    ));
}

#[test]
fn test_pdf_deduplication_zero_growth() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("pdf_dedup.lnote");
    let recovery_dir = dir.path().join("recovery");

    let doc_id = "01JPDFDEDUP000000000000001";
    let page_ids: Vec<String> = (0..100)
        .map(|i| format!("01JPDFPAGE000000000000{i:04}"))
        .collect();

    let first_page = sample_page(&page_ids[0], None, 0);
    let init_base = sample_basenote(doc_id, "Textbook", vec![page_ids[0].clone()]);
    LnotePackager::create_empty(&pkg_dir, &init_base, &first_page).expect("create_empty");

    // Create a deterministic 5 MiB PDF-like payload.
    let mut pdf_bytes = vec![0u8; 5 * 1024 * 1024];
    pdf_bytes[..8].copy_from_slice(b"%PDF-1.7");
    for (i, b) in pdf_bytes.iter_mut().enumerate().skip(8) {
        *b = (i.wrapping_mul(31) & 0xFF) as u8;
    }

    let pdf_hash = LnotePackager::put_pdf_dedup(&pkg_dir, &pdf_bytes).expect("put_pdf_dedup #1");
    let pdf_file_path = pkg_dir.join("pdfs").join(format!("{pdf_hash}.pdf"));
    let initial_size = fs::metadata(&pdf_file_path).expect("meta").len();
    assert_eq!(initial_size, pdf_bytes.len() as u64);

    // Call put_pdf_dedup again and attach PdfPagePointer across 100 pages.
    let pdf_hash_2 = LnotePackager::put_pdf_dedup(&pkg_dir, &pdf_bytes).expect("put_pdf_dedup #2");
    assert_eq!(pdf_hash, pdf_hash_2);

    let mut pages = Vec::with_capacity(100);
    for (idx, pid) in page_ids.iter().enumerate() {
        let mut page = sample_page(pid, None, 0);
        page.pdf_pointer = Some(PdfPagePointer {
            pdf_hash: pdf_hash.clone(),
            page_index: idx as u32,
        });
        pages.push(page);
    }

    let base = sample_basenote(doc_id, "Textbook 100p", page_ids);
    let manifest = LnotePackager::save_dirty_pages(&pkg_dir, &base, &pages, &[], &recovery_dir)
        .expect("save 100 pdf-pointer pages");
    assert_eq!(manifest.page_count, 100);
    assert_eq!(manifest.pdf_count, 1);

    let pdf_entries: Vec<_> = fs::read_dir(pkg_dir.join("pdfs"))
        .expect("read pdfs dir")
        .filter_map(Result::ok)
        .collect();
    assert_eq!(pdf_entries.len(), 1, "expected exactly 1 deduplicated PDF");
    let total_pdf_bytes: u64 = pdf_entries
        .iter()
        .map(|e| e.metadata().expect("meta").len())
        .sum();
    assert_eq!(
        total_pdf_bytes, initial_size,
        "expected +0 B growth in pdfs/"
    );

    let health = LnotePackager::verify_health(&pkg_dir, false).expect("verify_health");
    assert!(health.healthy, "expected healthy pdf package: {health:?}");
}

#[test]
fn test_basenote_partial_save_speed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("fast_meta.lnote");
    let recovery_dir = dir.path().join("recovery");

    let doc_id = "01JFASTMETA000000000000001";
    let page_ids: Vec<String> = (0..50)
        .map(|i| format!("01JFASTPAGE00000000000{i:04}"))
        .collect();

    let first_page = sample_page(&page_ids[0], None, 0);
    let init_base = sample_basenote(doc_id, "Initial Title", vec![page_ids[0].clone()]);
    LnotePackager::create_empty(&pkg_dir, &init_base, &first_page).expect("create_empty");

    let pdf_hash =
        LnotePackager::put_pdf_dedup(&pkg_dir, b"%PDF-1.7 dummy-pdf-payload").expect("put pdf");

    let pages: Vec<PageRecord> = page_ids
        .iter()
        .enumerate()
        .map(|(i, pid)| {
            let mut p = sample_page(pid, None, 0);
            p.pdf_pointer = Some(PdfPagePointer {
                pdf_hash: pdf_hash.clone(),
                page_index: i as u32,
            });
            p
        })
        .collect();

    let base = sample_basenote(doc_id, "50 Page Note", page_ids.clone());
    let full_save_start = Instant::now();
    LnotePackager::save_dirty_pages(&pkg_dir, &base, &pages, &[], &recovery_dir)
        .expect("save 50 pages");
    let full_save_elapsed = full_save_start.elapsed();

    // Snapshot mtime of every .lpage and .pdf file before partial metadata save.
    let page_mtimes = snapshot_dir_mtimes(&pkg_dir.join("pages"));
    let pdf_mtimes = snapshot_dir_mtimes(&pkg_dir.join("pdfs"));
    assert_eq!(page_mtimes.len(), 50);
    assert_eq!(pdf_mtimes.len(), 1);

    // Wait briefly so any unintended rewrite would visibly advance filesystem mtime.
    std::thread::sleep(Duration::from_millis(25));

    let mut renamed_base = LnotePackager::open_basenote(&pkg_dir).expect("open basenote");
    renamed_base.title = "Renamed Title".to_string();

    // `save_basenote_only` performs 2 durable `fsync` barriers (`basenote.v{gen}.json` +
    // `manifest.lnm`), which complete in < 5 ms on local NVMe/APFS SSDs (Spec 05 §5) but
    // typically take 30–100 ms on virtualized GitHub Actions runner disks.
    let budget = if std::env::var_os("CI").is_some() {
        Duration::from_millis(500)
    } else {
        Duration::from_millis(5)
    };

    let start = Instant::now();
    let new_manifest =
        LnotePackager::save_basenote_only(&pkg_dir, &renamed_base).expect("save_basenote_only");
    let elapsed = start.elapsed();

    assert!(
        elapsed < full_save_elapsed,
        "save_basenote_only ({elapsed:?}) must be strictly faster than full 50-page save ({full_save_elapsed:?})"
    );
    assert!(
        elapsed < budget,
        "save_basenote_only took {elapsed:?}, exceeding {budget:?} budget"
    );
    assert_eq!(new_manifest.page_count, 50);

    // Verify zero .lpage or .pdf files were touched.
    assert_eq!(snapshot_dir_mtimes(&pkg_dir.join("pages")), page_mtimes);
    assert_eq!(snapshot_dir_mtimes(&pkg_dir.join("pdfs")), pdf_mtimes);

    let reloaded = LnotePackager::open_basenote(&pkg_dir).expect("reopen basenote");
    assert_eq!(reloaded.title, "Renamed Title");
    assert_eq!(reloaded.page_order, page_ids);
    let loaded_last = LnotePackager::load_page(&pkg_dir, &page_ids[49]).expect("load page 50");
    assert_eq!(loaded_last.id, page_ids[49]);
}

#[test]
fn test_stroke_count_mismatch_detection() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("stroke_mismatch.lnote");

    let doc_id = "01JSTROKEMISMATCH000000001";
    let page_id = "01JPAGEMISMATCH00000000001";
    let page = sample_page(page_id, None, 12);
    let base = sample_basenote(doc_id, "Stroke Guard", vec![page_id.to_string()]);
    LnotePackager::create_empty(&pkg_dir, &base, &page).expect("create_empty");

    // Corrupt strokeCountBeforeSaving in pages/p{id}.v1.lpage.
    let page_path = pkg_dir.join("pages").join(format!("p{page_id}.v1.lpage"));
    let mut page_json: serde_json::Value =
        serde_json::from_slice(&fs::read(&page_path).expect("read page")).expect("parse json");
    page_json["strokeCountBeforeSaving"] = serde_json::json!(999);
    fs::write(
        &page_path,
        serde_json::to_vec_pretty(&page_json).expect("serialize"),
    )
    .expect("write tampered page");

    let err = LnotePackager::load_page(&pkg_dir, page_id).expect_err("must detect stroke mismatch");
    assert!(matches!(
        err,
        DocError::StrokeCountMismatch {
            ref page_id,
            expected: 999,
            actual: 12
        } if page_id == "01JPAGEMISMATCH00000000001"
    ));

    let health = LnotePackager::verify_health(&pkg_dir, false).expect("verify_health");
    assert!(!health.healthy);
    assert_eq!(
        health.stroke_count_mismatches,
        vec![(page_id.to_string(), 999, 12)]
    );
}

#[test]
fn test_chunk_sha256_tamper_detection() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("chunk_tamper.lnote");
    let recovery_dir = dir.path().join("recovery");

    let doc_id = "01JCHUNKTAMPER000000000001";
    let page_id = "01JPAGETAMPER0000000000001";
    let init_page = sample_page(page_id, None, 0);
    let base = sample_basenote(doc_id, "Chunk Integrity", vec![page_id.to_string()]);
    LnotePackager::create_empty(&pkg_dir, &base, &init_page).expect("create_empty");

    let payload = raw_inkb_chunk(
        3,
        0x01,
        b"canonical binary stroke payload bytes for sha256 verification",
    );
    let hash = sha256_hex(&payload);
    let page_with_chunk = sample_page(page_id, Some(hash.clone()), 3);

    LnotePackager::save_dirty_pages(
        &pkg_dir,
        &base,
        &[page_with_chunk],
        &[(hash.clone(), payload)],
        &recovery_dir,
    )
    .expect("save with chunk");

    // Flip 1 byte in chunks/<hash>.zst.
    let chunk_path = pkg_dir.join("chunks").join(format!("{hash}.zst"));
    let mut disk_bytes = fs::read(&chunk_path).expect("read chunk file");
    let last_idx = disk_bytes.len() - 1;
    disk_bytes[last_idx] ^= 0xFF;
    fs::write(&chunk_path, &disk_bytes).expect("tamper chunk file");

    let err = read_chunk(&pkg_dir, &hash).expect_err("must reject tampered chunk");
    assert!(matches!(
        err,
        DocError::ChunkChecksumMismatch { hash: ref h } if h == &hash
    ));

    // verify_health(..., true) must also flag or fail on the tampered chunk.
    let health_res = LnotePackager::verify_health(&pkg_dir, true);
    match health_res {
        Err(DocError::ChunkChecksumMismatch { hash: h }) => assert_eq!(h, hash),
        Ok(report) => assert!(!report.healthy, "tampered chunk must not report healthy"),
        Err(other) => panic!("unexpected error from verify_health: {other:?}"),
    }
}

#[test]
fn test_manifest_and_pdf_pointer_canonical_json() {
    // Exact canonical CONTRACTS.md §5.2 manifest.lnm without schemaChecksum or activeGeneration.
    let canonical_manifest_json = r#"{
  "format": "lnote-packageV2",
  "formatVersion": 2,
  "minReader": 2,
  "writerVersion": "inkforge-0.1.0",
  "documentId": "01JFX9Q8A2K7M4P3R6V8W0Y2Z4",
  "writtenAt": "2026-12-05T13:00:00Z",
  "pageCount": 12,
  "pdfCount": 1,
  "audioCount": 0,
  "encryptedVault": false
}"#;

    let manifest: LnoteManifest =
        serde_json::from_str(canonical_manifest_json).expect("deserialize canonical manifest");
    assert_eq!(manifest.format, "lnote-packageV2");
    assert_eq!(manifest.format_version, 2);
    assert_eq!(manifest.min_reader, 2);
    assert_eq!(manifest.schema_checksum, None);
    assert_eq!(manifest.active_generation, None);

    let reserialized_manifest = serde_json::to_value(&manifest).expect("serialize manifest");
    assert_eq!(reserialized_manifest["format"], "lnote-packageV2");
    assert_eq!(reserialized_manifest["formatVersion"], 2);
    assert_eq!(reserialized_manifest["minReader"], 2);
    assert_eq!(reserialized_manifest["writerVersion"], "inkforge-0.1.0");
    assert_eq!(
        reserialized_manifest["documentId"],
        "01JFX9Q8A2K7M4P3R6V8W0Y2Z4"
    );
    assert_eq!(reserialized_manifest["writtenAt"], "2026-12-05T13:00:00Z");
    assert_eq!(reserialized_manifest["pageCount"], 12);
    assert_eq!(reserialized_manifest["pdfCount"], 1);
    assert_eq!(reserialized_manifest["audioCount"], 0);
    assert_eq!(reserialized_manifest["encryptedVault"], false);
    assert!(reserialized_manifest.get("schemaChecksum").is_none());
    assert!(reserialized_manifest.get("activeGeneration").is_none());

    // Exact canonical CONTRACTS.md §5.3 PdfPagePointer (snake_case!).
    let canonical_pdf_ptr_json = r#"{
  "pdf_hash": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
  "page_index": 0
}"#;

    let ptr: PdfPagePointer =
        serde_json::from_str(canonical_pdf_ptr_json).expect("deserialize canonical PdfPagePointer");
    assert_eq!(
        ptr.pdf_hash,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(ptr.page_index, 0);

    let reserialized_ptr = serde_json::to_value(&ptr).expect("serialize PdfPagePointer");
    assert_eq!(
        reserialized_ptr["pdf_hash"],
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(reserialized_ptr["page_index"], 0);
    assert!(reserialized_ptr.get("pdfHash").is_none());
    assert!(reserialized_ptr.get("pageIndex").is_none());

    // Confirm nested PageRecord preserves snake_case PdfPagePointer inside camelCase pdfPointer.
    let mut page = sample_page("01JPAGE0000000000000000001", None, 0);
    page.pdf_pointer = Some(ptr);
    let page_val = serde_json::to_value(&page).expect("serialize PageRecord");
    assert_eq!(
        page_val["pdfPointer"]["pdf_hash"],
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(page_val["pdfPointer"]["page_index"], 0);
}

fn seed_v1_healthy_package(
    pkg_dir: &Path,
    recovery_dir: &Path,
    doc_id: &str,
    page_id: &str,
    v1_hash: &str,
    v1_payload: &[u8],
) {
    let p0 = sample_page(page_id, None, 0);
    let b0 = sample_basenote(doc_id, "Init", vec![page_id.to_string()]);
    LnotePackager::create_empty(pkg_dir, &b0, &p0).expect("create_empty");

    let p1 = sample_page(page_id, Some(v1_hash.to_string()), 5);
    let b1 = sample_basenote(doc_id, "Version 1 Healthy", vec![page_id.to_string()]);
    let m = LnotePackager::save_dirty_pages(
        pkg_dir,
        &b1,
        &[p1],
        &[(v1_hash.to_string(), v1_payload.to_vec())],
        recovery_dir,
    )
    .expect("commit v1");
    assert_eq!(m.active_generation, Some(2));
}

fn assert_pre_swap_crash_preserves_v1(
    crash_point: SaveCrashPoint,
    doc_id: &str,
    page_id: &str,
    v1_hash: &str,
    v1_payload: &[u8],
    v2_hash: &str,
    v2_payload: &[u8],
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("crash.lnote");
    let recovery_dir = dir.path().join("recovery");
    seed_v1_healthy_package(
        &pkg_dir,
        &recovery_dir,
        doc_id,
        page_id,
        v1_hash,
        v1_payload,
    );

    let p2 = sample_page(page_id, Some(v2_hash.to_string()), 15);
    let b2 = sample_basenote(doc_id, "Version 2 Uncommitted", vec![page_id.to_string()]);
    let res = LnotePackager::save_dirty_pages_with_crash_point(
        &pkg_dir,
        &b2,
        &[p2],
        &[(v2_hash.to_string(), v2_payload.to_vec())],
        &recovery_dir,
        Some(crash_point),
    );
    assert!(res.is_err(), "crash at {crash_point:?} must return Err");

    assert_eq!(
        LnotePackager::open_manifest(&pkg_dir)
            .expect("manifest still intact")
            .active_generation,
        Some(2)
    );
    assert_eq!(
        LnotePackager::open_basenote(&pkg_dir)
            .expect("basenote still v1")
            .title,
        "Version 1 Healthy"
    );
    let page = LnotePackager::load_page(&pkg_dir, page_id).expect("page still v1");
    assert_eq!(page.stroke_count_before_saving, 5);
    assert_eq!(page.layers[0].stroke_chunk.as_deref(), Some(v1_hash));
    assert!(
        LnotePackager::verify_health(&pkg_dir, true)
            .expect("verify_health")
            .healthy,
        "v1 must remain 100% healthy after {crash_point:?}"
    );
}

#[test]
fn test_atomic_multifile_crash_at_every_boundary() {
    let doc_id = "01JCRASHTEST00000000000001";
    let page_id = "01JPAGECRASH00000000000001";

    let v1_payload = raw_inkb_chunk(5, 0x01, b"v1-stroke-data");
    let v1_hash = sha256_hex(&v1_payload);
    let v2_payload = raw_inkb_chunk(15, 0x01, b"v2-updated-stroke-data");
    let v2_hash = sha256_hex(&v2_payload);

    // (a), (b), (c): Any crash BEFORE manifest.lnm swap leaves 100% intact previous generation.
    for crash_point in [
        SaveCrashPoint::AfterChunks,
        SaveCrashPoint::AfterPages,
        SaveCrashPoint::AfterBaseNote,
    ] {
        assert_pre_swap_crash_preserves_v1(
            crash_point,
            doc_id,
            page_id,
            &v1_hash,
            &v1_payload,
            &v2_hash,
            &v2_payload,
        );
    }

    // (d): Crash AFTER manifest.lnm swap leaves 100% intact new generation.
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("crash_after_swap.lnote");
    let recovery_dir = dir.path().join("recovery");
    seed_v1_healthy_package(
        &pkg_dir,
        &recovery_dir,
        doc_id,
        page_id,
        &v1_hash,
        &v1_payload,
    );

    let p2 = sample_page(page_id, Some(v2_hash.clone()), 15);
    let b2 = sample_basenote(doc_id, "Version 2 Committed", vec![page_id.to_string()]);
    let res = LnotePackager::save_dirty_pages_with_crash_point(
        &pkg_dir,
        &b2,
        &[p2],
        &[(v2_hash.clone(), v2_payload)],
        &recovery_dir,
        Some(SaveCrashPoint::AfterManifestSwap),
    );
    assert!(
        res.is_err(),
        "AfterManifestSwap injects error before cleanup"
    );

    assert_eq!(
        LnotePackager::open_manifest(&pkg_dir)
            .expect("manifest is new gen")
            .active_generation,
        Some(3)
    );
    assert_eq!(
        LnotePackager::open_basenote(&pkg_dir)
            .expect("basenote is v2")
            .title,
        "Version 2 Committed"
    );
    let page = LnotePackager::load_page(&pkg_dir, page_id).expect("page is v2");
    assert_eq!(page.stroke_count_before_saving, 15);
    assert_eq!(
        page.layers[0].stroke_chunk.as_deref(),
        Some(v2_hash.as_str())
    );

    // Normal subsequent save cleans up all older generation files.
    let p3 = sample_page(page_id, Some(v2_hash), 15);
    let b3 = sample_basenote(doc_id, "Version 3 Clean", vec![page_id.to_string()]);
    let m3 = LnotePackager::save_dirty_pages(&pkg_dir, &b3, &[p3], &[], &recovery_dir)
        .expect("normal save cleans old generations");
    assert_eq!(m3.active_generation, Some(4));

    for old_gen in 1..=3 {
        assert!(!pkg_dir.join(format!("basenote.v{old_gen}.json")).exists());
        assert!(!pkg_dir
            .join("pages")
            .join(format!("p{page_id}.v{old_gen}.lpage"))
            .exists());
    }
    assert!(pkg_dir.join("basenote.v4.json").exists());
    assert!(pkg_dir
        .join("pages")
        .join(format!("p{page_id}.v4.lpage"))
        .exists());
}

fn assert_malicious_zip_cases_rejected(work_dir: &Path) {
    // Zip-slip rejection (`../../evil.txt`).
    let evil_zip = work_dir.join("zipslip.lnotezip");
    fs::write(
        &evil_zip,
        build_raw_zip_bytes(&[("../../evil.txt", b"pwned")]),
    )
    .expect("write evil zip");
    let evil_dest = work_dir.join("evil_out.lnote");
    let err = LnotePackager::import_zip_envelope(&evil_zip, &evil_dest)
        .expect_err("must reject zip-slip");
    assert!(matches!(err, DocError::ZipSecurityViolation(_)));
    assert!(!evil_dest.exists());
    assert!(!work_dir.join("evil.txt").exists());

    // Zip-bomb rejection (>100x expansion ratio via overlapping stored entries).
    let bomb_zip = work_dir.join("bomb.lnotezip");
    let bomb_payload = vec![b'A'; 16 * 1024];
    fs::write(&bomb_zip, build_overlapping_zip_bomb(200, &bomb_payload)).expect("write bomb zip");
    let bomb_dest = work_dir.join("bomb_out.lnote");
    let bomb_err = LnotePackager::import_zip_envelope(&bomb_zip, &bomb_dest)
        .expect_err("must reject zip-bomb");
    assert!(matches!(bomb_err, DocError::ZipSecurityViolation(_)));
    assert!(!bomb_dest.exists());

    // Forward-compat `minReader: 99` inside ZIP envelope must be rejected and staging cleaned.
    let future_zip = work_dir.join("future.lnotezip");
    let future_manifest_bytes = serde_json::to_vec(&serde_json::json!({
        "format": FORMAT_ID,
        "formatVersion": 99,
        "minReader": 99,
        "writerVersion": "inkforge-99.0.0",
        "documentId": "01JFUTUREZIP00000000000001",
        "writtenAt": "2035-01-01T00:00:00Z",
        "pageCount": 0,
        "pdfCount": 0,
        "audioCount": 0,
        "encryptedVault": false
    }))
    .expect("json");
    fs::write(
        &future_zip,
        build_raw_zip_bytes(&[("manifest.lnm", &future_manifest_bytes)]),
    )
    .expect("write future zip");
    let future_dest = work_dir.join("future_out.lnote");
    let future_err = LnotePackager::import_zip_envelope(&future_zip, &future_dest)
        .expect_err("must reject minReader 99 inside zip");
    assert!(matches!(
        future_err,
        DocError::UnsupportedFormat {
            required_reader: 99,
            max_supported
        } if max_supported == MAX_READABLE_FORMAT_VERSION
    ));
    assert!(!future_dest.exists());
}

#[test]
fn test_zip_envelope_roundtrip_and_zipslip() {
    let dir = tempfile::tempdir().expect("tempdir");
    let src_pkg = dir.path().join("source.lnote");
    let zip_path = dir.path().join("export.lnotezip");
    let dst_pkg = dir.path().join("imported.lnote");
    let recovery_dir = dir.path().join("recovery");

    let doc_id = "01JZIPTEST0000000000000001";
    let page_id = "01JZIPPAGE0000000000000001";
    let payload = raw_inkb_chunk(7, 0x01, b"zip-envelope-stroke-chunk");
    let hash = sha256_hex(&payload);

    let init_page = sample_page(page_id, None, 0);
    let base = sample_basenote(doc_id, "Zip Export Doc", vec![page_id.to_string()]);
    LnotePackager::create_empty(&src_pkg, &base, &init_page).expect("create_empty");

    let page_with_chunk = sample_page(page_id, Some(hash.clone()), 7);
    LnotePackager::save_dirty_pages(
        &src_pkg,
        &base,
        std::slice::from_ref(&page_with_chunk),
        &[(hash.clone(), payload.clone())],
        &recovery_dir,
    )
    .expect("save");

    // 1. Round-trip export -> import.
    let zip_size =
        LnotePackager::export_zip_envelope(&src_pkg, &zip_path).expect("export_zip_envelope");
    assert!(zip_size > 0);
    assert_eq!(
        LnotePackager::detect_format(&zip_path),
        OnDiskFormat::ZipEnvelope
    );

    let imported_manifest =
        LnotePackager::import_zip_envelope(&zip_path, &dst_pkg).expect("import_zip_envelope");
    assert_eq!(imported_manifest.document_id, doc_id);
    assert_eq!(
        LnotePackager::open_basenote(&dst_pkg)
            .expect("open imported basenote")
            .title,
        "Zip Export Doc"
    );
    assert_eq!(
        LnotePackager::load_page(&dst_pkg, page_id).expect("load imported page"),
        page_with_chunk
    );
    assert_eq!(
        read_chunk(&dst_pkg, &hash).expect("read imported chunk"),
        payload
    );
    assert!(
        LnotePackager::verify_health(&dst_pkg, true)
            .expect("verify imported health")
            .healthy
    );

    // 2-4. Security & forward-compat rejections + staging cleanup.
    assert_malicious_zip_cases_rejected(dir.path());
    for entry in fs::read_dir(dir.path()).expect("read tempdir") {
        let name = entry.expect("entry").file_name();
        let s = name.to_string_lossy();
        assert!(
            !s.contains(".staging."),
            "leftover staging directory found: {s}"
        );
    }
}

#[test]
fn test_legacy_active_generation_none_read_and_upgrade() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("legacy.lnote");
    let recovery_dir = dir.path().join("recovery");
    fs::create_dir_all(pkg_dir.join("pages")).expect("mkdir pages");
    fs::create_dir_all(pkg_dir.join("chunks")).expect("mkdir chunks");
    fs::create_dir_all(pkg_dir.join("pdfs")).expect("mkdir pdfs");

    let doc_id = "01JLEGACYDOC00000000000001";
    let page_id = "01JLEGACYPAGE0000000000001";
    let page = sample_page(page_id, None, 4);
    let base = sample_basenote(doc_id, "Legacy Note", vec![page_id.to_string()]);

    let legacy_manifest = LnoteManifest {
        format: FORMAT_ID.to_string(),
        format_version: FORMAT_VERSION,
        min_reader: MIN_READER_VERSION,
        writer_version: "inkforge-0.0.1".to_string(),
        document_id: doc_id.to_string(),
        written_at: "2025-01-01T00:00:00Z".to_string(),
        page_count: 1,
        pdf_count: 0,
        audio_count: 0,
        encrypted_vault: false,
        schema_checksum: None,
        active_generation: None,
    };

    fs::write(
        pkg_dir.join("manifest.lnm"),
        serde_json::to_vec_pretty(&legacy_manifest).expect("manifest json"),
    )
    .expect("write manifest");
    fs::write(
        pkg_dir.join("basenote.json"),
        serde_json::to_vec_pretty(&base).expect("base json"),
    )
    .expect("write basenote");
    fs::write(
        pkg_dir.join("pages").join(format!("{page_id}.lpage")),
        serde_json::to_vec_pretty(&page).expect("page json"),
    )
    .expect("write page");

    // Legacy read succeeds.
    assert_eq!(
        LnotePackager::open_manifest(&pkg_dir)
            .expect("open legacy manifest")
            .active_generation,
        None
    );
    assert_eq!(
        LnotePackager::open_basenote(&pkg_dir)
            .expect("open legacy basenote")
            .title,
        "Legacy Note"
    );
    assert_eq!(
        LnotePackager::load_page(&pkg_dir, page_id)
            .expect("load legacy page")
            .stroke_count_before_saving,
        4
    );

    // First save upgrades atomically to activeGeneration: Some(1).
    let mut upgraded_base = base;
    upgraded_base.title = "Upgraded Note".to_string();
    let hash = put_chunk(&pkg_dir, &raw_inkb_chunk(6, 1, b"upgrade")).unwrap();
    let upgraded_page = sample_page(page_id, Some(hash), 6);
    let m = LnotePackager::save_dirty_pages(
        &pkg_dir,
        &upgraded_base,
        &[upgraded_page],
        &[],
        &recovery_dir,
    )
    .expect("upgrade save");
    assert_eq!(m.active_generation, Some(1));
    assert!(pkg_dir.join("basenote.v1.json").exists());
    assert!(pkg_dir
        .join("pages")
        .join(format!("p{page_id}.v1.lpage"))
        .exists());
    assert!(!pkg_dir.join("basenote.json").exists());
    assert!(!pkg_dir
        .join("pages")
        .join(format!("{page_id}.lpage"))
        .exists());
}

#[test]
fn test_gc_unreferenced_blobs() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("gc.lnote");
    let recovery_dir = dir.path().join("recovery");

    let doc_id = "01JGCTEST00000000000000001";
    let page_id = "01JGCPAGE00000000000000001";
    let init_page = sample_page(page_id, None, 0);
    let base = sample_basenote(doc_id, "GC Test", vec![page_id.to_string()]);
    LnotePackager::create_empty(&pkg_dir, &base, &init_page).expect("create_empty");

    let live_chunk_bytes = raw_inkb_chunk(2, 0x01, b"live-chunk-data");
    let live_chunk_hash = sha256_hex(&live_chunk_bytes);
    let orphan_chunk_hash = put_chunk(&pkg_dir, b"orphan-chunk-data").expect("put orphan chunk");

    let live_pdf_hash =
        LnotePackager::put_pdf_dedup(&pkg_dir, b"%PDF-1.7 live").expect("put live pdf");
    let orphan_pdf_hash =
        LnotePackager::put_pdf_dedup(&pkg_dir, b"%PDF-1.7 orphan").expect("put orphan pdf");

    let mut page = sample_page(page_id, Some(live_chunk_hash.clone()), 2);
    page.pdf_pointer = Some(PdfPagePointer {
        pdf_hash: live_pdf_hash.clone(),
        page_index: 0,
    });
    LnotePackager::save_dirty_pages(
        &pkg_dir,
        &base,
        &[page],
        &[(live_chunk_hash.clone(), live_chunk_bytes)],
        &recovery_dir,
    )
    .expect("save live refs");

    let removed = LnotePackager::gc_unreferenced_blobs(&pkg_dir).expect("gc");
    assert_eq!(removed, 2, "expected 1 orphan chunk + 1 orphan pdf removed");

    assert!(pkg_dir
        .join("chunks")
        .join(format!("{live_chunk_hash}.zst"))
        .exists());
    assert!(!pkg_dir
        .join("chunks")
        .join(format!("{orphan_chunk_hash}.zst"))
        .exists());
    assert!(pkg_dir
        .join("pdfs")
        .join(format!("{live_pdf_hash}.pdf"))
        .exists());
    assert!(!pkg_dir
        .join("pdfs")
        .join(format!("{orphan_pdf_hash}.pdf"))
        .exists());

    assert!(
        LnotePackager::verify_health(&pkg_dir, true)
            .expect("verify_health")
            .healthy
    );
}

#[test]
fn test_scan_recoverable_pages_and_recovery_snapshots() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("damaged.lnote");
    let pages_dir = pkg_dir.join("pages");
    fs::create_dir_all(&pages_dir).expect("mkdir pages");

    let p1_legacy = sample_page("01JPAGEA", None, 1);
    let p1_v1 = sample_page("01JPAGEA", None, 2);
    let p1_v3 = sample_page("01JPAGEA", None, 9);
    let p2_v2 = sample_page("01JPAGEB", None, 4);

    fs::write(
        pages_dir.join("01JPAGEA.lpage"),
        serde_json::to_vec(&p1_legacy).expect("json"),
    )
    .expect("write legacy");
    fs::write(
        pages_dir.join("p01JPAGEA.v1.lpage"),
        serde_json::to_vec(&p1_v1).expect("json"),
    )
    .expect("write v1");
    fs::write(
        pages_dir.join("p01JPAGEA.v3.lpage"),
        serde_json::to_vec(&p1_v3).expect("json"),
    )
    .expect("write v3");
    // Corrupt highest-gen file should be ignored in favor of valid v3.
    fs::write(pages_dir.join("p01JPAGEA.v99.lpage"), b"{corrupt json").expect("write corrupt");
    fs::write(
        pages_dir.join("p01JPAGEB.v2.lpage"),
        serde_json::to_vec(&p2_v2).expect("json"),
    )
    .expect("write p2");

    let recovered = scan_recoverable_pages(&pkg_dir).expect("scan_recoverable_pages");
    assert_eq!(recovered.len(), 2);
    assert_eq!(recovered[0].id, "01JPAGEA");
    assert_eq!(recovered[0].stroke_count_before_saving, 9);
    assert_eq!(recovered[1].id, "01JPAGEB");
    assert_eq!(recovered[1].stroke_count_before_saving, 4);

    // Test write_recovery_snapshot & list_recovery_snapshots.
    let recovery_dir = dir.path().join("recovery");
    let chunk_bytes = b"recovered-ink-bytes".to_vec();
    let chunk_hash = sha256_hex(&chunk_bytes);
    let mut dirty = sample_page("01JPAGEA", Some(chunk_hash.clone()), 9);
    dirty.stroke_count_before_saving = 9;
    let base = sample_basenote("01JDOCREC", "Recovered Doc", vec!["01JPAGEA".to_string()]);

    let snap_path = write_recovery_snapshot(
        &recovery_dir,
        &base,
        &[dirty.clone()],
        &[(chunk_hash.clone(), chunk_bytes.clone())],
    )
    .expect("write_recovery_snapshot");

    let snapshots = list_recovery_snapshots(&recovery_dir).expect("list_recovery_snapshots");
    assert_eq!(snapshots, vec![snap_path.clone()]);
    assert_eq!(
        LnotePackager::open_manifest(&snap_path)
            .expect("open snapshot manifest")
            .document_id,
        "01JDOCREC"
    );
    assert_eq!(
        LnotePackager::load_page(&snap_path, "01JPAGEA").expect("load snapshot page"),
        dirty
    );
    assert_eq!(
        read_chunk(&snap_path, &chunk_hash).expect("read snapshot chunk"),
        chunk_bytes
    );
}

#[test]
fn test_post_save_verification_failed_writes_recovery_snapshot() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("post_save_fail.lnote");
    let recovery_dir = dir.path().join("recovery");

    let doc_id = "01JPOSTSAVEFAIL00000000001";
    let page_id = "01JPOSTSAVEPAGE00000000001";
    let init_page = sample_page(page_id, None, 0);
    let base = sample_basenote(doc_id, "Post Save Guard", vec![page_id.to_string()]);
    LnotePackager::create_empty(&pkg_dir, &base, &init_page).expect("create_empty");

    // Reference a chunk hash that does not exist on disk and is omitted from `new_chunks`
    // so post-save read-back verification fails and triggers an automatic recovery snapshot.
    let missing_chunk_hash = sha256_hex(b"missing-chunk-never-written");
    let broken_page = sample_page(page_id, Some(missing_chunk_hash), 5);

    let err = LnotePackager::save_dirty_pages(&pkg_dir, &base, &[broken_page], &[], &recovery_dir)
        .expect_err("missing referenced chunk must fail post-save verification");

    match err {
        DocError::PostSaveVerificationFailed {
            recovery_path,
            reason,
        } => {
            assert!(
                reason.contains("missing"),
                "expected missing-chunk reason, got '{reason}'"
            );
            let snap_path = std::path::PathBuf::from(&recovery_path);
            assert!(snap_path.is_dir(), "recovery snapshot directory must exist");
            let listed = list_recovery_snapshots(&recovery_dir).expect("list snapshots");
            assert_eq!(listed, vec![snap_path.clone()]);
            assert_eq!(
                LnotePackager::open_manifest(&snap_path)
                    .expect("open recovery manifest")
                    .document_id,
                doc_id
            );
            assert_eq!(
                LnotePackager::load_page(&snap_path, page_id)
                    .expect("load recovery page")
                    .stroke_count_before_saving,
                5
            );
        }
        other => panic!("expected PostSaveVerificationFailed, got {other:?}"),
    }
}

#[test]
fn test_detect_format_not_downloaded_and_missing() {
    let dir = tempfile::tempdir().expect("tempdir");

    let icloud_placeholder = dir.path().join(".Lecture.lnote.icloud");
    fs::write(&icloud_placeholder, b"placeholder").expect("write placeholder");
    assert_eq!(
        LnotePackager::detect_format(&icloud_placeholder),
        OnDiskFormat::NotDownloaded
    );

    let icloud_suffix = dir.path().join("Lecture.lnote.icloud");
    fs::write(&icloud_suffix, b"placeholder").expect("write placeholder");
    assert_eq!(
        LnotePackager::detect_format(&icloud_suffix),
        OnDiskFormat::NotDownloaded
    );

    let missing = dir.path().join("does_not_exist.lnote");
    assert_eq!(
        LnotePackager::detect_format(&missing),
        OnDiskFormat::MissingOrInvalid
    );
}

#[test]
fn test_insufficient_disk_space_and_doc_error_to_ink_core_error_mapping() {
    // Deterministic disk-space guard check.
    let err = ensure_disk_space_with_free(MIN_FREE_SPACE_FLOOR_BYTES - 1, 1024)
        .expect_err("must reject insufficient free space");
    assert!(matches!(
        err,
        DocError::InsufficientDiskSpace {
            free_bytes,
            required_bytes
        } if free_bytes == MIN_FREE_SPACE_FLOOR_BYTES - 1
            && required_bytes == MIN_FREE_SPACE_FLOOR_BYTES + 1024
    ));
    ensure_disk_space_with_free(MIN_FREE_SPACE_FLOOR_BYTES + 1024, 1024)
        .expect("exact floor + required bytes should succeed");

    // Verify DocError -> InkCoreError mapping (CONTRACTS.md §7 / Spec 05 §3.1).
    let unsupported = InkCoreError::from(DocError::UnsupportedFormat {
        required_reader: 4,
        max_supported: 2,
    });
    assert_eq!(
        unsupported,
        InkCoreError::UnsupportedMinReader {
            required: 5,
            current: 2
        }
    );

    let stroke_mismatch = InkCoreError::from(DocError::StrokeCountMismatch {
        page_id: "p1".to_string(),
        expected: 10,
        actual: 8,
    });
    assert_eq!(
        stroke_mismatch,
        InkCoreError::IntegrityMismatch {
            expected_strokes: 10,
            actual_strokes: 8
        }
    );

    assert!(matches!(
        InkCoreError::from(DocError::ChunkChecksumMismatch {
            hash: "abc".to_string()
        }),
        InkCoreError::CorruptPackage { .. }
    ));
    assert!(matches!(
        InkCoreError::from(DocError::MissingManifest),
        InkCoreError::CorruptPackage { .. }
    ));
    assert!(matches!(
        InkCoreError::from(DocError::ZipSecurityViolation("zip-slip".to_string())),
        InkCoreError::CorruptPackage { .. }
    ));
    assert!(matches!(
        InkCoreError::from(DocError::PostSaveVerificationFailed {
            recovery_path: "/tmp/rec".to_string(),
            reason: "mismatch".to_string()
        }),
        InkCoreError::CorruptPackage { .. }
    ));
    assert!(matches!(
        InkCoreError::from(DocError::InsufficientDiskSpace {
            free_bytes: 10,
            required_bytes: 100
        }),
        InkCoreError::StorageIo { .. }
    ));
    assert!(matches!(
        InkCoreError::from(DocError::Io(std::io::Error::other("disk full"))),
        InkCoreError::StorageIo { .. }
    ));
}

fn snapshot_dir_mtimes(dir: &Path) -> BTreeMap<String, std::time::SystemTime> {
    let mut map = BTreeMap::new();
    for entry in fs::read_dir(dir).expect("read_dir") {
        let entry = entry.expect("dir entry");
        let name = entry.file_name().to_string_lossy().into_owned();
        let mtime = entry
            .metadata()
            .expect("metadata")
            .modified()
            .expect("modified");
        map.insert(name, mtime);
    }
    map
}

fn raw_inkb_chunk(count: u32, version: u8, tag: &[u8]) -> Vec<u8> {
    let mut out = b"INKB".to_vec();
    out.extend_from_slice(&[version, 0]);
    out.extend_from_slice(&count.to_le_bytes());
    let seed = sha256_hex(tag);
    for i in 0..count {
        out.extend_from_slice(&seed.as_bytes()[..12]);
        out.extend_from_slice(&i.to_le_bytes());
        out.extend_from_slice(&[0; 9]);
        if version == 2 {
            out.extend_from_slice(&ink_contracts::encode_brush_blob(
                &ink_contracts::BrushConfigC::default(),
            ));
        }
        out.extend_from_slice(b"\x0bINKS\x01\x21\x01\0\0\0\0");
    }
    out
}

fn snapshot_tree_bytes(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(base: &Path, cur: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(cur).expect("read_dir") {
            let entry = entry.expect("entry");
            let path = entry.path();
            let rel = path
                .strip_prefix(base)
                .expect("strip_prefix")
                .to_string_lossy()
                .replace('\\', "/");
            if entry.file_type().expect("file_type").is_dir() {
                walk(base, &path, out);
            } else {
                out.insert(rel, fs::read(&path).expect("read file"));
            }
        }
    }

    let mut map = BTreeMap::new();
    walk(root, root, &mut map);
    map
}

fn assert_recovery_preserves_min_reader_3(
    pkg_dir: &Path,
    recovery_dir: &Path,
    base: &BaseNoteMeta,
    page_id: &str,
) {
    // (i) Direct `write_recovery_snapshot` with v2 `new_chunks`.
    let rec_v2_chunk = raw_inkb_chunk(2, 0x02, b"recovery-v2-payload");
    let rec_v2_hash = sha256_hex(&rec_v2_chunk);
    let rec_page_v2 = sample_page(page_id, Some(rec_v2_hash.clone()), 2);
    let snap_direct = write_recovery_snapshot(
        recovery_dir,
        base,
        &[rec_page_v2],
        &[(rec_v2_hash, rec_v2_chunk)],
    )
    .expect("write_recovery_snapshot with v2 chunk");
    assert_eq!(
        LnotePackager::open_manifest(&snap_direct)
            .expect("open direct v2 snapshot manifest")
            .min_reader,
        3
    );

    // (ii) `write_recovery_snapshot_with_min_reader` with empty `new_chunks` and floor 3.
    let rec_page_empty = sample_page(page_id, None, 0);
    let snap_floor = write_recovery_snapshot_with_min_reader(
        recovery_dir,
        base,
        &[rec_page_empty],
        &[],
        MIN_READER_VERSION_INKB_V2,
    )
    .expect("write_recovery_snapshot_with_min_reader");
    assert_eq!(
        LnotePackager::open_manifest(&snap_floor)
            .expect("open floored snapshot manifest")
            .min_reader,
        3
    );

    // (iii) Failed post-save read-back verification on a minReader=3 package with empty `new_chunks`.
    let missing_chunk_hash = sha256_hex(b"missing-chunk-on-min-reader-3-pkg");
    let broken_page = sample_page(page_id, Some(missing_chunk_hash), 1);
    let err = LnotePackager::save_dirty_pages(pkg_dir, base, &[broken_page], &[], recovery_dir)
        .expect_err("missing chunk must trigger recovery snapshot");
    match err {
        DocError::PostSaveVerificationFailed { recovery_path, .. } => {
            let snap_path = std::path::PathBuf::from(&recovery_path);
            let snap_manifest =
                LnotePackager::open_manifest(&snap_path).expect("open auto recovery manifest");
            assert_eq!(snap_manifest.min_reader, 3);
        }
        other => panic!("expected PostSaveVerificationFailed, got {other:?}"),
    }
}

#[test]
fn test_inkb_v2_bumps_min_reader_atomically_and_is_monotonic() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("monotonic.lnote");
    let recovery_dir = dir.path().join("recovery");

    let doc_id = "01JMONOTONIC00000000000001";
    let page_id = "01JMONOPAGE000000000000001";

    // 1. Empty package starts at minReader = 2.
    let p0 = sample_page(page_id, None, 0);
    let b0 = sample_basenote(doc_id, "Monotonic Empty", vec![page_id.to_string()]);
    let m1 = LnotePackager::create_empty(&pkg_dir, &b0, &p0).expect("create_empty");
    assert_eq!(m1.format, FORMAT_ID);
    assert_eq!(m1.format_version, FORMAT_VERSION);
    assert_eq!(m1.min_reader, MIN_READER_VERSION);

    // 2. Saving a v1 INKB chunk keeps minReader = 2.
    let v1_chunk = raw_inkb_chunk(3, 0x01, b"v1-stroke-payload");
    let v1_hash = sha256_hex(&v1_chunk);
    let p1 = sample_page(page_id, Some(v1_hash.clone()), 3);
    let b1 = sample_basenote(doc_id, "V1 Only", vec![page_id.to_string()]);
    let m2 = LnotePackager::save_dirty_pages(
        &pkg_dir,
        &b1,
        &[p1],
        &[(v1_hash.clone(), v1_chunk.clone())],
        &recovery_dir,
    )
    .expect("save v1 chunk");
    assert_eq!(m2.format, FORMAT_ID);
    assert_eq!(m2.format_version, FORMAT_VERSION);
    assert_eq!(m2.min_reader, MIN_READER_VERSION);
    assert!(m2.is_readable_by(2));

    // 3. Saving a v2 INKB chunk bumps minReader atomically to 3 in the SAME manifest swap.
    let v2_chunk = raw_inkb_chunk(4, 0x02, b"v2-brush-blob-stroke-payload");
    let v2_hash = sha256_hex(&v2_chunk);
    let p2 = sample_page(page_id, Some(v2_hash.clone()), 4);
    let b2 = sample_basenote(doc_id, "Upgraded To V2", vec![page_id.to_string()]);
    let m3 = LnotePackager::save_dirty_pages(
        &pkg_dir,
        &b2,
        &[p2],
        &[(v2_hash.clone(), v2_chunk)],
        &recovery_dir,
    )
    .expect("save v2 chunk");
    assert_eq!(m3.format, FORMAT_ID);
    assert_eq!(m3.format_version, FORMAT_VERSION);
    assert_eq!(m3.min_reader, MIN_READER_VERSION_INKB_V2);
    assert_eq!(m3.active_generation, Some(3));
    assert_eq!(
        LnotePackager::open_manifest(&pkg_dir)
            .expect("reopen v3 manifest")
            .min_reader,
        3
    );

    // 4a. Metadata-only update (`save_basenote_only`) preserves minReader = 3.
    let mut b3 = LnotePackager::open_basenote(&pkg_dir).expect("open basenote");
    b3.title = "Renamed Metadata Only".to_string();
    let m4 = LnotePackager::save_basenote_only(&pkg_dir, &b3).expect("save_basenote_only");
    assert_eq!(m4.format, FORMAT_ID);
    assert_eq!(m4.format_version, FORMAT_VERSION);
    assert_eq!(m4.min_reader, 3);
    assert_eq!(
        LnotePackager::open_manifest(&pkg_dir)
            .expect("reopen after metadata save")
            .min_reader,
        3
    );

    // 4b. Subsequent save with empty `new_chunks` or v1-only chunk keeps minReader = 3.
    let p4 = sample_page(page_id, Some(v2_hash), 4);
    let m5 = LnotePackager::save_dirty_pages(&pkg_dir, &b3, &[p4], &[], &recovery_dir)
        .expect("save empty new_chunks");
    assert_eq!(m5.min_reader, 3);

    let p5 = sample_page(page_id, Some(v1_hash.clone()), 3);
    let m6 = LnotePackager::save_dirty_pages(
        &pkg_dir,
        &b3,
        &[p5],
        &[(v1_hash, v1_chunk)],
        &recovery_dir,
    )
    .expect("save v1-only chunk after v2");
    assert_eq!(m6.min_reader, 3);
    assert_eq!(
        LnotePackager::open_manifest(&pkg_dir)
            .expect("reopen after v1 save")
            .min_reader,
        3
    );

    // 4c. Recovery snapshots preserve minReader = 3 across all recovery paths.
    assert_recovery_preserves_min_reader_3(&pkg_dir, &recovery_dir, &b3, page_id);
}

#[test]
fn test_preexisting_on_disk_v2_chunk_bumps_min_reader_without_new_chunks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("preexisting_v2.lnote");
    let recovery_dir = dir.path().join("recovery");

    let doc_id = "01JPREEXIST000000000000001";
    let page_id = "01JPREPAGE0000000000000001";
    let p0 = sample_page(page_id, None, 0);
    let b0 = sample_basenote(doc_id, "Preexisting V2 Chunk", vec![page_id.to_string()]);
    let m1 = LnotePackager::create_empty(&pkg_dir, &b0, &p0).expect("create_empty");
    assert_eq!(m1.min_reader, 2);

    // Pre-seed a v2 chunk directly into chunks/ and reference it without passing `new_chunks`.
    let v2_chunk = raw_inkb_chunk(2, 0x02, b"pre-seeded-v2-chunk");
    let v2_hash = put_chunk(&pkg_dir, &v2_chunk).expect("put_chunk");
    let p1 = sample_page(page_id, Some(v2_hash), 2);
    let m2 = LnotePackager::save_dirty_pages(&pkg_dir, &b0, &[p1], &[], &recovery_dir)
        .expect("save referencing pre-existing v2 chunk");
    assert_eq!(m2.min_reader, 3);
}

#[test]
fn test_old_reader_and_future_min_reader_gate_never_modify_disk() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("gate.lnote");
    let recovery_dir = dir.path().join("recovery");

    let doc_id = "01JREADERGATE0000000000001";
    let page_id = "01JGATEPAGE000000000000001";

    let p0 = sample_page(page_id, None, 0);
    let b0 = sample_basenote(doc_id, "Gate Test", vec![page_id.to_string()]);
    LnotePackager::create_empty(&pkg_dir, &b0, &p0).expect("create_empty");

    let v2_chunk = raw_inkb_chunk(2, 0x02, b"v2-gated-payload");
    let v2_hash = sha256_hex(&v2_chunk);
    let p1 = sample_page(page_id, Some(v2_hash.clone()), 2);
    let m_v3 = LnotePackager::save_dirty_pages(
        &pkg_dir,
        &b0,
        std::slice::from_ref(&p1),
        &[(v2_hash, v2_chunk)],
        &recovery_dir,
    )
    .expect("upgrade to minReader 3");
    assert_eq!(m_v3.min_reader, 3);
    assert!(!m_v3.is_readable_by(2));
    assert!(m_v3.is_readable_by(3));

    // (a) Level-2 reader rejects minReader = 3 with UnsupportedFormat(3, 2) and leaves disk untouched.
    let before_v3 = snapshot_tree_bytes(&pkg_dir);
    let err_l2 = LnotePackager::open_manifest_with_max_reader(&pkg_dir, 2)
        .expect_err("level-2 reader must reject minReader 3");
    assert!(matches!(
        err_l2,
        DocError::UnsupportedFormat {
            required_reader: 3,
            max_supported: 2,
        }
    ));
    assert_eq!(
        InkCoreError::from(err_l2),
        InkCoreError::UnsupportedMinReader {
            required: 3,
            current: 2,
        }
    );
    assert_eq!(snapshot_tree_bytes(&pkg_dir), before_v3);

    // (b) Future minReader = 4 package is rejected by open_manifest, open_basenote,
    // save_dirty_pages, and save_basenote_only, leaving every file byte-for-byte unchanged.
    let mut future_manifest = m_v3;
    future_manifest.min_reader = 4;
    fs::write(
        pkg_dir.join("manifest.lnm"),
        serde_json::to_vec_pretty(&future_manifest).expect("serialize future manifest"),
    )
    .expect("write minReader=4 manifest");

    let before_v4 = snapshot_tree_bytes(&pkg_dir);

    let err_open =
        LnotePackager::open_manifest(&pkg_dir).expect_err("open_manifest must reject minReader 4");
    assert!(matches!(
        err_open,
        DocError::UnsupportedFormat {
            required_reader: 4,
            max_supported: 3,
        }
    ));

    let err_base =
        LnotePackager::open_basenote(&pkg_dir).expect_err("open_basenote must reject minReader 4");
    assert!(matches!(
        err_base,
        DocError::UnsupportedFormat {
            required_reader: 4,
            max_supported: 3,
        }
    ));

    let mut mutated_base = b0;
    mutated_base.title = "Should Never Be Written".to_string();
    let new_chunk = raw_inkb_chunk(1, 0x02, b"should-never-hit-disk");
    let new_hash = sha256_hex(&new_chunk);
    let err_save = LnotePackager::save_dirty_pages(
        &pkg_dir,
        &mutated_base,
        &[p1],
        &[(new_hash, new_chunk)],
        &recovery_dir,
    )
    .expect_err("save_dirty_pages must reject minReader 4");
    assert!(matches!(
        err_save,
        DocError::UnsupportedFormat {
            required_reader: 4,
            max_supported: 3,
        }
    ));

    let err_meta = LnotePackager::save_basenote_only(&pkg_dir, &mutated_base)
        .expect_err("save_basenote_only must reject minReader 4");
    assert!(matches!(
        err_meta,
        DocError::UnsupportedFormat {
            required_reader: 4,
            max_supported: 3,
        }
    ));

    assert_eq!(
        snapshot_tree_bytes(&pkg_dir),
        before_v4,
        "minReader=4 package must remain byte-for-byte unchanged after all rejected operations"
    );
}

fn assert_pre_swap_v2_upgrade_crash_preserves_min_reader_2(
    crash_point: SaveCrashPoint,
    doc_id: &str,
    page_id: &str,
    v1_hash: &str,
    v1_payload: &[u8],
    v2_hash: &str,
    v2_payload: &[u8],
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("upgrade_crash.lnote");
    let recovery_dir = dir.path().join("recovery");
    seed_v1_healthy_package(
        &pkg_dir,
        &recovery_dir,
        doc_id,
        page_id,
        v1_hash,
        v1_payload,
    );
    assert_eq!(
        LnotePackager::open_manifest(&pkg_dir)
            .expect("seeded manifest")
            .min_reader,
        2
    );

    let p2 = sample_page(page_id, Some(v2_hash.to_string()), 12);
    let b2 = sample_basenote(doc_id, "Uncommitted V2 Upgrade", vec![page_id.to_string()]);
    let res = LnotePackager::save_dirty_pages_with_crash_point(
        &pkg_dir,
        &b2,
        &[p2],
        &[(v2_hash.to_string(), v2_payload.to_vec())],
        &recovery_dir,
        Some(crash_point),
    );
    assert!(res.is_err(), "crash at {crash_point:?} must fail");

    let manifest = LnotePackager::open_manifest(&pkg_dir).expect("manifest still opens");
    assert_eq!(manifest.active_generation, Some(2));
    assert_eq!(
        manifest.min_reader, 2,
        "pre-swap crash {crash_point:?} must keep minReader = 2"
    );
    // Level-2 reader can still open the unswapped package cleanly.
    assert_eq!(
        LnotePackager::open_manifest_with_max_reader(&pkg_dir, 2)
            .expect("level-2 reader still opens pre-swap package")
            .min_reader,
        2
    );
    let page = LnotePackager::load_page(&pkg_dir, page_id).expect("old page intact");
    assert_eq!(page.stroke_count_before_saving, 5);
    assert_eq!(page.layers[0].stroke_chunk.as_deref(), Some(v1_hash));
    assert_eq!(
        read_chunk(&pkg_dir, v1_hash).expect("old v1 chunk intact"),
        v1_payload
    );
    assert!(
        LnotePackager::verify_health(&pkg_dir, true)
            .expect("verify_health")
            .healthy
    );
}

#[test]
fn test_v1_to_v2_upgrade_crash_at_all_four_boundaries() {
    let doc_id = "01JUPGRADECRASH00000000001";
    let page_id = "01JUPGRADEPAGE000000000001";

    let v1_payload = raw_inkb_chunk(5, 0x01, b"v1-baseline-strokes");
    let v1_hash = sha256_hex(&v1_payload);
    let v2_payload = raw_inkb_chunk(12, 0x02, b"v2-upgraded-strokes");
    let v2_hash = sha256_hex(&v2_payload);

    // Pre-swap boundaries: AfterChunks, AfterPages, AfterBaseNote preserve old generation at minReader = 2.
    for crash_point in [
        SaveCrashPoint::AfterChunks,
        SaveCrashPoint::AfterPages,
        SaveCrashPoint::AfterBaseNote,
    ] {
        assert_pre_swap_v2_upgrade_crash_preserves_min_reader_2(
            crash_point,
            doc_id,
            page_id,
            &v1_hash,
            &v1_payload,
            &v2_hash,
            &v2_payload,
        );
    }

    // Post-swap boundary: AfterManifestSwap exposes new generation at minReader = 3 with v2 chunk intact.
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("upgrade_after_swap.lnote");
    let recovery_dir = dir.path().join("recovery");
    seed_v1_healthy_package(
        &pkg_dir,
        &recovery_dir,
        doc_id,
        page_id,
        &v1_hash,
        &v1_payload,
    );

    let p2 = sample_page(page_id, Some(v2_hash.clone()), 12);
    let b2 = sample_basenote(doc_id, "Committed V2 Upgrade", vec![page_id.to_string()]);
    let res = LnotePackager::save_dirty_pages_with_crash_point(
        &pkg_dir,
        &b2,
        &[p2],
        &[(v2_hash.clone(), v2_payload.clone())],
        &recovery_dir,
        Some(SaveCrashPoint::AfterManifestSwap),
    );
    assert!(res.is_err(), "AfterManifestSwap injects error");

    let manifest = LnotePackager::open_manifest(&pkg_dir).expect("new manifest opens");
    assert_eq!(manifest.active_generation, Some(3));
    assert_eq!(manifest.min_reader, 3);
    assert!(matches!(
        LnotePackager::open_manifest_with_max_reader(&pkg_dir, 2),
        Err(DocError::UnsupportedFormat {
            required_reader: 3,
            max_supported: 2,
        })
    ));
    let page = LnotePackager::load_page(&pkg_dir, page_id).expect("new page intact");
    assert_eq!(page.stroke_count_before_saving, 12);
    assert_eq!(
        page.layers[0].stroke_chunk.as_deref(),
        Some(v2_hash.as_str())
    );
    assert_eq!(
        read_chunk(&pkg_dir, &v2_hash).expect("new v2 chunk intact"),
        v2_payload
    );
    assert!(
        LnotePackager::verify_health(&pkg_dir, true)
            .expect("verify_health after swap")
            .healthy
    );
}

#[test]
fn test_save_rejects_invalid_stroke_chunks_before_any_disk_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let recovery_dir = dir.path().join("recovery");
    let doc_id = "01JINVALIDINKB000000000001";
    let page_id = "01JINVALIDPAGE000000000001";

    // Build invalid raw stroke chunk candidates:
    // 1. Zstd frame (`28 B5 2F FD ...`)
    let valid_v1 = raw_inkb_chunk(1, 0x01, b"valid-v1");
    let zstd_wrapped = zstd::stream::encode_all(valid_v1.as_slice(), 3).expect("zstd encode");
    assert_eq!(&zstd_wrapped[..4], &[0x28, 0xB5, 0x2F, 0xFD]);

    // 2. Unknown batch_version (0x00 and 0x03)
    let bad_ver_0 = raw_inkb_chunk(1, 0x00, b"ver0");
    let bad_ver_3 = raw_inkb_chunk(1, 0x03, b"ver3");

    // 3. Non-zero reserved byte
    let mut bad_reserved = b"INKB".to_vec();
    bad_reserved.extend_from_slice(&[0x02, 0x01]);
    bad_reserved.extend_from_slice(&1u32.to_le_bytes());

    // 4. stroke_count > MAX_STROKES_PER_BLOB (250_000)
    let mut too_many_strokes = b"INKB".to_vec();
    too_many_strokes.extend_from_slice(&[0x01, 0x00]);
    too_many_strokes.extend_from_slice(&(ink_doc::MAX_STROKES_PER_BLOB + 1).to_le_bytes());

    // 5. Truncated (< 10 B) and garbage bytes
    let truncated = b"INKB\x01\x00\x01".to_vec();
    let garbage = b"plain-ascii-not-inkb".to_vec();

    let invalid_cases: [(&str, Vec<u8>); 7] = [
        ("zstd_frame", zstd_wrapped),
        ("version_0x00", bad_ver_0),
        ("version_0x03", bad_ver_3),
        ("nonzero_reserved", bad_reserved),
        ("stroke_count_overflow", too_many_strokes),
        ("truncated_header", truncated),
        ("garbage_bytes", garbage),
    ];

    // (a) Brand-new non-existent package_dir must NOT be created on invalid stroke chunk.
    for (label, payload) in &invalid_cases {
        let fresh_pkg = dir.path().join(format!("fresh_{label}.lnote"));
        let hash = sha256_hex(payload);
        let page = sample_page(page_id, Some(hash.clone()), 1);
        let base = sample_basenote(doc_id, "Fresh Invalid", vec![page_id.to_string()]);
        let err = LnotePackager::save_dirty_pages(
            &fresh_pkg,
            &base,
            &[page],
            &[(hash, payload.clone())],
            &recovery_dir,
        )
        .expect_err(&format!("{label} must be rejected on fresh package"));
        assert!(
            matches!(err, DocError::MalformedPage(_, _)),
            "{label}: expected MalformedPage, got {err:?}"
        );
        assert!(
            !fresh_pkg.exists(),
            "{label}: package_dir must not be created when stroke chunk is invalid"
        );
    }

    // (b) Existing minReader=3 package must ALSO reject invalid stroke chunks without modifying disk.
    let pkg_dir = dir.path().join("existing_v3.lnote");
    let p0 = sample_page(page_id, None, 0);
    let b0 = sample_basenote(doc_id, "Existing V3", vec![page_id.to_string()]);
    LnotePackager::create_empty(&pkg_dir, &b0, &p0).expect("create_empty");
    let v2_chunk = raw_inkb_chunk(2, 0x02, b"valid-v2-seed");
    let v2_hash = sha256_hex(&v2_chunk);
    let p_v2 = sample_page(page_id, Some(v2_hash.clone()), 2);
    let m_v3 = LnotePackager::save_dirty_pages(
        &pkg_dir,
        &b0,
        &[p_v2],
        &[(v2_hash, v2_chunk)],
        &recovery_dir,
    )
    .expect("upgrade to v3");
    assert_eq!(m_v3.min_reader, 3);

    let before = snapshot_tree_bytes(&pkg_dir);
    for (label, payload) in &invalid_cases {
        let hash = sha256_hex(payload);
        let page = sample_page(page_id, Some(hash.clone()), 1);
        let mut b_mut = b0.clone();
        b_mut.title = format!("Rejected {label}");
        let err = LnotePackager::save_dirty_pages(
            &pkg_dir,
            &b_mut,
            &[page],
            &[(hash, payload.clone())],
            &recovery_dir,
        )
        .expect_err(&format!("{label} must be rejected even when minReader==3"));
        assert!(
            matches!(err, DocError::MalformedPage(_, _)),
            "{label}: expected MalformedPage, got {err:?}"
        );
    }
    assert_eq!(
        snapshot_tree_bytes(&pkg_dir),
        before,
        "existing package must remain byte-for-byte untouched after rejected stroke chunks"
    );

    // (c) Pre-existing on-disk non-INKB chunk referenced by layer.stroke_chunk must also be rejected
    // before modifying manifest/basenote/pages.
    let bad_disk_payload = b"not-inkb-already-on-disk".to_vec();
    let bad_disk_hash = put_chunk(&pkg_dir, &bad_disk_payload).expect("seed non-inkb chunk");
    let before_disk_ref = snapshot_tree_bytes(&pkg_dir);
    let page_bad_ref = sample_page(page_id, Some(bad_disk_hash), 1);
    let err = LnotePackager::save_dirty_pages(&pkg_dir, &b0, &[page_bad_ref], &[], &recovery_dir)
        .expect_err("non-INKB on-disk stroke chunk must be rejected");
    assert!(matches!(err, DocError::MalformedPage(_, _)));
    assert_eq!(snapshot_tree_bytes(&pkg_dir), before_disk_ref);
}

#[test]
fn test_plain_save_rejects_vault_marker_before_writing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("non_stroke.lnote");
    let recovery_dir = dir.path().join("recovery");

    let doc_id = "01JNONSTROKE00000000000001";
    let page_id = "01JNONSTROKEPAGE0000000001";
    let p0 = sample_page(page_id, None, 0);
    let b0 = sample_basenote(doc_id, "Non-Stroke Blobs", vec![page_id.to_string()]);
    LnotePackager::create_empty(&pkg_dir, &b0, &p0).expect("create_empty");

    let attachment_bytes = b"{\"attachments\":[{\"kind\":\"image\",\"w\":120}]}".to_vec();
    let attachment_hash = sha256_hex(&attachment_bytes);
    let vault_bytes = b"VAULT_ARGON2ID_AEAD_HEADER_BYTES".to_vec();
    let vault_hash = sha256_hex(&vault_bytes);
    let stroke_bytes = raw_inkb_chunk(2, 0x01, b"valid-stroke-v1");
    let stroke_hash = sha256_hex(&stroke_bytes);

    let mut page = sample_page(page_id, Some(stroke_hash.clone()), 2);
    page.attachment_chunk = Some(attachment_hash.clone());
    let mut base = b0;
    base.vault_header_chunk = Some(vault_hash.clone());

    let before = snapshot_tree_bytes(&pkg_dir);
    let result = LnotePackager::save_dirty_pages(
        &pkg_dir,
        &base,
        &[page],
        &[
            (attachment_hash.clone(), attachment_bytes.clone()),
            (vault_hash.clone(), vault_bytes.clone()),
            (stroke_hash.clone(), stroke_bytes),
        ],
        &recovery_dir,
    );
    assert!(matches!(result, Err(DocError::CryptoAuthFailed)));
    assert_eq!(snapshot_tree_bytes(&pkg_dir), before);
    assert!(write_recovery_snapshot(&recovery_dir, &base, &[], &[]).is_err());
    assert!(!recovery_dir.exists());
}

#[test]
fn plain_package_resaves_with_identical_payloads() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let base = sample_basenote("old", "Plain note", vec!["one".into()]);
    let page = sample_page("one", None, 0);
    LnotePackager::create_empty(root, &base, &page).unwrap();
    let loaded = LnotePackager::open_basenote(root).unwrap();
    let original = fs::read(root.join("basenote.v1.json")).unwrap();
    let manifest = LnotePackager::save_basenote_only(root, &loaded).unwrap();
    assert_eq!(manifest.min_reader, 2);
    assert!(!manifest.encrypted_vault);
    assert_eq!(original, fs::read(root.join("basenote.v2.json")).unwrap());
    assert_eq!(
        fs::read(root.join("pages/pone.v1.lpage")).unwrap(),
        serde_json::to_vec(&page).unwrap()
    );
}

#[test]
fn test_save_propagates_corrupted_on_disk_stroke_chunk_error_without_touching_manifest() {
    for (label, chunk_version, expected_min_reader) in
        [("v1_min2", 0x01u8, 2u32), ("v2_min3", 0x02u8, 3u32)]
    {
        let dir = tempfile::tempdir().expect("tempdir");
        let pkg_dir = dir.path().join(format!("corrupt_chunk_{label}.lnote"));
        let recovery_dir = dir.path().join("recovery");

        let doc_id = "01JCORRUPTONDISK0000000001";
        let page_id = "01JCORRUPTPAGE000000000001";
        let p0 = sample_page(page_id, None, 0);
        let b0 = sample_basenote(doc_id, "Corrupt Disk Chunk", vec![page_id.to_string()]);
        LnotePackager::create_empty(&pkg_dir, &b0, &p0).expect("create_empty");

        let payload = raw_inkb_chunk(3, chunk_version, b"initial-good-strokes");
        let hash = sha256_hex(&payload);
        let p1 = sample_page(page_id, Some(hash.clone()), 3);
        let m1 = LnotePackager::save_dirty_pages(
            &pkg_dir,
            &b0,
            std::slice::from_ref(&p1),
            &[(hash.clone(), payload)],
            &recovery_dir,
        )
        .expect("initial save");
        assert_eq!(m1.min_reader, expected_min_reader);

        // Corrupt the on-disk `.zst` chunk so `chunk_store::read_chunk` returns ChunkChecksumMismatch.
        let chunk_path = pkg_dir.join("chunks").join(format!("{hash}.zst"));
        let mut zst_bytes = fs::read(&chunk_path).expect("read zst");
        let last = zst_bytes.len() - 1;
        zst_bytes[last] ^= 0xFF;
        fs::write(&chunk_path, &zst_bytes).expect("corrupt zst");

        let before = snapshot_tree_bytes(&pkg_dir);

        // Re-save dirty page referencing the corrupted on-disk chunk (not in new_chunks).
        let mut b_mut = b0;
        b_mut.title = "Must Not Commit Over Corrupt Chunk".to_string();
        let err = LnotePackager::save_dirty_pages(&pkg_dir, &b_mut, &[p1], &[], &recovery_dir)
            .expect_err(&format!(
                "{label}: corrupt on-disk chunk error must not be swallowed"
            ));
        assert!(
            matches!(err, DocError::ChunkChecksumMismatch { hash: ref h } if h == &hash),
            "{label}: expected ChunkChecksumMismatch, got {err:?}"
        );
        assert_eq!(
            snapshot_tree_bytes(&pkg_dir),
            before,
            "{label}: disk state (manifest/basenote/pages/chunks) must remain untouched"
        );
    }
}

#[test]
fn test_missing_manifest_scans_clean_pages_and_preserves_min_reader_3() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("missing_manifest.lnote");
    let recovery_dir = dir.path().join("recovery");

    let doc_id = "01JMISSINGMAN0000000000001";
    let page_1_id = "01JMMCLEANV2PAGE0000000001";
    let page_2_id = "01JMMDIRTYV1PAGE0000000002";

    let p0 = sample_page(page_1_id, None, 0);
    let b0 = sample_basenote(doc_id, "Missing Manifest Test", vec![page_1_id.to_string()]);
    LnotePackager::create_empty(&pkg_dir, &b0, &p0).expect("create_empty");

    let v2_chunk = raw_inkb_chunk(4, 0x02, b"clean-page-1-v2-strokes");
    let v2_hash = sha256_hex(&v2_chunk);
    let v1_chunk_a = raw_inkb_chunk(2, 0x01, b"page-2-v1-initial");
    let v1_hash_a = sha256_hex(&v1_chunk_a);

    let p1 = sample_page(page_1_id, Some(v2_hash.clone()), 4);
    let p2 = sample_page(page_2_id, Some(v1_hash_a.clone()), 2);
    let b1 = sample_basenote(
        doc_id,
        "Two Pages With V2 Clean Page",
        vec![page_1_id.to_string(), page_2_id.to_string()],
    );
    let m1 = LnotePackager::save_dirty_pages(
        &pkg_dir,
        &b1,
        &[p1, p2],
        &[(v2_hash.clone(), v2_chunk), (v1_hash_a, v1_chunk_a)],
        &recovery_dir,
    )
    .expect("save two pages");
    assert_eq!(m1.min_reader, 3);
    let live_base = LnotePackager::open_basenote(&pkg_dir).expect("open basenote");
    assert!(live_base.page_generations.contains_key(page_1_id));

    // (a) Remove manifest.lnm; save ONLY dirty page_2 (v1 chunk) while base still has page_generations.
    fs::remove_file(pkg_dir.join("manifest.lnm")).expect("delete manifest.lnm");
    let v1_chunk_b = raw_inkb_chunk(3, 0x01, b"page-2-v1-updated-a");
    let v1_hash_b = sha256_hex(&v1_chunk_b);
    let p2_dirty_a = sample_page(page_2_id, Some(v1_hash_b.clone()), 3);
    let m2 = LnotePackager::save_dirty_pages(
        &pkg_dir,
        &live_base,
        &[p2_dirty_a],
        &[(v1_hash_b, v1_chunk_b)],
        &recovery_dir,
    )
    .expect("save after missing manifest with page_generations");
    assert_eq!(
        m2.min_reader, 3,
        "clean page_1's INKB v2 chunk must keep minReader == 3 when manifest.lnm was missing"
    );

    // (b) Remove manifest.lnm AND corrupt clean page_1's on-disk chunk -> must return error,
    // NOT downgrade minReader to 2 or recreate manifest.lnm!
    fs::remove_file(pkg_dir.join("manifest.lnm")).expect("delete manifest.lnm again");
    let v2_chunk_path = pkg_dir.join("chunks").join(format!("{v2_hash}.zst"));
    let mut zst = fs::read(&v2_chunk_path).expect("read v2 zst");
    let last = zst.len() - 1;
    zst[last] ^= 0xFF;
    fs::write(&v2_chunk_path, &zst).expect("corrupt clean page_1 chunk");

    let v1_chunk_d = raw_inkb_chunk(5, 0x01, b"page-2-v1-updated-c");
    let v1_hash_d = sha256_hex(&v1_chunk_d);
    let p2_dirty_c = sample_page(page_2_id, Some(v1_hash_d.clone()), 5);
    let err = LnotePackager::save_dirty_pages(
        &pkg_dir,
        &live_base,
        &[p2_dirty_c],
        &[(v1_hash_d, v1_chunk_d)],
        &recovery_dir,
    )
    .expect_err("corrupt clean-page chunk under missing manifest must fail");
    assert!(matches!(
        err,
        DocError::ChunkChecksumMismatch { hash: ref h } if h == &v2_hash
    ));
    assert!(
        !pkg_dir.join("manifest.lnm").exists(),
        "manifest.lnm must not be written when clean-page scan fails"
    );
}

#[test]
fn test_missing_manifest_scan_recoverable_pages_fallback_preserves_min_reader_3() {
    let dir = tempfile::tempdir().expect("tempdir");
    let fallback_pkg = dir.path().join("missing_manifest_fallback.lnote");
    let recovery_dir = dir.path().join("recovery");

    let doc_id = "01JMISSINGMANFB00000000001";
    let page_1_id = "01JMMFBCLEANV2PAGE00000001";
    let page_2_id = "01JMMFBDIRTYV1PAGE00000002";

    let p0 = sample_page(page_1_id, None, 0);
    let b0 = sample_basenote(
        doc_id,
        "Missing Manifest Fallback",
        vec![page_1_id.to_string()],
    );
    LnotePackager::create_empty(&fallback_pkg, &b0, &p0).expect("create_empty fallback");

    let clean_v2_bytes = raw_inkb_chunk(4, 0x02, b"fallback-clean-page-1-v2");
    let clean_v2_hash = sha256_hex(&clean_v2_bytes);
    let init_v1_bytes = raw_inkb_chunk(2, 0x01, b"fallback-page-2-v1");
    let init_v1_hash = sha256_hex(&init_v1_bytes);
    let b1 = sample_basenote(
        doc_id,
        "Two Pages Fallback",
        vec![page_1_id.to_string(), page_2_id.to_string()],
    );
    LnotePackager::save_dirty_pages(
        &fallback_pkg,
        &b1,
        &[
            sample_page(page_1_id, Some(clean_v2_hash.clone()), 4),
            sample_page(page_2_id, Some(init_v1_hash.clone()), 2),
        ],
        &[
            (clean_v2_hash, clean_v2_bytes),
            (init_v1_hash, init_v1_bytes),
        ],
        &recovery_dir,
    )
    .expect("save fallback two pages");
    fs::remove_file(fallback_pkg.join("manifest.lnm")).expect("delete fallback manifest.lnm");

    // Pass base with EMPTY page_generations so packager must fall back to `scan_recoverable_pages`.
    let mut base_no_gens = b1;
    base_no_gens.page_generations.clear();
    let updated_v1_bytes = raw_inkb_chunk(4, 0x01, b"fallback-page-2-v1-updated");
    let updated_v1_hash = sha256_hex(&updated_v1_bytes);
    let p2_dirty = sample_page(page_2_id, Some(updated_v1_hash.clone()), 4);
    let m3 = LnotePackager::save_dirty_pages(
        &fallback_pkg,
        &base_no_gens,
        &[p2_dirty],
        &[(updated_v1_hash, updated_v1_bytes)],
        &recovery_dir,
    )
    .expect("save after missing manifest via scan_recoverable_pages fallback");
    assert_eq!(
        m3.min_reader, 3,
        "scan_recoverable_pages fallback must find clean page_1's INKB v2 chunk and keep minReader == 3"
    );
    let reopened = LnotePackager::open_basenote(&fallback_pkg).unwrap();
    assert_eq!(reopened.page_generations[page_1_id], 2);
    assert_eq!(reopened.stroke_count_before_saving, 8);
    assert_eq!(
        LnotePackager::load_page(&fallback_pkg, page_1_id)
            .unwrap()
            .total_stroke_count(),
        4
    );
}

#[test]
fn test_create_empty_refuses_to_overwrite_existing_manifest() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkg_dir = dir.path().join("no_overwrite.lnote");
    let recovery_dir = dir.path().join("recovery");

    let doc_id = "01JNOOVERWRITE000000000001";
    let page_id = "01JNOOVERPAGE0000000000001";
    let p0 = sample_page(page_id, None, 0);
    let b0 = sample_basenote(doc_id, "Original Package", vec![page_id.to_string()]);
    LnotePackager::create_empty(&pkg_dir, &b0, &p0).expect("initial create_empty");

    let v2_chunk = raw_inkb_chunk(3, 0x02, b"original-v2-ink");
    let v2_hash = sha256_hex(&v2_chunk);
    let p1 = sample_page(page_id, Some(v2_hash.clone()), 3);
    let m_v3 = LnotePackager::save_dirty_pages(
        &pkg_dir,
        &b0,
        &[p1],
        &[(v2_hash, v2_chunk)],
        &recovery_dir,
    )
    .expect("save v2 chunk");
    assert_eq!(m_v3.min_reader, 3);

    // (a) Calling create_empty on an existing minReader=3 package must fail with AlreadyExists
    // and leave every file on disk byte-for-byte intact.
    let before_v3 = snapshot_tree_bytes(&pkg_dir);
    let intruder_page = sample_page("01JINTRUDER000000000000001", None, 0);
    let intruder_base = sample_basenote(
        "01JINTRUDERDOC000000000001",
        "Overwrite Attempt",
        vec![intruder_page.id.clone()],
    );
    let err = LnotePackager::create_empty(&pkg_dir, &intruder_base, &intruder_page)
        .expect_err("create_empty must refuse when manifest.lnm already exists");
    assert!(
        matches!(err, DocError::Io(ref io_err) if io_err.kind() == std::io::ErrorKind::AlreadyExists),
        "expected AlreadyExists IO error, got {err:?}"
    );
    assert_eq!(
        snapshot_tree_bytes(&pkg_dir),
        before_v3,
        "existing package must remain byte-for-byte intact after refused create_empty"
    );

    // (b) When existing manifest has future minReader=4, create_empty propagates UnsupportedFormat
    // and leaves every file on disk byte-for-byte intact.
    let mut future_manifest = m_v3;
    future_manifest.min_reader = 4;
    fs::write(
        pkg_dir.join("manifest.lnm"),
        serde_json::to_vec_pretty(&future_manifest).expect("serialize future manifest"),
    )
    .expect("write future manifest");
    let before_v4 = snapshot_tree_bytes(&pkg_dir);

    let err_future = LnotePackager::create_empty(&pkg_dir, &intruder_base, &intruder_page)
        .expect_err("create_empty must propagate UnsupportedFormat for future minReader");
    assert!(
        matches!(
            err_future,
            DocError::UnsupportedFormat {
                required_reader: 4,
                max_supported: 3,
            }
        ),
        "expected UnsupportedFormat(4, 3), got {err_future:?}"
    );
    assert_eq!(
        snapshot_tree_bytes(&pkg_dir),
        before_v4,
        "future-minReader package must remain byte-for-byte intact after refused create_empty"
    );
}

#[test]
fn rejected_references_leave_active_generation_intact() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("note");
    let base = sample_basenote("doc", "safe", vec!["page".into()]);
    let page = sample_page("page", None, 0);
    LnotePackager::create_empty(&root, &base, &page).unwrap();
    let before = snapshot_tree_bytes(&root);
    let valid = raw_inkb_chunk(1, 2, b"real");
    ink_doc::codec::decode_strokes_inkb(&valid).unwrap();
    for (raw, count, supply) in [
        (&valid[..10], 1, true),
        (&valid[..], 2, true),
        (&valid[..], 1, false),
    ] {
        let hash = sha256_hex(raw);
        let chunks = if supply {
            vec![(hash.clone(), raw.to_vec())]
        } else {
            vec![]
        };
        let dirty = sample_page("page", Some(hash), count);
        assert!(
            LnotePackager::save_dirty_pages(&root, &base, &[dirty], &chunks, dir.path()).is_err()
        );
        assert_eq!(snapshot_tree_bytes(&root), before);
    }
    for mut dirty in [sample_page("page", None, 1), page.clone()] {
        dirty.stroke_count_before_saving = 1;
        assert!(LnotePackager::save_dirty_pages(&root, &base, &[dirty], &[], dir.path()).is_err());
        assert_eq!(snapshot_tree_bytes(&root), before);
    }
}

#[test]
fn ambiguous_or_missing_clean_generation_aborts_without_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("note");
    let base = sample_basenote("doc", "safe", vec!["page".into()]);
    LnotePackager::create_empty(&root, &base, &sample_page("page", None, 0)).unwrap();
    fs::remove_file(root.join("manifest.lnm")).unwrap();
    let first = root.join("pages/ppage.v1.lpage");
    let second = root.join("pages/ppage.v2.lpage");
    fs::copy(&first, &second).unwrap();
    for missing in [false, true] {
        if missing {
            fs::remove_file(&first).unwrap();
            fs::remove_file(&second).unwrap();
        }
        let before = snapshot_tree_bytes(&root);
        assert!(LnotePackager::save_dirty_pages(&root, &base, &[], &[], dir.path()).is_err());
        assert_eq!(snapshot_tree_bytes(&root), before);
    }
}

/// Creates a directory link without special privileges: a junction on Windows, else a symlink.
fn link_dir(target: &Path, link: &Path) {
    #[cfg(windows)]
    {
        let out = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([link, target])
            .output()
            .expect("run mklink");
        assert!(out.status.success(), "mklink failed: {out:?}");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).expect("symlink");
}

/// A package with one saved page, and that page with a second version ready to save.
fn package_with_ink(root: &Path) -> (BaseNoteMeta, PageRecord, (String, Vec<u8>)) {
    let base = sample_basenote("doc", "links", vec!["page".into()]);
    LnotePackager::create_empty(root, &base, &sample_page("page", None, 0)).unwrap();
    let chunk = |tag: &[u8]| {
        let raw = raw_inkb_chunk(1, 2, tag);
        (sha256_hex(&raw), raw)
    };
    let first = chunk(b"first");
    let page = sample_page("page", Some(first.0.clone()), 1);
    let recovery = root.with_extension("recovery");
    LnotePackager::save_dirty_pages(root, &base, &[page], &[first], &recovery).unwrap();
    let second = chunk(b"second");
    let page = sample_page("page", Some(second.0.clone()), 1);
    (base, page, second)
}

#[test]
fn linked_directories_are_never_followed() {
    for name in ["pages", "chunks", "pdfs", "audio", ""] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("note.lnote");
        let (base, page, chunk) = package_with_ink(&root);
        let outside = dir.path().join("outside");
        let linked = if name.is_empty() {
            root.clone()
        } else {
            root.join(name)
        };
        fs::rename(&linked, &outside).unwrap();
        link_dir(&outside, &linked);
        fs::write(outside.join("ppage.v1.lpage"), b"not ours").unwrap();
        fs::write(outside.join(format!("{}.zst", "a".repeat(64))), b"not ours").unwrap();
        let before = snapshot_tree_bytes(&outside);

        let unsafe_path = |result: Result<(), DocError>| {
            assert!(
                matches!(result, Err(DocError::UnsafePath(_))),
                "'{name}' link must be refused, got {result:?}"
            );
        };
        unsafe_path(LnotePackager::open_manifest(&root).map(drop));
        unsafe_path(LnotePackager::load_page(&root, "page").map(drop));
        unsafe_path(LnotePackager::gc_unreferenced_blobs(&root).map(drop));
        unsafe_path(LnotePackager::save_basenote_only(&root, &base).map(drop));
        unsafe_path(
            LnotePackager::save_dirty_pages(&root, &base, &[page], &[chunk], dir.path()).map(drop),
        );
        unsafe_path(
            LnotePackager::create_empty(&root, &base, &sample_page("p", None, 0)).map(drop),
        );
        if name == "pages" || name.is_empty() {
            unsafe_path(scan_recoverable_pages(&root).map(drop));
        }
        if name == "chunks" || name.is_empty() {
            unsafe_path(put_chunk(&root, b"x").map(drop));
            unsafe_path(read_chunk(&root, &sha256_hex(b"x")).map(drop));
        }
        if name == "pdfs" || name.is_empty() {
            unsafe_path(LnotePackager::put_pdf_dedup(&root, b"x").map(drop));
        }
        assert_eq!(snapshot_tree_bytes(&outside), before, "'{name}'");
    }
}

#[cfg(unix)]
#[test]
fn linked_files_are_never_followed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("note.lnote");
    let (base, page, chunk) = package_with_ink(&root);
    let hash = LnotePackager::load_page(&root, "page").unwrap().layers[0]
        .stroke_chunk
        .clone()
        .unwrap();
    for name in [
        "manifest.lnm".to_string(),
        "basenote.v2.json".into(),
        "pages/ppage.v2.lpage".into(),
        format!("chunks/{hash}.zst"),
    ] {
        let file = root.join(&name);
        let outside = dir.path().join("outside");
        fs::rename(&file, &outside).unwrap();
        std::os::unix::fs::symlink(&outside, &file).unwrap();
        assert!(
            matches!(
                LnotePackager::verify_health(&root, true),
                Err(DocError::UnsafePath(_))
            ),
            "{name}"
        );
        fs::remove_file(&file).unwrap();
        fs::rename(&outside, &file).unwrap();
    }
    // A link that looks like an old generation is neither followed nor removed.
    let outside = dir.path().join("outside");
    fs::write(&outside, b"not ours").unwrap();
    let old = root.join("pages/ppage.v1.lpage");
    std::os::unix::fs::symlink(&outside, &old).unwrap();
    LnotePackager::save_dirty_pages(&root, &base, &[page], &[chunk], dir.path()).unwrap();
    assert_eq!(fs::read(&outside).unwrap(), b"not ours");
    assert!(fs::symlink_metadata(&old).unwrap().file_type().is_symlink());
}

#[test]
fn cleanup_removes_only_file_names_the_packager_writes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("note.lnote");
    let (base, page, chunk) = package_with_ink(&root);
    let foreign = [
        "basenote.v01.json",
        "pages/ppage.v01.lpage",
        "pages/readme.txt",
        "chunks/readme.zst",
        "pdfs/manual.pdf",
    ];
    for name in foreign {
        fs::write(root.join(name), b"not ours").unwrap();
    }
    LnotePackager::save_dirty_pages(&root, &base, &[page], &[chunk], dir.path()).unwrap();
    assert_eq!(LnotePackager::gc_unreferenced_blobs(&root).unwrap(), 1);
    for name in foreign {
        assert!(root.join(name).exists(), "{name} was deleted");
    }
    assert!(!root.join("pages/ppage.v2.lpage").exists());
    assert!(!root.join("basenote.v2.json").exists());
}

#[test]
fn damaged_clean_page_does_not_block_other_pages() {
    type Damage = fn(&Path, &str);
    let damage: [(&str, Damage); 4] = [
        ("chunk missing", |root, hash| {
            fs::remove_file(root.join(format!("chunks/{hash}.zst"))).unwrap();
        }),
        ("chunk damaged", |root, hash| {
            fs::write(root.join(format!("chunks/{hash}.zst")), b"bad").unwrap();
        }),
        ("page missing", |root, _| {
            fs::remove_file(root.join("pages/pone.v2.lpage")).unwrap();
        }),
        ("page damaged", |root, _| {
            fs::write(root.join("pages/pone.v2.lpage"), b"{bad").unwrap();
        }),
    ];
    for (label, damage) in damage {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("note.lnote");
        let recovery = dir.path().join("recovery");
        let base = sample_basenote("doc", "damage", vec!["one".into(), "two".into()]);
        LnotePackager::create_empty(
            &root,
            &sample_basenote("doc", "damage", vec!["one".into()]),
            &sample_page("one", None, 0),
        )
        .unwrap();
        let chunk = |count, tag: &[u8]| {
            let raw = raw_inkb_chunk(count, 2, tag);
            (sha256_hex(&raw), raw)
        };
        let (one, two) = (chunk(3, b"one"), chunk(2, b"two"));
        let pages = [
            sample_page("one", Some(one.0.clone()), 3),
            sample_page("two", Some(two.0.clone()), 2),
        ];
        let hash = one.0.clone();
        LnotePackager::save_dirty_pages(&root, &base, &pages, &[one, two], &recovery).unwrap();
        damage(&root, &hash);
        let file = root.join("pages/pone.v2.lpage");
        let left = fs::read(&file).ok();

        let new = chunk(7, b"new ink");
        let page = sample_page("two", Some(new.0.clone()), 7);
        for generation in [3, 4] {
            // The total in `base` is stale on purpose: the packager must work it out itself.
            let manifest = LnotePackager::save_dirty_pages(
                &root,
                &base,
                std::slice::from_ref(&page),
                std::slice::from_ref(&new),
                &recovery,
            )
            .unwrap_or_else(|err| panic!("{label}: {err}"));
            assert_eq!(manifest.active_generation, Some(generation));
            assert_eq!(manifest.min_reader, 3, "{label}");
            let saved = LnotePackager::open_basenote(&root).unwrap();
            assert_eq!(saved.page_generations["one"], 2, "{label}");
            assert_eq!(saved.stroke_count_before_saving, 3 + 7, "{label}");
            assert_eq!(fs::read(&file).ok(), left, "{label}");
        }
        assert_eq!(LnotePackager::load_page(&root, "two").unwrap(), page);
        // The damage is still reported, not papered over.
        let health = LnotePackager::verify_health(&root, true);
        assert!(!health.is_ok_and(|h| h.healthy), "{label}");
        assert!(!recovery.exists(), "{label}: no recovery copy is needed");
    }
}

#[test]
fn unreadable_old_version_of_the_changed_page_falls_back_to_the_callers_total() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("note.lnote");
    let (mut base, page, chunk) = package_with_ink(&root);
    base.page_order.push("two".into());
    let two = sample_page("two", Some(chunk.0.clone()), 1);
    let chunks = [chunk];
    LnotePackager::save_dirty_pages(&root, &base, &[two], &chunks, dir.path()).unwrap();
    fs::remove_file(root.join("pages/ppage.v2.lpage")).unwrap();
    fs::remove_file(root.join("pages/ptwo.v3.lpage")).unwrap();
    base.stroke_count_before_saving = 2;
    LnotePackager::save_dirty_pages(&root, &base, &[page], &chunks, dir.path()).unwrap();
    let saved = LnotePackager::open_basenote(&root).unwrap();
    assert_eq!(saved.stroke_count_before_saving, 2);
}

#[test]
fn retrying_a_failed_save_reuses_its_recovery_copy() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("note.lnote");
    let recovery = dir.path().join("recovery");
    let (mut base, mut page, chunk) = package_with_ink(&root);
    page.attachment_chunk = Some(sha256_hex(b"never written"));

    // Every retry has new timestamps, as in `DocumentSession::save_document_atomic`.
    let mut fail = |page: &PageRecord| {
        let mut page = page.clone();
        base.updated_hlc.wall_ms += 5_000;
        page.edited_at_ms = i64::try_from(base.updated_hlc.wall_ms).unwrap();
        let chunks = std::slice::from_ref(&chunk);
        match LnotePackager::save_dirty_pages(&root, &base, &[page], chunks, &recovery) {
            Err(DocError::PostSaveVerificationFailed { recovery_path, .. }) => recovery_path,
            other => panic!("expected a recovery copy, got {other:?}"),
        }
    };
    let first = fail(&page);
    let before = snapshot_tree_bytes(&recovery);
    assert_eq!([fail(&page), fail(&page)], [first.clone(), first.clone()]);
    assert_eq!(snapshot_tree_bytes(&recovery), before);

    // Different content needs a copy of its own.
    page.rotation_deg = 90;
    let second = fail(&page);
    assert_ne!(second, first);
    assert_eq!(fail(&page), second);

    // A copy that has been damaged is no copy, but it is not ours to delete either.
    let kept = Path::new(&second).join(format!("chunks/{}.zst", chunk.0));
    fs::write(&kept, b"bad").unwrap();
    let third = fail(&page);
    assert!(![&first, &second].contains(&&third));
    assert_eq!(fail(&page), third);
    assert_eq!(fs::read(&kept).unwrap(), b"bad");
    assert_eq!(list_recovery_snapshots(&recovery).unwrap().len(), 3);
}

#[test]
fn recovery_copy_lists_the_audio_it_leaves_out() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("note.lnote");
    let recovery = dir.path().join("recovery");
    let (base, mut page, chunk) = package_with_ink(&root);
    fs::write(root.join("audio/track_000.opus"), b"sound").unwrap();
    page.attachment_chunk = Some(sha256_hex(b"never written"));
    LnotePackager::save_dirty_pages(&root, &base, &[page], &[chunk], &recovery).unwrap_err();
    let copy = &list_recovery_snapshots(&recovery).unwrap()[0];
    let missing: serde_json::Value =
        serde_json::from_slice(&fs::read(copy.join("recovery-missing.json")).unwrap()).unwrap();
    assert_eq!(
        missing["missingAudio"],
        serde_json::json!(["track_000.opus"])
    );
    assert_eq!(
        missing["missingChunks"],
        serde_json::json!([sha256_hex(b"never written")])
    );
}

/// JSON does not bring every decimal back exactly, and such a page must still be saved.
#[test]
fn every_template_spacing_can_be_saved() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("note.lnote");
    let recovery = dir.path().join("recovery");
    let base = sample_basenote("doc", "spacing", vec!["one".into()]);
    LnotePackager::create_empty(&root, &base, &sample_page("one", None, 0)).unwrap();
    for tenths in [101_u16, 181, 227, 399] {
        for spacing in [
            f64::from(f32::from(tenths) / 10.0),
            f64::from(f32::from(tenths) / 10.0 + 0.01),
        ] {
            let mut page = sample_page("one", None, 0);
            page.template_override = Some(serde_json::json!({ "spacingPt": spacing }));
            LnotePackager::save_dirty_pages(&root, &base, &[page], &[], &recovery)
                .unwrap_or_else(|err| panic!("{spacing}: {err}"));
            // Once more with what was read, as after opening the note.
            let read = LnotePackager::load_page(&root, "one").unwrap();
            LnotePackager::save_dirty_pages(&root, &base, &[read], &[], &recovery)
                .unwrap_or_else(|err| panic!("{spacing} again: {err}"));
        }
    }
}
