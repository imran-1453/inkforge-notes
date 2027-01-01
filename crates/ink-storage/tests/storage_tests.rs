//! Integration & acceptance tests for `T-027` (`crates/ink-storage`).
//!
//! Covers all 8 Rust TDD criteria from `docs/specs/05_document_format_storage_and_undo.md` §5
//! plus trash 30-day purge, sync state CRUD, and `StorageEngine` facade workflows.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ink_contracts::pack_premul_rgba8;
use ink_storage::{
    ui_prefs_repo, AppearanceEyeCareConfig, BookmarkRow, CustomPenCaseConfig, EraserPreferences,
    FileStamp, LassoFilterMask, LexoRank, MetaDatabase, NamedColorPalette, NewDocument, NewFolder,
    PageRow, SearchQuery, SortBy, SpatialRegionInput, StorageEngine, StorageError, SyncStateRow,
    ToolbarLayoutConfig, ISO_A4_PT, MAX_PALETTE_SWATCHES, MAX_PEN_SLOTS,
    PREF_KEY_APPEARANCE_EYE_CARE, PREF_KEY_ERASER_PREFS, PREF_KEY_LASSO_FILTER, PREF_KEY_PEN_CASE,
    PREF_KEY_TOOLBAR_LAYOUT, SYNC_STATUS_CLEAN, SYNC_STATUS_CONFLICT, TRASH_RETENTION_MS,
};

static TEMP_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

/// RAII temporary directory guard under `std::env::temp_dir()` (no `tempfile` dev-dep needed).
struct TempTestDir {
    path: PathBuf,
}

impl TempTestDir {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0_u128, |d| d.as_nanos());
        let seq = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("ink_storage_{prefix}_{pid}_{nanos}_{seq}"));
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        Self { path: dir }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempTestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn assert_strictly_sorted(ranks: &[LexoRank]) {
    for pair in ranks.windows(2) {
        assert!(
            pair[0] < pair[1],
            "LexoRank order violated: '{}' >= '{}'",
            pair[0].as_str(),
            pair[1].as_str()
        );
    }
}

#[test]
fn test_lexorank_10k_head_tail_middle_inserts() {
    let mut ranks: Vec<LexoRank> = vec![LexoRank::between(None, None).expect("initial rank")];
    let mut rebalance_count = 0_usize;

    // 3,000 head inserts
    for _ in 0..3_000 {
        let next = ranks[0].as_str();
        let new_rank = LexoRank::between(None, Some(next)).expect("head insert");
        assert!(new_rank.as_str() < next);
        ranks.insert(0, new_rank);
        if ranks[0].needs_rebalance() {
            ranks = LexoRank::generate_balanced(ranks.len());
            rebalance_count += 1;
        }
        assert!(ranks[0] < ranks[1]);
    }
    assert_strictly_sorted(&ranks);

    // 3,000 tail inserts
    for _ in 0..3_000 {
        let prev = ranks[ranks.len() - 1].as_str();
        let new_rank = LexoRank::between(Some(prev), None).expect("tail insert");
        assert!(prev < new_rank.as_str());
        ranks.push(new_rank);
        if ranks[ranks.len() - 1].needs_rebalance() {
            ranks = LexoRank::generate_balanced(ranks.len());
            rebalance_count += 1;
        }
        let n = ranks.len();
        assert!(ranks[n - 2] < ranks[n - 1]);
    }
    assert_strictly_sorted(&ranks);

    // 4,000 middle inserts (repeatedly bisecting the midpoint)
    for _ in 0..4_000 {
        let mid_idx = ranks.len() / 2;
        let prev = ranks[mid_idx - 1].as_str();
        let next = ranks[mid_idx].as_str();
        let new_rank = LexoRank::between(Some(prev), Some(next)).expect("middle insert");
        assert!(prev < new_rank.as_str());
        assert!(new_rank.as_str() < next);
        ranks.insert(mid_idx, new_rank);
        if ranks[mid_idx].needs_rebalance() {
            ranks = LexoRank::generate_balanced(ranks.len());
            rebalance_count += 1;
        }
    }

    assert_eq!(ranks.len(), 10_001);
    assert_strictly_sorted(&ranks);
    assert!(
        rebalance_count > 0,
        "10k dense inserts should exercise auto-rebalance at least once"
    );
}

#[test]
fn test_fts5_turkish_diacritic_search() {
    let mut engine = StorageEngine::open_in_memory().expect("open in-memory");

    let target_doc = engine
        .create_document(&NewDocument::new(
            "doc-turkish-target",
            None,
            "Matematik Ders Notları",
            "doc-turkish-target.lnote",
        ))
        .expect("create target doc");

    // Seed 500 background pages across a corpus document to validate indexed latency at scale.
    let corpus_doc = engine
        .create_document(&NewDocument::new(
            "doc-corpus",
            None,
            "Genel Arşiv",
            "doc-corpus.lnote",
        ))
        .expect("create corpus doc");

    for i in 0..500_u32 {
        let page_id = format!("page-corpus-{i:04}");
        engine
            .index_fts_text(
                &corpus_doc.id,
                &page_id,
                "handwriting",
                &format!("Fizik mekanik denklemleri ve termodinamik çalışma sayfası numara {i}"),
            )
            .expect("index corpus page");
    }

    engine
        .index_fts_text(
            &target_doc.id,
            "page-turkish-01",
            "handwriting",
            "İstanbul'da Öğrenci Çözümleri ve Kırmızı Kalem Notları",
        )
        .expect("index Turkish target");

    // Warm up query planner once, then time all 3 Turkish diacritic-stripped queries.
    let _ = engine
        .search_fts5(&SearchQuery::new("mekanik"))
        .expect("warmup query");

    let latency_budget = if std::env::var_os("CI").is_some() {
        Duration::from_millis(50)
    } else {
        Duration::from_millis(5)
    };

    for term in ["istanbul", "cozum", "ogrenci", "kirmizi"] {
        let start = Instant::now();
        let hits = engine
            .search_fts5(&SearchQuery::new(term))
            .expect("search Turkish term");
        let elapsed = start.elapsed();

        assert!(
            hits.iter().any(|h| h.document_id == target_doc.id),
            "expected term '{term}' to match Turkish document; hits={hits:?}"
        );
        assert!(
            elapsed < latency_budget,
            "FTS5 query '{term}' took {elapsed:?} >= budget {latency_budget:?}"
        );
    }
}

fn page_row(doc_id: &str, page_id: &str, stroke_count: i64) -> PageRow {
    PageRow {
        id: page_id.to_owned(),
        document_id: doc_id.to_owned(),
        order_key: LexoRank::between(None, None).expect("rank").into_string(),
        width_pt: f64::from(ISO_A4_PT.width_pt),
        height_pt: f64::from(ISO_A4_PT.height_pt),
        rotation_deg: 0,
        template_json: None,
        pdf_hash: None,
        pdf_page_index: None,
        stroke_count,
        ocr_dirty: false,
        updated_at_ms: 1_700_000_000_000,
    }
}

#[test]
fn sync_document_pages_matches_the_package_or_changes_nothing() {
    let mut engine = StorageEngine::open_in_memory().expect("open");
    let doc = engine
        .create_document_with_page(
            &NewDocument::new("doc", None, "Note", "doc.lnote"),
            &page_row("doc", "old", 5),
        )
        .expect("create");
    assert_eq!(doc.page_count, 1);
    engine
        .index_fts_text("doc", "old", "handwriting", "gravity")
        .expect("index");
    let find = |engine: &StorageEngine| {
        let query = SearchQuery {
            text: "gravity".to_owned(),
            folder_id: None,
            include_locked: false,
            limit: 10,
        };
        engine.search_fts5(&query).expect("search").len()
    };
    assert_eq!(find(&engine), 1);

    let order = ["a".to_owned(), "b".to_owned()];
    let mut bad = page_row("doc", "b", 2);
    bad.width_pt = -1.0;
    let before = engine.list_pages("doc").expect("list");
    for second in [bad, page_row("other", "b", 2)] {
        assert!(engine
            .sync_document_pages("doc", &order, &[page_row("doc", "a", 1), second])
            .is_err());
        assert_eq!(engine.list_pages("doc").expect("list"), before);
    }

    engine
        .sync_document_pages(
            "doc",
            &order,
            &[page_row("doc", "a", 1), page_row("doc", "b", 2)],
        )
        .expect("sync");
    let pages = engine.list_pages("doc").expect("list");
    let counts: Vec<_> = pages
        .iter()
        .map(|p| (p.id.as_str(), p.stroke_count))
        .collect();
    assert_eq!(counts, [("a", 1), ("b", 2)]);
    assert_eq!(find(&engine), 0, "text of a removed page is still found");
    let row = engine.get_document("doc").expect("get").expect("row");
    assert_eq!(row.page_count, 2);
    // An old edit time never makes the document look older.
    assert_eq!(row.updated_at_ms, doc.updated_at_ms);
}

#[test]
fn create_document_with_page_is_all_or_nothing() {
    let mut engine = StorageEngine::open_in_memory().expect("open");
    let mut page = page_row("doc", "p", 0);
    page.rotation_deg = 45;
    let new_doc = NewDocument::new("doc", None, "Note", "doc.lnote");
    assert!(engine.create_document_with_page(&new_doc, &page).is_err());
    assert_eq!(engine.get_document("doc").expect("get"), None);
}

#[test]
fn test_rtree_spatial_region_lookup() {
    let mut engine = StorageEngine::open_in_memory().expect("open in-memory");
    let doc = engine
        .create_document(&NewDocument::new(
            "doc-spatial",
            None,
            "OCR Sayfası",
            "doc-spatial.lnote",
        ))
        .expect("create doc");
    let page = PageRow {
        id: "page-spatial-1".to_owned(),
        document_id: doc.id.clone(),
        order_key: LexoRank::between(None, None).expect("rank").into_string(),
        width_pt: f64::from(ISO_A4_PT.width_pt),
        height_pt: f64::from(ISO_A4_PT.height_pt),
        rotation_deg: 0,
        template_json: None,
        pdf_hash: None,
        pdf_page_index: None,
        stroke_count: 0,
        ocr_dirty: false,
        updated_at_ms: 1_700_000_000_000,
    };
    engine.upsert_page(&page).expect("upsert page");

    // Insert 1,000 deterministic OCR word bounding boxes on a 40x25 grid.
    let mut boxes = Vec::with_capacity(1_000);
    for idx in 0..1_000_usize {
        let col = (idx % 40) as f64;
        let row = (idx / 40) as f64;
        let min_x = col * 14.0;
        let max_x = min_x + 10.0;
        let min_y = row * 30.0;
        let max_y = min_y + 20.0;
        let ref_id = format!("word-{idx:04}");
        let input = SpatialRegionInput {
            page_id: page.id.clone(),
            kind: "ocr_word".to_owned(),
            ref_id: ref_id.clone(),
            min_x,
            max_x,
            min_y,
            max_y,
        };
        engine
            .insert_spatial_region(&input)
            .expect("insert spatial region");
        boxes.push((ref_id, min_x, max_x, min_y, max_y));
    }

    // Query rectangle intersecting a deterministic subset of grid cells.
    let (q_min_x, q_max_x, q_min_y, q_max_y) = (75.0, 215.0, 125.0, 345.0);
    let expected: HashSet<String> = boxes
        .iter()
        .filter(|(_, min_x, max_x, min_y, max_y)| {
            *max_x >= q_min_x && *min_x <= q_max_x && *max_y >= q_min_y && *min_y <= q_max_y
        })
        .map(|(ref_id, ..)| ref_id.clone())
        .collect();
    assert!(!expected.is_empty());

    let hits = engine
        .query_spatial_regions(&page.id, q_min_x, q_max_x, q_min_y, q_max_y)
        .expect("query spatial regions");
    let actual: HashSet<String> = hits.into_iter().map(|h| h.ref_id).collect();

    assert_eq!(
        actual, expected,
        "R-Tree lookup must achieve 100% precision and 100% recall"
    );

    let removed = engine
        .delete_page_spatial_regions(&page.id)
        .expect("delete spatial regions");
    assert_eq!(removed, 1_000);
    assert_eq!(
        engine
            .query_spatial_regions(&page.id, 0.0, 1000.0, 0.0, 1000.0)
            .expect("query empty")
            .len(),
        0
    );
}

#[test]
fn test_locked_folder_delete_blocked() {
    let mut engine = StorageEngine::open_in_memory().expect("open in-memory");

    engine
        .create_folder(&NewFolder::new("f-root", None, "Üniversite"))
        .expect("create root");
    engine
        .create_folder(&NewFolder::new(
            "f-child",
            Some("f-root".to_owned()),
            "2. Sınıf",
        ))
        .expect("create child");
    engine
        .create_folder(&NewFolder::new(
            "f-grandchild",
            Some("f-child".to_owned()),
            "Kişisel Kasa",
        ))
        .expect("create grandchild");

    let mut locked_doc = NewDocument::new(
        "doc-secret",
        Some("f-grandchild".to_owned()),
        "Şifreli Günlük",
        "doc-secret.lnote",
    );
    locked_doc.is_locked = true;
    locked_doc.vault_key_id = Some("vault-key-1".to_owned());
    engine
        .create_document(&locked_doc)
        .expect("create locked doc");

    engine
        .create_document(&NewDocument::new(
            "doc-public",
            Some("f-root".to_owned()),
            "Genel Not",
            "doc-public.lnote",
        ))
        .expect("create public doc");

    // Hard delete of root must fail with FolderContainsLockedNotes and delete 0 rows.
    let err = engine
        .delete_folder("f-root")
        .expect_err("deleting root containing nested locked note must be blocked");
    assert!(
        matches!(
            err,
            StorageError::FolderContainsLockedNotes {
                ref folder_id,
                locked_count: 1
            } if folder_id == "f-root"
        ),
        "unexpected error: {err:?}"
    );

    // Soft-delete of root must also be blocked.
    let trash_err = engine
        .soft_delete_folder("f-root", 1_700_000_000_000)
        .expect_err("soft-deleting root containing nested locked note must be blocked");
    assert!(matches!(
        trash_err,
        StorageError::FolderContainsLockedNotes {
            locked_count: 1,
            ..
        }
    ));

    // Confirm zero folders or documents were deleted or trashed.
    assert!(engine.get_folder("f-root").expect("get root").is_some());
    assert!(engine.get_folder("f-child").expect("get child").is_some());
    assert!(engine
        .get_folder("f-grandchild")
        .expect("get grandchild")
        .is_some());
    assert!(engine
        .get_document("doc-secret")
        .expect("get secret")
        .is_some());
    assert!(engine
        .get_folder("f-root")
        .expect("get root")
        .unwrap()
        .trashed_at_ms
        .is_none());

    // After unlocking, folder subtree deletion succeeds cleanly.
    engine
        .set_locked("doc-secret", false, None)
        .expect("unlock doc");
    engine
        .delete_folder("f-root")
        .expect("delete unlocked folder tree");
    assert!(engine.get_folder("f-root").expect("root gone").is_none());
    assert!(engine
        .get_folder("f-grandchild")
        .expect("grandchild gone")
        .is_none());
}

#[test]
fn test_locked_note_excluded_from_fts5_search() {
    let mut engine = StorageEngine::open_in_memory().expect("open in-memory");

    let mut locked = NewDocument::new("doc-locked", None, "Gizli Kasa", "doc-locked.lnote");
    locked.is_locked = true;
    engine.create_document(&locked).expect("create locked doc");

    let public = NewDocument::new("doc-public", None, "Açık Not", "doc-public.lnote");
    engine.create_document(&public).expect("create public doc");

    // Privacy guard 1: default index_fts_text refuses to write plaintext for locked docs.
    let was_indexed = engine
        .index_fts_text(
            "doc-locked",
            "page-locked-1",
            "handwriting",
            "TopSecretParolaGizliBilgi",
        )
        .expect("index locked with default policy");
    assert!(
        !was_indexed,
        "locked note must not be written into ocr_fts5"
    );

    engine
        .index_fts_text(
            "doc-public",
            "page-public-1",
            "handwriting",
            "TopSecretParolaGizliBilgi herkese açık örnek",
        )
        .expect("index public");

    // Privacy guard 2: even when explicitly indexed with allow_locked_indexing = true,
    // default SearchQuery (include_locked = false) must return 0 locked documents.
    let explicit_indexed = engine
        .index_fts_text_with_policy(
            "doc-locked",
            "page-locked-1",
            "handwriting",
            "TopSecretParolaGizliBilgi",
            true,
        )
        .expect("explicit opt-in index");
    assert!(explicit_indexed);

    let default_hits = engine
        .search_fts5(&SearchQuery::new("TopSecretParolaGizliBilgi"))
        .expect("default search");
    assert_eq!(default_hits.len(), 1);
    assert_eq!(default_hits[0].document_id, "doc-public");

    let opt_in_hits = engine
        .search_fts5(&SearchQuery {
            text: "TopSecretParolaGizliBilgi".to_owned(),
            folder_id: None,
            include_locked: true,
            limit: 50,
        })
        .expect("opt-in search");
    assert_eq!(opt_in_hits.len(), 2);

    // Privacy guard 3: locking a previously indexed note purges its plaintext from ocr_fts5.
    engine
        .set_locked("doc-public", true, Some("vault-key-2"))
        .expect("lock public doc");
    let after_lock = engine
        .search_fts5(&SearchQuery {
            text: "TopSecretParolaGizliBilgi".to_owned(),
            folder_id: None,
            include_locked: true,
            limit: 50,
        })
        .expect("search after locking public doc");
    assert!(
        after_lock.iter().all(|h| h.document_id != "doc-public"),
        "locking a document must purge pre-existing ocr_fts5 rows"
    );
}

fn assert_secondary_ui_prefs_roundtrip(engine: &StorageEngine) {
    let toolbar = ToolbarLayoutConfig {
        schema_version: 1,
        style: "topSticky".to_owned(),
        pen_case_dock_edge: "leading".to_owned(),
        pen_case_collapsed: true,
        floating_quick_extension_expanded: false,
        leading_tool_ids: vec!["back".to_owned(), "undo".to_owned()],
        trailing_tool_ids: vec!["appearance".to_owned(), "share".to_owned()],
        hidden_tool_ids: vec!["laser".to_owned()],
        sidebar_edge: "trailing".to_owned(),
        sidebar_width_pt: 340.0,
        sidebar_presentation: "sheet".to_owned(),
        reading_focus_mode: true,
    };
    ui_prefs_repo::save_toolbar_layout(engine.conn(), &toolbar).expect("save toolbar");
    assert_eq!(
        ui_prefs_repo::get_toolbar_layout(engine.conn()).expect("get toolbar"),
        toolbar
    );
    assert!(engine
        .get_ui_preference_json(PREF_KEY_TOOLBAR_LAYOUT)
        .expect("raw toolbar json")
        .is_some());

    let eraser = EraserPreferences {
        schema_version: 1,
        mode: "precision".to_owned(),
        radius_pt: 24.5,
        auto_deselect_after_use: true,
        erase_highlighter_only: true,
        erase_masking_tapes: true,
        hold_to_erase_enabled: true,
        hold_to_erase_sensitivity: 72,
        scribble_to_erase_enabled: true,
        pencil_double_tap_action: "switchLastTool".to_owned(),
        pencil_squeeze_action: "undo".to_owned(),
    };
    ui_prefs_repo::save_eraser_prefs(engine.conn(), &eraser).expect("save eraser");
    assert_eq!(
        ui_prefs_repo::get_eraser_prefs(engine.conn()).expect("get eraser"),
        eraser
    );
    assert!(engine
        .get_ui_preference_json(PREF_KEY_ERASER_PREFS)
        .expect("raw eraser")
        .is_some());

    let lasso = LassoFilterMask {
        selection_geometry: 1,
        include_handwriting: true,
        include_highlighter: false,
        include_images: true,
        include_text_boxes: false,
        include_masking_tapes: true,
    };
    ui_prefs_repo::save_lasso_filter(engine.conn(), &lasso).expect("save lasso");
    assert_eq!(
        ui_prefs_repo::get_lasso_filter(engine.conn()).expect("get lasso"),
        lasso
    );
    assert!(engine
        .get_ui_preference_json(PREF_KEY_LASSO_FILTER)
        .expect("raw lasso")
        .is_some());

    let appearance = AppearanceEyeCareConfig {
        schema_version: 1,
        color_scheme: "dark".to_owned(),
        accent_theme_id: "deepIndigo".to_owned(),
        alternate_app_icon_name: Some("InkForgeMidnight".to_owned()),
        smart_dark_paper_enabled: true,
        paper_warmth: 0.85,
        export_with_original_light_paper: true,
        all_masking_tapes_hidden: true,
    };
    ui_prefs_repo::save_appearance_eye_care(engine.conn(), &appearance).expect("save appearance");
    assert_eq!(
        ui_prefs_repo::get_appearance_eye_care(engine.conn()).expect("get appearance"),
        appearance
    );
    assert!(engine
        .get_ui_preference_json(PREF_KEY_APPEARANCE_EYE_CARE)
        .expect("raw appearance")
        .is_some());
}

#[test]
fn test_ui_prefs_pen_case_and_min_one_pen_guard() {
    let engine = StorageEngine::open_in_memory().expect("open in-memory");

    // Verify seeded defaults exist on first boot.
    let seeded_case = engine.get_pen_case().expect("read seeded pen case");
    assert!(seeded_case.slots.len() >= 5);
    assert_eq!(seeded_case.max_slots, 16);

    // Save custom multi-slot PenCaseConfig and verify bit-for-bit round-trip.
    let mut custom_case = seeded_case.clone();
    custom_case.global_stability = 8;
    custom_case.slots[0].display_name = Some("0.35mm Derin Mürekkep".to_owned());
    custom_case.slots[0].quick_thickness_presets_pt = [0.5, 1.25, 2.75];
    custom_case.slots[0].rgba_packed = pack_premul_rgba8(15, 23, 42, 255);
    custom_case.slots[0].tip_sharpness = -35;
    engine
        .save_pen_case(&custom_case)
        .expect("save valid custom pen case");
    assert_eq!(engine.get_pen_case().expect("read back"), custom_case);

    // Round-trip ToolbarLayoutConfig, EraserPreferences, LassoFilterMask, AppearanceEyeCareConfig.
    assert_secondary_ui_prefs_roundtrip(&engine);

    // Guard 1: 0 slots rejected deterministically.
    let zero_slots = CustomPenCaseConfig {
        slots: Vec::new(),
        ..custom_case.clone()
    };
    assert!(matches!(
        engine.save_pen_case(&zero_slots),
        Err(StorageError::InvalidArgument(_))
    ));

    // Guard 2: utility-only slots (eraser + lasso, 0 writing pens) rejected deterministically.
    let non_writing_only_slots: Vec<_> = custom_case
        .slots
        .iter()
        .filter(|s| s.tool_kind == "eraser" || s.tool_kind == "lasso")
        .cloned()
        .collect();
    let utility_only_case = CustomPenCaseConfig {
        active_slot_id: non_writing_only_slots[0].slot_id.clone(),
        previous_writing_slot_id: None,
        slots: non_writing_only_slots,
        ..custom_case.clone()
    };
    assert!(matches!(
        engine.save_pen_case(&utility_only_case),
        Err(StorageError::InvalidArgument(_))
    ));

    // Guard 3: > MAX_PEN_SLOTS (17) rejected deterministically.
    let mut too_many = custom_case.clone();
    too_many.slots.clear();
    for i in 0..=MAX_PEN_SLOTS {
        let mut slot = custom_case.slots[0].clone();
        slot.slot_id = format!("slot-{i}");
        too_many.slots.push(slot);
    }
    too_many.active_slot_id = "slot-0".to_owned();
    too_many.previous_writing_slot_id = Some("slot-0".to_owned());
    assert!(matches!(
        engine.save_pen_case(&too_many),
        Err(StorageError::InvalidArgument(_))
    ));

    // Guard 4: unknown pref key or schema_version == 0 rejected.
    assert!(matches!(
        engine.set_ui_preference_json("unknown_key", 1, "{}"),
        Err(StorageError::InvalidArgument(_))
    ));
    let valid_case_json = serde_json::to_string(&custom_case).expect("serialize");
    assert!(matches!(
        engine.set_ui_preference_json(PREF_KEY_PEN_CASE, 0, &valid_case_json),
        Err(StorageError::InvalidArgument(_))
    ));
}

#[test]
fn test_tool_palette_isolation_and_json_roundtrip() {
    let engine = StorageEngine::open_in_memory().expect("open in-memory");

    let custom_fountain = NamedColorPalette {
        palette_id: "user-fountain-deep".to_owned(),
        name: "Derin Gece Mürekkepleri".to_owned(),
        is_builtin: false,
        swatches_rgba_packed: vec![
            pack_premul_rgba8(10, 15, 30, 255),
            pack_premul_rgba8(30, 58, 138, 255),
            pack_premul_rgba8(88, 28, 135, 255),
        ],
    };
    let custom_highlighter = NamedColorPalette {
        palette_id: "user-highlighter-neon".to_owned(),
        name: "Yumuşak Neon Fosforlu".to_owned(),
        is_builtin: false,
        swatches_rgba_packed: vec![
            pack_premul_rgba8(253, 224, 71, 128),
            pack_premul_rgba8(134, 239, 172, 128),
            pack_premul_rgba8(147, 197, 253, 128),
        ],
    };

    // Import both custom palettes via JSON.
    let fountain_json = serde_json::to_string(&custom_fountain).expect("serialize fountain");
    let highlighter_json =
        serde_json::to_string(&custom_highlighter).expect("serialize highlighter");
    assert_eq!(
        engine
            .import_palette_json(&fountain_json)
            .expect("import fountain"),
        custom_fountain.palette_id
    );
    assert_eq!(
        engine
            .import_palette_json(&highlighter_json)
            .expect("import highlighter"),
        custom_highlighter.palette_id
    );

    // Assign fountain's palette and verify highlighter retains its own isolated default.
    let after_fountain = engine
        .set_active_palette_for_tool("fountain", &custom_fountain.palette_id)
        .expect("assign fountain palette");
    assert_eq!(
        after_fountain
            .active_palette_by_tool
            .get("fountain")
            .map(String::as_str),
        Some("user-fountain-deep")
    );
    assert_eq!(
        after_fountain
            .active_palette_by_tool
            .get("highlighter")
            .map(String::as_str),
        Some("builtin-pastel-highlighter")
    );

    // Assign highlighter's palette and verify fountain is completely unaffected.
    let after_highlighter = engine
        .set_active_palette_for_tool("highlighter", &custom_highlighter.palette_id)
        .expect("assign highlighter palette");
    assert_eq!(
        after_highlighter
            .active_palette_by_tool
            .get("fountain")
            .map(String::as_str),
        Some("user-fountain-deep")
    );
    assert_eq!(
        after_highlighter
            .active_palette_by_tool
            .get("highlighter")
            .map(String::as_str),
        Some("user-highlighter-neon")
    );

    // Verify 100% lossless JSON export -> re-import round-trip.
    let exported_json = engine
        .export_palette_json(&custom_fountain.palette_id)
        .expect("export fountain palette");
    let decoded: NamedColorPalette =
        serde_json::from_str(&exported_json).expect("decode exported palette");
    assert_eq!(decoded, custom_fountain);

    // Verify > MAX_PALETTE_SWATCHES (51) is rejected.
    let oversized = NamedColorPalette {
        palette_id: "user-oversized".to_owned(),
        name: "Too Many Swatches".to_owned(),
        is_builtin: false,
        swatches_rgba_packed: vec![0xFF00_0000; MAX_PALETTE_SWATCHES + 1],
    };
    let oversized_json = serde_json::to_string(&oversized).expect("serialize oversized");
    assert!(matches!(
        engine.import_palette_json(&oversized_json),
        Err(StorageError::InvalidArgument(_))
    ));
}

#[test]
fn test_sqlite_wal_concurrent_read_write() {
    let temp = TempTestDir::new("wal_concurrency");
    let db_path = temp.path().join("meta.sqlite");

    // Initialize WAL database and seed baseline document.
    {
        let mut engine = StorageEngine::open(&db_path).expect("open file-backed WAL DB");
        let journal_mode: String = engine
            .conn()
            .query_row("PRAGMA journal_mode;", [], |row| row.get(0))
            .expect("query journal_mode");
        assert_eq!(journal_mode.to_ascii_lowercase(), "wal");

        engine
            .create_document(&NewDocument::new(
                "doc-seed",
                None,
                "Seed Note",
                "doc-seed.lnote",
            ))
            .expect("seed doc");
    }

    let barrier = Arc::new(Barrier::new(5)); // 1 writer + 4 readers
    let writes_per_writer = 100_usize;
    let reads_per_reader = 100_usize; // Total = 100 writes + 400 reads = 500 concurrent ops

    let writer_path = db_path.clone();
    let writer_barrier = Arc::clone(&barrier);
    let writer_handle = thread::spawn(move || {
        let mut engine = StorageEngine::open(&writer_path).expect("writer open WAL DB");
        writer_barrier.wait();
        for i in 0..writes_per_writer {
            let doc_id = format!("doc-concurrent-{i:03}");
            let path = format!("{doc_id}.lnote");
            engine
                .create_document(&NewDocument::new(
                    doc_id,
                    None,
                    format!("Concurrent Note {i}"),
                    path,
                ))
                .expect("writer insert must not hit SQLITE_BUSY");
        }
    });

    let mut reader_handles = Vec::with_capacity(4);
    for reader_idx in 0..4_usize {
        let reader_path = db_path.clone();
        let reader_barrier = Arc::clone(&barrier);
        reader_handles.push(thread::spawn(move || {
            let conn =
                MetaDatabase::open_reader_for_path(&reader_path).expect("open WAL reader conn");
            reader_barrier.wait();
            let mut last_count = 0_usize;
            for _ in 0..reads_per_reader {
                let docs = ink_storage::doc_repo::list_documents(
                    &conn,
                    None,
                    SortBy::ModifiedDesc,
                    false,
                    false,
                    None,
                )
                .unwrap_or_else(|err| {
                    panic!("reader {reader_idx} failed (possible SQLITE_BUSY): {err}")
                });
                assert!(
                    docs.len() >= last_count,
                    "monotonic WAL snapshot expected: {} < {}",
                    docs.len(),
                    last_count
                );
                last_count = docs.len();
            }
        }));
    }

    writer_handle.join().expect("writer thread joined cleanly");
    for handle in reader_handles {
        handle.join().expect("reader thread joined cleanly");
    }

    // Verify all 101 documents (1 seed + 100 concurrent) persisted consistently.
    let engine = StorageEngine::open(&db_path).expect("re-open DB for consistency check");
    let all_docs = engine
        .list_documents(None, SortBy::TitleAsc, false, false, None)
        .expect("list final docs");
    assert_eq!(all_docs.len(), writes_per_writer + 1);
}

#[test]
fn test_trash_30_day_purge_and_restore() {
    let mut engine = StorageEngine::open_in_memory().expect("open in-memory");
    let t0 = 1_700_000_000_000_i64;

    engine
        .create_folder(&NewFolder::new("f-old", None, "Eski Klasör"))
        .expect("create old folder");
    engine
        .create_document(&NewDocument::new(
            "doc-expired",
            Some("f-old".to_owned()),
            "Süresi Dolmuş Not",
            "doc-expired.lnote",
        ))
        .expect("create expired doc");
    engine
        .create_document(&NewDocument::new(
            "doc-recent",
            None,
            "Yeni Silinmiş Not",
            "doc-recent.lnote",
        ))
        .expect("create recent doc");

    engine
        .soft_delete_folder("f-old", t0)
        .expect("soft delete old folder");
    engine
        .soft_delete_document("doc-recent", t0 + TRASH_RETENTION_MS - 1_000)
        .expect("soft delete recent doc");

    let trashed = engine.list_trashed_documents().expect("list trashed");
    assert_eq!(trashed.len(), 2);

    // Purge at t0 + TRASH_RETENTION_MS + 1: doc-expired and f-old expire, doc-recent stays.
    let report = engine
        .purge_expired_trash(t0 + TRASH_RETENTION_MS + 1)
        .expect("purge expired");
    assert_eq!(report.purged_documents, 1);
    assert_eq!(report.purged_folders, 1);
    assert!(engine.get_document("doc-expired").expect("gone").is_none());
    assert!(engine.get_folder("f-old").expect("folder gone").is_none());
    assert!(engine
        .get_document("doc-recent")
        .expect("recent remains")
        .is_some());

    // Restore doc-recent and confirm it re-appears in active listings.
    engine
        .restore_document("doc-recent", t0 + TRASH_RETENTION_MS + 10)
        .expect("restore recent");
    assert_eq!(
        engine.list_trashed_documents().expect("empty trash").len(),
        0
    );
    let active = engine
        .list_documents(None, SortBy::ModifiedDesc, false, false, None)
        .expect("list active");
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, "doc-recent");
}

#[test]
fn test_sync_state_crud_and_conflict_marking() {
    let mut engine = StorageEngine::open_in_memory().expect("open in-memory");
    engine
        .create_document(&NewDocument::new(
            "doc-sync",
            None,
            "Bulut Notu",
            "doc-sync.lnote",
        ))
        .expect("create doc");

    let state = SyncStateRow {
        document_id: "doc-sync".to_owned(),
        provider: "cloudkit".to_owned(),
        remote_id: Some("CKRecord-123".to_owned()),
        remote_etag: Some("etag-v1".to_owned()),
        last_synced_hlc: Some("1700000000000:1:42".to_owned()),
        pending_chunks: vec!["a1b2c3".to_owned(), "d4e5f6".to_owned()],
        conflict_status: SYNC_STATUS_CLEAN,
        last_error: None,
        updated_at_ms: 1_700_000_000_000,
    };
    engine.upsert_sync_state(&state).expect("upsert sync state");

    let fetched = engine
        .get_sync_state("doc-sync")
        .expect("get sync state")
        .expect("row exists");
    assert_eq!(fetched, state);

    let pending = engine.list_pending_sync_states().expect("list pending");
    assert_eq!(pending.len(), 1);

    engine
        .mark_sync_conflict("doc-sync", Some("etag-v2"), "ETag mismatch on remote")
        .expect("mark conflict");
    let conflicted = engine
        .get_sync_state("doc-sync")
        .expect("get conflicted")
        .expect("row exists");
    assert_eq!(conflicted.conflict_status, SYNC_STATUS_CONFLICT);
    assert_eq!(conflicted.remote_etag.as_deref(), Some("etag-v2"));
    assert_eq!(
        conflicted.last_error.as_deref(),
        Some("ETag mismatch on remote")
    );
}

fn assert_pages_and_bookmarks_flow(engine: &mut StorageEngine, doc_id: &str) {
    let r1 = LexoRank::between(None, None).expect("r1");
    let r2 = LexoRank::between(Some(r1.as_str()), None).expect("r2");
    for (pid, rank) in [("p-1", r1), ("p-2", r2)] {
        engine
            .upsert_page(&PageRow {
                id: pid.to_owned(),
                document_id: doc_id.to_owned(),
                order_key: rank.into_string(),
                width_pt: f64::from(ISO_A4_PT.width_pt),
                height_pt: f64::from(ISO_A4_PT.height_pt),
                rotation_deg: 0,
                template_json: Some("{\"kind\":\"grid\"}".to_owned()),
                pdf_hash: None,
                pdf_page_index: None,
                stroke_count: 12,
                ocr_dirty: true,
                updated_at_ms: 1_700_000_000_000,
            })
            .expect("upsert page");
    }

    let dirty = engine.list_ocr_dirty_pages(10).expect("dirty pages");
    assert_eq!(dirty.len(), 2);
    engine.mark_ocr_clean("p-1").expect("mark clean");
    assert_eq!(
        engine.list_ocr_dirty_pages(10).expect("dirty after").len(),
        1
    );

    let pages_before = engine.list_pages(doc_id).expect("list pages");
    assert_eq!(pages_before[0].id, "p-1");
    engine
        .reorder_page("p-2", None, Some(&pages_before[0].order_key))
        .expect("move p-2 before p-1");
    let pages_after = engine.list_pages(doc_id).expect("list pages after");
    assert_eq!(pages_after[0].id, "p-2");

    engine
        .add_bookmark(&BookmarkRow {
            id: "bm-1".to_owned(),
            document_id: doc_id.to_owned(),
            page_id: "p-1".to_owned(),
            title: "Mitoz Evreleri".to_owned(),
            color_hex: "#F59E0B".to_owned(),
            icon_name: "bookmark.fill".to_owned(),
            rel_x: 0.1,
            rel_y: 0.2,
            rel_w: 0.5,
            rel_h: 0.3,
            created_at_ms: 1_700_000_000_000,
        })
        .expect("add bookmark");
    assert_eq!(engine.list_bookmarks(doc_id).expect("list bm").len(), 1);
    assert!(engine.delete_bookmark("bm-1").expect("delete bm"));
}

#[test]
fn test_storage_engine_facade_end_to_end() {
    let mut engine = StorageEngine::open_in_memory().expect("open in-memory");

    // Folders + reorder
    let f1 = engine
        .create_folder(&NewFolder::new("f-1", None, "Biyoloji"))
        .expect("f1");
    let f2 = engine
        .create_folder(&NewFolder::new("f-2", None, "Kimya"))
        .expect("f2");
    let moved_key = engine
        .reorder_folder(&f2.id, None, Some(&f1.order_key))
        .expect("move f2 before f1");
    assert!(moved_key < f1.order_key);
    let folders = engine.list_folders(None, false).expect("list root folders");
    assert_eq!(folders[0].id, "f-2");
    assert_eq!(folders[1].id, "f-1");

    // Documents + stamps + favorites + tags + batch move + reorder
    let d1 = engine
        .create_document(&NewDocument::new(
            "d-1",
            Some("f-1".to_owned()),
            "Hücre Bölünmesi",
            "d-1.lnote",
        ))
        .expect("d1");
    let d2 = engine
        .create_document(&NewDocument::new(
            "d-2",
            Some("f-1".to_owned()),
            "Enzim Kinetiği",
            "d-2.lnote",
        ))
        .expect("d2");

    engine
        .update_file_stamp(
            &d1.id,
            FileStamp {
                mtime_ms: 1_700_000_005_000,
                size: 16_384,
                file_id: 98_765,
            },
        )
        .expect("update stamp");
    engine.set_favorite(&d1.id, true).expect("favorite d1");
    engine
        .add_tag_to_document(&d1.id, "tag-exam", "Sınav", "#EF4444")
        .expect("add tag");
    assert_eq!(engine.list_tags().expect("list tags").len(), 1);

    let favs = engine
        .list_documents(None, SortBy::TitleAsc, false, true, Some("sınav"))
        .expect("list favs by tag");
    assert_eq!(favs.len(), 1);
    assert_eq!(favs[0].id, "d-1");

    let d2_key = engine
        .reorder_document(&d2.id, None, Some(&d1.order_key))
        .expect("reorder d2 before d1");
    assert!(d2_key < d1.order_key);

    let moved_count = engine
        .move_documents_batch(&[d1.id.clone(), d2.id.clone()], Some("f-2"))
        .expect("batch move");
    assert_eq!(moved_count, 2);

    assert_pages_and_bookmarks_flow(&mut engine, &d1.id);
}

#[test]
fn test_restore_folder_restores_subtree_and_documents() {
    let mut engine = StorageEngine::open_in_memory().expect("open in-memory");
    let t_trash = 1_700_000_000_000_i64;
    let t_restore = 1_700_000_010_000_i64;

    engine
        .create_folder(&NewFolder::new("f-root", None, "Kök Klasör"))
        .expect("create root folder");
    engine
        .create_folder(&NewFolder::new(
            "f-child",
            Some("f-root".to_owned()),
            "Alt Klasör",
        ))
        .expect("create child folder");
    engine
        .create_folder(&NewFolder::new(
            "f-grandchild",
            Some("f-child".to_owned()),
            "Torun Klasör",
        ))
        .expect("create grandchild folder");
    engine
        .create_folder(&NewFolder::new("f-other", None, "Diğer Klasör"))
        .expect("create unrelated folder");

    engine
        .create_document(&NewDocument::new(
            "doc-root-folder",
            Some("f-root".to_owned()),
            "Kök Klasör Notu",
            "doc-root-folder.lnote",
        ))
        .expect("create root folder doc");
    engine
        .create_document(&NewDocument::new(
            "doc-child-folder",
            Some("f-child".to_owned()),
            "Alt Klasör Notu",
            "doc-child-folder.lnote",
        ))
        .expect("create child folder doc");
    engine
        .create_document(&NewDocument::new(
            "doc-grandchild-folder",
            Some("f-grandchild".to_owned()),
            "Torun Klasör Notu",
            "doc-grandchild-folder.lnote",
        ))
        .expect("create grandchild folder doc");
    engine
        .create_document(&NewDocument::new(
            "doc-other",
            Some("f-other".to_owned()),
            "Diğer Not",
            "doc-other.lnote",
        ))
        .expect("create unrelated doc");

    engine
        .soft_delete_folder("f-root", t_trash)
        .expect("soft delete root subtree");
    engine
        .soft_delete_folder("f-other", t_trash)
        .expect("soft delete unrelated subtree");

    engine
        .restore_folder("f-root", t_restore)
        .expect("restore root subtree");

    for fid in ["f-root", "f-child", "f-grandchild"] {
        let folder = engine
            .get_folder(fid)
            .expect("get folder")
            .expect("folder exists");
        assert_eq!(folder.trashed_at_ms, None, "folder {fid} must be active");
        assert_eq!(folder.updated_at_ms, t_restore);
    }

    for (did, expected_folder) in [
        ("doc-root-folder", "f-root"),
        ("doc-child-folder", "f-child"),
        ("doc-grandchild-folder", "f-grandchild"),
    ] {
        let doc = engine
            .get_document(did)
            .expect("get doc")
            .expect("doc exists");
        assert_eq!(doc.trashed_at_ms, None, "doc {did} must be active");
        assert_eq!(doc.folder_id.as_deref(), Some(expected_folder));
        assert_eq!(doc.updated_at_ms, t_restore);
    }

    let other_folder = engine
        .get_folder("f-other")
        .expect("get other folder")
        .expect("other folder exists");
    assert_eq!(other_folder.trashed_at_ms, Some(t_trash));
    let other_doc = engine
        .get_document("doc-other")
        .expect("get other doc")
        .expect("other doc exists");
    assert_eq!(other_doc.trashed_at_ms, Some(t_trash));
}

#[test]
fn test_restore_document_moves_to_root_only_when_folder_trashed() {
    let mut engine = StorageEngine::open_in_memory().expect("open in-memory");
    let t_trash = 1_700_000_000_000_i64;
    let t_restore = 1_700_000_020_000_i64;

    engine
        .create_folder(&NewFolder::new("f-trashed", None, "Çöpteki Klasör"))
        .expect("create trashed folder");
    engine
        .create_folder(&NewFolder::new("f-active", None, "Etkin Klasör"))
        .expect("create active folder");

    engine
        .create_document(&NewDocument::new(
            "doc-in-trashed-folder",
            Some("f-trashed".to_owned()),
            "Çöp Klasördeki Not",
            "doc-in-trashed-folder.lnote",
        ))
        .expect("create doc in trashed folder");
    engine
        .create_document(&NewDocument::new(
            "doc-in-active-folder",
            Some("f-active".to_owned()),
            "Etkin Klasördeki Not",
            "doc-in-active-folder.lnote",
        ))
        .expect("create doc in active folder");
    engine
        .create_document(&NewDocument::new(
            "doc-in-root",
            None,
            "Kökteki Not",
            "doc-in-root.lnote",
        ))
        .expect("create root doc");

    engine
        .soft_delete_folder("f-trashed", t_trash)
        .expect("soft delete f-trashed");
    engine
        .soft_delete_document("doc-in-active-folder", t_trash)
        .expect("soft delete doc in active folder");
    engine
        .soft_delete_document("doc-in-root", t_trash)
        .expect("soft delete root doc");

    // 1. Document in a still-trashed folder moves to root; folder stays trashed.
    engine
        .restore_document("doc-in-trashed-folder", t_restore)
        .expect("restore doc from trashed folder");
    let doc_from_trashed = engine
        .get_document("doc-in-trashed-folder")
        .expect("get doc from trashed folder")
        .expect("doc exists");
    assert_eq!(doc_from_trashed.trashed_at_ms, None);
    assert_eq!(doc_from_trashed.folder_id, None);
    assert_eq!(doc_from_trashed.updated_at_ms, t_restore);
    let trashed_folder = engine
        .get_folder("f-trashed")
        .expect("get trashed folder")
        .expect("folder exists");
    assert_eq!(trashed_folder.trashed_at_ms, Some(t_trash));

    // 2. Document in an active folder keeps its folder_id.
    engine
        .restore_document("doc-in-active-folder", t_restore + 1)
        .expect("restore doc in active folder");
    let doc_in_active = engine
        .get_document("doc-in-active-folder")
        .expect("get doc in active folder")
        .expect("doc exists");
    assert_eq!(doc_in_active.trashed_at_ms, None);
    assert_eq!(doc_in_active.folder_id.as_deref(), Some("f-active"));
    assert_eq!(doc_in_active.updated_at_ms, t_restore + 1);

    // 3. Root document stays in root.
    engine
        .restore_document("doc-in-root", t_restore + 2)
        .expect("restore root doc");
    let root_doc = engine
        .get_document("doc-in-root")
        .expect("get root doc")
        .expect("doc exists");
    assert_eq!(root_doc.trashed_at_ms, None);
    assert_eq!(root_doc.folder_id, None);
    assert_eq!(root_doc.updated_at_ms, t_restore + 2);
}

#[test]
fn restored_folder_leaves_a_parent_that_stays_in_the_trash() {
    let mut engine = StorageEngine::open_in_memory().unwrap();
    engine
        .create_folder(&NewFolder::new("f-root", None, "Root"))
        .unwrap();
    engine
        .create_folder(&NewFolder::new("f-child", Some("f-root".into()), "Child"))
        .unwrap();
    engine.soft_delete_folder("f-root", 1).unwrap();
    engine.restore_folder("f-child", 2).unwrap();

    let child = engine.get_folder("f-child").unwrap().unwrap();
    assert_eq!((child.trashed_at_ms, child.parent_id), (None, None));
    let root = engine.get_folder("f-root").unwrap().unwrap();
    assert_eq!(root.trashed_at_ms, Some(1));
}
