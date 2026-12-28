//! Integration and property-based tests for `T-026` Rust arena-backed 13-command Undo/Redo
//! engine (`docs/specs/05_document_format_storage_and_undo.md` §5).

use std::collections::BTreeMap;

use ink_contracts::{decode_brush_blob, encode_brush_blob, BrushConfigC, BRUSH_BLOB_V1_LEN};
use ink_doc::chunk_store;
use ink_doc::{
    decode_strokes_inkb, encode_strokes_inkb, load_page_snapshot, store_page_snapshot, Affine2D,
    BaseNoteMeta, BrushKind, DocumentKind, HlcTimestamp, InMemoryDocument, InMemoryLayer,
    InMemoryPage, InMemoryStroke, LayerRecord, LnotePackager, OpId, PageRecord, PayloadArena,
    StrokePoint, StrokeRecord, TransactionLabel, UndoCommand, UndoEngine,
    DEFAULT_UNDO_BUDGET_BYTES, SINGLE_TX_HARD_CAP_BYTES,
};
use proptest::prelude::*;
use tempfile::TempDir;

// ---------------------------------------------------------------------------
// Deterministic test fixtures
// ---------------------------------------------------------------------------

struct SeqGen {
    wall_ms: u64,
    seq: u64,
    id_counter: u64,
}

impl SeqGen {
    fn new() -> Self {
        Self {
            wall_ms: 1_765_000_000_000,
            seq: 0,
            id_counter: 0,
        }
    }

    fn next_hlc(&mut self, step_ms: u64) -> HlcTimestamp {
        self.wall_ms = self.wall_ms.saturating_add(step_ms);
        HlcTimestamp {
            wall_ms: self.wall_ms,
            logical: 0,
            replica_id: 77,
        }
    }

    fn next_op(&mut self, hlc: HlcTimestamp) -> OpId {
        self.seq = self.seq.saturating_add(1);
        OpId {
            timestamp: hlc,
            actor_id: 11,
            seq: self.seq,
        }
    }

    fn next_id(&mut self, prefix: &str) -> String {
        self.id_counter = self.id_counter.saturating_add(1);
        format!("{prefix}-{:06}", self.id_counter)
    }
}

fn make_layer_record(id: &str, name: &str, opacity: f32) -> LayerRecord {
    LayerRecord {
        id: id.to_string(),
        name: name.to_string(),
        visible: true,
        locked: false,
        opacity,
        stroke_chunk: None,
        stroke_count: 0,
    }
}

fn make_page(page_id: &str, order_key: &str, layer_ids: &[&str]) -> InMemoryPage {
    let layers: Vec<InMemoryLayer> = layer_ids
        .iter()
        .enumerate()
        .map(|(i, lid)| {
            InMemoryLayer::new(make_layer_record(
                lid,
                &format!("Layer {i}"),
                if i == 0 { 1.0 } else { 0.85 },
            ))
        })
        .collect();
    let meta = PageRecord {
        id: page_id.to_string(),
        width_pt: 595.0,
        height_pt: 842.0,
        rotation_deg: 0,
        template_override: None,
        pdf_pointer: None,
        expand_margins_pt: [0.0, 0.0, 0.0, 0.0],
        layers: Vec::new(),
        attachment_chunk: None,
        stroke_count_before_saving: 0,
        ocr_dirty: false,
        edited_at_ms: 1_765_000_000_000,
    };
    let mut page = InMemoryPage {
        page_id: page_id.to_string(),
        order_key: order_key.to_string(),
        meta,
        layers,
        attachments: BTreeMap::new(),
    };
    page.sync_metadata();
    page
}

fn make_stroke(stroke_id: &str, seed: u64, point_count: usize) -> InMemoryStroke {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(1);
    let mut next_u32 = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state & 0xFFFF_FFFF) as u32
    };

    let mut id_bytes = [0u8; 16];
    for chunk in id_bytes.as_chunks_mut::<4>().0 {
        *chunk = next_u32().to_le_bytes();
    }

    let mut points = Vec::with_capacity(point_count);
    let base_x = ((seed % 400) as f32) + 25.125;
    let base_y = (((seed / 7) % 600) as f32) + 40.375;
    for i in 0..point_count {
        let jitter_x = ((next_u32() % 1000) as f32) * 0.013_7;
        let jitter_y = ((next_u32() % 1000) as f32) * 0.017_3;
        points.push(StrokePoint {
            x: base_x + (i as f32) * 2.125 + jitter_x,
            y: base_y + (i as f32) * 1.375 - jitter_y,
            width: 1.5 + ((i % 5) as f32) * 0.35,
            force: 0.25 + ((i % 7) as f32) * 0.1,
            tilt_packed: 0x0012_3456 ^ (i as u32),
            dt_micros: 4_167,
        });
    }

    let brush = match seed % 4 {
        0 => BrushKind::Fountain,
        1 => BrushKind::Ballpoint,
        2 => BrushKind::Pencil,
        _ => BrushKind::Highlighter,
    };
    let point_opacities = (brush == BrushKind::Pencil).then(|| {
        (0..point_count)
            .map(|i| 180u8.wrapping_add((i % 60) as u8))
            .collect()
    });

    let color_rgba8 = 0xFF00_0000 | (next_u32() & 0x00FF_FFFF);
    let base_width_pt = 2.25 + ((seed % 5) as f32) * 0.5;
    let brush_blob = Some(make_test_brush_blob(
        brush,
        color_rgba8,
        base_width_pt,
        seed,
    ));

    InMemoryStroke {
        stroke_id: stroke_id.to_string(),
        record: StrokeRecord {
            id: id_bytes,
            brush,
            color_rgba8,
            base_width_pt,
            created_at_ms: 1_765_000_000_000 + seed.cast_signed(),
            author_replica: 77,
            shape_flags: (seed % 4) as u8,
            brush_blob,
            points,
            point_opacities,
        },
    }
}

fn make_test_brush_blob(
    brush: BrushKind,
    color_rgba8: u32,
    base_width_pt: f32,
    seed: u64,
) -> [u8; BRUSH_BLOB_V1_LEN] {
    let cfg = BrushConfigC {
        brush_kind: brush as u8,
        width_source: (seed % 5) as u8,
        nib_rule: (seed % 3) as u8,
        rotation_mode: (seed % 5) as u8,
        base_width: base_width_pt,
        min_width_mul: 0.35,
        max_width_mul: 1.75,
        nib_angle_rad: std::f32::consts::FRAC_PI_6,
        nib_thin: 0.25,
        streamline: 0.45,
        opacity: 0.9,
        rgba_packed: color_rgba8,
        stamp_spacing: 0.2,
        flags: (seed as u32) & 0x00FF,
        reserved: 0,
    };
    encode_brush_blob(&cfg)
}

fn make_incompressible_stroke(stroke_id: &str, seed: u64, point_count: usize) -> InMemoryStroke {
    let mut state = seed
        .wrapping_mul(0xD1B5_4A32_D192_ED03)
        .wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut next_u32 = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state & 0xFFFF_FFFF) as u32
    };

    let mut id_bytes = [0u8; 16];
    for chunk in id_bytes.as_chunks_mut::<4>().0 {
        *chunk = next_u32().to_le_bytes();
    }

    let mut points = Vec::with_capacity(point_count);
    for _ in 0..point_count {
        // Finite high-entropy floats so Zstd cannot trivially collapse points to a few bytes.
        let x = (next_u32() as f32) * 1e-6;
        let y = (next_u32() as f32) * 1e-6;
        let width = 0.5 + ((next_u32() % 10_000) as f32) * 0.001;
        let force = ((next_u32() % 100_000) as f32) * 1e-5;
        points.push(StrokePoint {
            x,
            y,
            width,
            force,
            tilt_packed: next_u32(),
            dt_micros: next_u32() % 20_000,
        });
    }

    let color_rgba8 = 0xFF00_0000 | (next_u32() & 0x00FF_FFFF);
    let base_width_pt = 2.5;
    InMemoryStroke {
        stroke_id: stroke_id.to_string(),
        record: StrokeRecord {
            id: id_bytes,
            brush: BrushKind::Fountain,
            color_rgba8,
            base_width_pt,
            created_at_ms: 1_765_000_000_000 + seed.cast_signed(),
            author_replica: 77,
            shape_flags: 0,
            brush_blob: Some(make_test_brush_blob(
                BrushKind::Fountain,
                color_rgba8,
                base_width_pt,
                seed,
            )),
            points,
            point_opacities: None,
        },
    }
}

#[test]
fn page_template_undo_restores_absence_and_default_in_one_step() {
    let mut seq = SeqGen::new();
    let mut engine = UndoEngine::default();
    let mut doc = starter_doc();
    doc.pages[1].meta.template_override = Some(serde_json::json!({"id":"grid"}));
    let original = doc.clone();
    let hlc = seq.next_hlc(1);
    engine
        .begin_transaction(hlc, TransactionLabel::PageEdit)
        .unwrap();
    for (i, page) in doc.pages.iter_mut().enumerate() {
        engine
            .push_command(UndoCommand::SetPageTemplate {
                op_id: seq.next_op(hlc),
                page_id: page.page_id.clone(),
                before: page.meta.template_override.take(),
                after: None,
                default_change: (i == 0).then(|| {
                    (
                        doc.default_template.clone(),
                        serde_json::json!({"id":"blank"}),
                    )
                }),
            })
            .unwrap();
    }
    doc.default_template = serde_json::json!({"id":"blank"});
    let changed = doc.clone();
    engine.commit_transaction().unwrap();
    assert_eq!(
        engine.undo(&mut doc).unwrap().unwrap().affected_pages.len(),
        2
    );
    assert_eq!(doc, original);
    engine.redo(&mut doc).unwrap();
    assert_eq!(doc, changed);
}

fn starter_doc() -> InMemoryDocument {
    let mut doc = InMemoryDocument::default();
    doc.pages
        .push(make_page("page-0", "m000", &["layer-0", "layer-1"]));
    doc.pages.push(make_page("page-1", "m100", &["layer-a"]));
    doc.sort_pages();
    doc
}

// ---------------------------------------------------------------------------
// 1. Spec 05 §5: prop_all_13_commands_model_equivalence (500 random ops)
// ---------------------------------------------------------------------------

proptest! {
    #![proptest_config(ProptestConfig::with_cases(8))]

    #[test]
    fn prop_all_13_commands_model_equivalence(
        actions in proptest::collection::vec(0u8..16u8, 500..=500)
    ) {
        let mut doc = starter_doc();
        let mut engine = UndoEngine::new(DEFAULT_UNDO_BUDGET_BYTES, 2_000);
        let mut seq = SeqGen::new();

        // Reference snapshot model (100% independent of UndoEngine internals).
        let mut ref_doc = doc.clone();
        let mut ref_undo_stack: Vec<InMemoryDocument> = Vec::new();
        let mut ref_redo_stack: Vec<InMemoryDocument> = Vec::new();

        // Deterministic coverage of all 13 commands at the start of the 500-op sequence
        // guarantees every single variant is always exercised even on unlucky RNG draws.
        let mut covered_mask: u16 = 0;

        for (step, raw_action) in actions.into_iter().enumerate() {
            // Force every variant 0..13 at least once in a valid order (AddStroke first).
            let op_selector = match step {
                0 | 1 => 0, // AddStroke (ensure >=2 strokes)
                2 => 4,     // RecolorStrokes
                3 => 3,     // TransformStrokes
                4 => 2,     // SplitStrokeByEraser
                5 => 1,     // EraseStrokes
                6 => 5,     // AddLayer
                7 => 7,     // ReorderLayer
                8 => 8,     // MergeLayers
                9 => 6,     // DeleteLayer
                10 => 9,    // AddPage
                11 => 11,   // ReorderPage
                12 => 12,   // ModifyAttachment
                13 => 10,   // DeletePage (after AddPage so >= 2 pages exist)
                _ => raw_action,
            };

            let hlc = seq.next_hlc(1_000);
            let op_id = seq.next_op(hlc);
            let snapshot_before = doc.clone();
            let mut committed_mutation = false;

            match op_selector {
                // 0: AddStroke
                0 => {
                    if let Some((pid, lid)) = first_page_and_layer(&doc) {
                        let sid = seq.next_id("st");
                        let stroke = make_stroke(&sid, seq.id_counter, 4);
                        engine.begin_transaction(hlc, TransactionLabel::DrawStroke).expect("begin");
                        engine
                            .record_add_stroke(&mut doc, op_id, &pid, &lid, stroke)
                            .expect("add stroke");
                        engine.commit_transaction().expect("commit");
                        committed_mutation = true;
                        covered_mask |= 1 << 0;
                    }
                }
                // 1: EraseStrokes
                1 => {
                    if let Some((pid, lid, sids)) = pick_strokes(&doc, step, 2) {
                        engine.begin_transaction(hlc, TransactionLabel::EraseSweep).expect("begin");
                        engine
                            .record_erase_strokes(&mut doc, op_id, &pid, &lid, &sids)
                            .expect("erase strokes");
                        engine.commit_transaction().expect("commit");
                        committed_mutation = true;
                        covered_mask |= 1 << 1;
                    }
                }
                // 2: SplitStrokeByEraser
                2 => {
                    if let Some((pid, lid, sids)) = pick_strokes(&doc, step, 1) {
                        let repl_count = step % 3; // 0, 1, or 2 replacements
                        let mut repls = Vec::with_capacity(repl_count);
                        for _ in 0..repl_count {
                            let rid = seq.next_id("split");
                            repls.push(make_stroke(&rid, seq.id_counter, 3));
                        }
                        engine.begin_transaction(hlc, TransactionLabel::EraseSweep).expect("begin");
                        engine
                            .record_split_stroke_by_eraser(&mut doc, op_id, &pid, &lid, &sids[0], repls)
                            .expect("split stroke");
                        engine.commit_transaction().expect("commit");
                        committed_mutation = true;
                        covered_mask |= 1 << 2;
                    }
                }
                // 3: TransformStrokes
                3 => {
                    if let Some((pid, lid, sids)) = pick_strokes(&doc, step, 2) {
                        let angle = ((step % 12) as f32) * 0.27;
                        let (s, c) = angle.sin_cos();
                        let matrix = Affine2D {
                            a: c * 1.05,
                            b: -s * 0.95,
                            c: s * 1.05,
                            d: c * 0.95,
                            tx: 3.25,
                            ty: -2.75,
                        };
                        engine
                            .begin_transaction(hlc, TransactionLabel::TransformSelection)
                            .expect("begin");
                        engine
                            .record_transform_strokes(&mut doc, op_id, &pid, &lid, &sids, matrix)
                            .expect("transform");
                        engine.commit_transaction().expect("commit");
                        committed_mutation = true;
                        covered_mask |= 1 << 3;
                    }
                }
                // 4: RecolorStrokes
                4 => {
                    if let Some((pid, lid, sids)) = pick_strokes(&doc, step, 2) {
                        let updates: Vec<(String, u32, f32)> = sids
                            .into_iter()
                            .enumerate()
                            .map(|(i, sid)| {
                                (
                                    sid,
                                    0xFF10_2030u32.wrapping_add((step as u32) * 17 + i as u32),
                                    1.25 + ((step + i) % 6) as f32 * 0.5,
                                )
                            })
                            .collect();
                        engine
                            .begin_transaction(hlc, TransactionLabel::RecolorSelection)
                            .expect("begin");
                        engine
                            .record_recolor_strokes(&mut doc, op_id, &pid, &lid, &updates)
                            .expect("recolor");
                        engine.commit_transaction().expect("commit");
                        committed_mutation = true;
                        covered_mask |= 1 << 4;
                    }
                }
                // 5: AddLayer
                5 => {
                    if let Some(page) = doc.pages.get(step % doc.pages.len().max(1)) {
                        let pid = page.page_id.clone();
                        let insert_idx = step % (page.layers.len() + 1);
                        let lid = seq.next_id("lay");
                        let meta = make_layer_record(&lid, &format!("Layer {lid}"), 0.75);
                        engine.begin_transaction(hlc, TransactionLabel::LayerEdit).expect("begin");
                        engine
                            .record_add_layer(&mut doc, op_id, &pid, meta, insert_idx)
                            .expect("add layer");
                        engine.commit_transaction().expect("commit");
                        committed_mutation = true;
                        covered_mask |= 1 << 5;
                    }
                }
                // 6: DeleteLayer (keep >= 1 layer on page)
                6 => {
                    if let Some((pid, lid)) = pick_deletable_layer(&doc, step) {
                        engine.begin_transaction(hlc, TransactionLabel::LayerEdit).expect("begin");
                        engine
                            .record_delete_layer(&mut doc, op_id, &pid, &lid)
                            .expect("delete layer");
                        engine.commit_transaction().expect("commit");
                        committed_mutation = true;
                        covered_mask |= 1 << 6;
                    }
                }
                // 7: ReorderLayer
                7 => {
                    if let Some((pid, from, to)) = pick_reorderable_layers(&doc, step) {
                        engine.begin_transaction(hlc, TransactionLabel::LayerEdit).expect("begin");
                        engine
                            .record_reorder_layer(&mut doc, op_id, &pid, from, to)
                            .expect("reorder layer");
                        engine.commit_transaction().expect("commit");
                        committed_mutation = true;
                        covered_mask |= 1 << 7;
                    }
                }
                // 8: MergeLayers
                8 => {
                    if let Some((pid, src, dst)) = pick_mergeable_layers(&doc, step) {
                        engine.begin_transaction(hlc, TransactionLabel::LayerEdit).expect("begin");
                        engine
                            .record_merge_layers(&mut doc, op_id, &pid, &src, &dst)
                            .expect("merge layers");
                        engine.commit_transaction().expect("commit");
                        committed_mutation = true;
                        covered_mask |= 1 << 8;
                    }
                }
                // 9: AddPage
                9 => {
                    let pid = seq.next_id("pg");
                    let lid = seq.next_id("lay");
                    let order_key = format!("m{:03}", (step * 37) % 999);
                    let mut new_page = make_page(&pid, &order_key, &[&lid]);
                    let sid = seq.next_id("st");
                    new_page.layers[0].strokes.push(make_stroke(&sid, seq.id_counter, 3));
                    new_page.sync_metadata();
                    engine.begin_transaction(hlc, TransactionLabel::PageEdit).expect("begin");
                    engine
                        .record_add_page(&mut doc, op_id, new_page)
                        .expect("add page");
                    engine.commit_transaction().expect("commit");
                    committed_mutation = true;
                    covered_mask |= 1 << 9;
                }
                // 10: DeletePage (keep >= 1 page in doc)
                10 => {
                    if doc.pages.len() > 1 {
                        let pid = doc.pages[step % doc.pages.len()].page_id.clone();
                        engine.begin_transaction(hlc, TransactionLabel::PageEdit).expect("begin");
                        engine
                            .record_delete_page(&mut doc, op_id, &pid)
                            .expect("delete page");
                        engine.commit_transaction().expect("commit");
                        committed_mutation = true;
                        covered_mask |= 1 << 10;
                    }
                }
                // 11: ReorderPage
                11 => {
                    if !doc.pages.is_empty() {
                        let pid = doc.pages[step % doc.pages.len()].page_id.clone();
                        let new_key = format!("k{:03}", (step * 73) % 999);
                        engine.begin_transaction(hlc, TransactionLabel::PageEdit).expect("begin");
                        engine
                            .record_reorder_page(&mut doc, op_id, &pid, new_key)
                            .expect("reorder page");
                        engine.commit_transaction().expect("commit");
                        committed_mutation = true;
                        covered_mask |= 1 << 11;
                    }
                }
                // 12: ModifyAttachment (add / update / delete)
                12 => {
                    if !doc.pages.is_empty() {
                        let pid = doc.pages[step % doc.pages.len()].page_id.clone();
                        let att_id = format!("att-{}", step % 3);
                        let new_json = match step % 3 {
                            0 => None,
                            1 => Some(format!(r#"{{"kind":"latex","step":{step}}}"#)),
                            _ => Some(format!(r#"{{"kind":"text","body":"note-{step}"}}"#)),
                        };
                        engine
                            .begin_transaction(hlc, TransactionLabel::AttachmentEdit)
                            .expect("begin");
                        engine
                            .record_modify_attachment(&mut doc, op_id, &pid, att_id, new_json)
                            .expect("modify attachment");
                        engine.commit_transaction().expect("commit");
                        committed_mutation = true;
                        covered_mask |= 1 << 12;
                    }
                }
                // 13 | 14: Undo
                13 | 14 => {
                    let evt = engine.undo(&mut doc).expect("undo");
                    if let Some(prev_state) = ref_undo_stack.pop() {
                        prop_assert!(evt.is_some());
                        ref_redo_stack.push(ref_doc);
                        ref_doc = prev_state;
                    } else {
                        prop_assert!(evt.is_none());
                    }
                }
                // 15: Redo
                _ => {
                    let evt = engine.redo(&mut doc).expect("redo");
                    if let Some(next_state) = ref_redo_stack.pop() {
                        prop_assert!(evt.is_some());
                        ref_undo_stack.push(ref_doc);
                        ref_doc = next_state;
                    } else {
                        prop_assert!(evt.is_none());
                    }
                }
            }

            if committed_mutation {
                ref_undo_stack.push(snapshot_before);
                ref_redo_stack.clear();
                ref_doc = doc.clone();
            }

            // Bit-exact SHA-256 equivalence after EVERY SINGLE STEP!
            prop_assert_eq!(doc.state_sha256(), ref_doc.state_sha256());
            prop_assert_eq!(engine.undo_depth(), ref_undo_stack.len());
            prop_assert_eq!(engine.redo_depth(), ref_redo_stack.len());
        }

        // All 13 command variants must have been executed.
        prop_assert_eq!(covered_mask, (1u16 << 13) - 1);

        // Unwind ALL remaining undo steps and verify bit-exact SHA-256 at each step.
        while let Some(prev_state) = ref_undo_stack.pop() {
            let evt = engine.undo(&mut doc).expect("full unwind undo");
            prop_assert!(evt.is_some());
            ref_redo_stack.push(ref_doc);
            ref_doc = prev_state;
            prop_assert_eq!(doc.state_sha256(), ref_doc.state_sha256());
        }
        prop_assert!(!engine.can_undo());

        // Redo ALL steps back to the tip and verify bit-exact SHA-256 at each step.
        while let Some(next_state) = ref_redo_stack.pop() {
            let evt = engine.redo(&mut doc).expect("full replay redo");
            prop_assert!(evt.is_some());
            ref_undo_stack.push(ref_doc);
            ref_doc = next_state;
            prop_assert_eq!(doc.state_sha256(), ref_doc.state_sha256());
        }
        prop_assert!(!engine.can_redo());

        // Clearing history must reclaim 100% of arena slots with zero leaks.
        engine.clear_history().expect("clear history");
        prop_assert_eq!(engine.arena().live_slot_count(), 0);
        prop_assert_eq!(engine.arena().live_bytes(), 0);
        prop_assert_eq!(engine.arena().slab_bytes(), 0);
    }
}

fn first_page_and_layer(doc: &InMemoryDocument) -> Option<(String, String)> {
    for page in &doc.pages {
        if let Some(layer) = page.layers.first() {
            return Some((page.page_id.clone(), layer.meta.id.clone()));
        }
    }
    None
}

fn pick_strokes(
    doc: &InMemoryDocument,
    step: usize,
    max_count: usize,
) -> Option<(String, String, Vec<String>)> {
    let mut candidates = Vec::new();
    for page in &doc.pages {
        for layer in &page.layers {
            if !layer.strokes.is_empty() {
                candidates.push((&page.page_id, &layer.meta.id, &layer.strokes));
            }
        }
    }
    if candidates.is_empty() {
        return None;
    }
    let (pid, lid, strokes) = candidates[step % candidates.len()];
    let count = max_count.min(strokes.len());
    let start = step % strokes.len();
    let mut picked = Vec::with_capacity(count);
    for i in 0..count {
        picked.push(strokes[(start + i) % strokes.len()].stroke_id.clone());
    }
    Some((pid.clone(), lid.clone(), picked))
}

fn pick_deletable_layer(doc: &InMemoryDocument, step: usize) -> Option<(String, String)> {
    let pages: Vec<&InMemoryPage> = doc.pages.iter().filter(|p| p.layers.len() > 1).collect();
    if pages.is_empty() {
        return None;
    }
    let page = pages[step % pages.len()];
    let layer = &page.layers[step % page.layers.len()];
    Some((page.page_id.clone(), layer.meta.id.clone()))
}

fn pick_reorderable_layers(doc: &InMemoryDocument, step: usize) -> Option<(String, usize, usize)> {
    let pages: Vec<&InMemoryPage> = doc.pages.iter().filter(|p| p.layers.len() >= 2).collect();
    if pages.is_empty() {
        return None;
    }
    let page = pages[step % pages.len()];
    let len = page.layers.len();
    let from = step % len;
    let to = (from + 1) % len;
    Some((page.page_id.clone(), from, to))
}

fn pick_mergeable_layers(doc: &InMemoryDocument, step: usize) -> Option<(String, String, String)> {
    let pages: Vec<&InMemoryPage> = doc.pages.iter().filter(|p| p.layers.len() >= 2).collect();
    if pages.is_empty() {
        return None;
    }
    let page = pages[step % pages.len()];
    let len = page.layers.len();
    let src_idx = step % len;
    let dst_idx = (src_idx + 1) % len;
    Some((
        page.page_id.clone(),
        page.layers[src_idx].meta.id.clone(),
        page.layers[dst_idx].meta.id.clone(),
    ))
}

// ---------------------------------------------------------------------------
// 2. Spec 05 §5: test_eraser_sweep_single_undo_transaction
// ---------------------------------------------------------------------------

#[test]
fn test_eraser_sweep_single_undo_transaction() {
    let mut doc = InMemoryDocument::default();
    let mut page = make_page("p1", "a", &["l1"]);
    for i in 0..25u64 {
        page.layers[0]
            .strokes
            .push(make_stroke(&format!("orig-{i:02}"), 100 + i, 12));
    }
    page.sync_metadata();
    doc.pages.push(page);

    let pre_hash = doc.state_sha256();
    let mut engine = UndoEngine::with_defaults();
    let mut seq = SeqGen::new();
    let hlc = seq.next_hlc(1_000);

    engine
        .begin_transaction(hlc, TransactionLabel::EraseSweep)
        .expect("begin EraseSweep");

    for i in 0..25u64 {
        let orig_id = format!("orig-{i:02}");
        let op_id = seq.next_op(hlc);
        // Mix of 0, 1, 2, and 3 split replacement sub-strokes.
        let repl_count = (i % 4) as usize;
        let replacements: Vec<InMemoryStroke> = (0..repl_count)
            .map(|k| {
                make_stroke(
                    &format!("orig-{i:02}-part-{k}"),
                    1_000 + i * 10 + k as u64,
                    5,
                )
            })
            .collect();
        engine
            .record_split_stroke_by_eraser(&mut doc, op_id, "p1", "l1", &orig_id, replacements)
            .expect("split stroke");
    }

    let commit_evt = engine
        .commit_transaction()
        .expect("commit")
        .expect("non-empty commit event");
    assert_eq!(commit_evt.label, TransactionLabel::EraseSweep);
    assert_eq!(commit_evt.emitted_op_ids.len(), 25);
    assert!(commit_evt.dirty_rect_pt.is_some());
    assert_eq!(engine.undo_depth(), 1);
    assert_eq!(engine.redo_depth(), 0);

    let post_split_hash = doc.state_sha256();
    assert_ne!(post_split_hash, pre_hash);

    // Single undo() restores all 25 original strokes bit-for-bit.
    let undo_evt = engine
        .undo(&mut doc)
        .expect("single undo")
        .expect("undo event");
    assert_eq!(undo_evt.label, TransactionLabel::EraseSweep);
    assert_eq!(undo_evt.emitted_op_ids.len(), 25);
    assert_eq!(doc.state_sha256(), pre_hash);
    assert_eq!(doc.pages[0].layers[0].strokes.len(), 25);
    assert_eq!(engine.undo_depth(), 0);
    assert_eq!(engine.redo_depth(), 1);

    // Single redo() re-applies all 25 splits identically.
    let redo_evt = engine
        .redo(&mut doc)
        .expect("single redo")
        .expect("redo event");
    assert_eq!(redo_evt.label, TransactionLabel::EraseSweep);
    assert_eq!(redo_evt.emitted_op_ids.len(), 25);
    assert_eq!(doc.state_sha256(), post_split_hash);
    assert_eq!(engine.undo_depth(), 1);
    assert_eq!(engine.redo_depth(), 0);
}

// ---------------------------------------------------------------------------
// 3. Spec 05 §5: test_memory_budget_eviction_and_arena_reclaim
// ---------------------------------------------------------------------------

#[test]
fn test_memory_budget_eviction_and_arena_reclaim() {
    const BUDGET_1_MIB: usize = 1024 * 1024;
    const TOTAL_ERASES: u64 = 300;

    let mut doc = InMemoryDocument::default();
    let mut page = make_page("p1", "a", &["l1"]);
    let mut original_strokes = Vec::with_capacity(TOTAL_ERASES as usize);
    for i in 0..TOTAL_ERASES {
        // ~350 high-entropy points (~8.4 KiB raw -> ~5.5-7 KiB compressed) x 300 > 1.7 MiB total.
        let stroke = make_incompressible_stroke(&format!("big-{i:03}"), i + 1, 350);
        original_strokes.push(stroke.clone());
        page.layers[0].strokes.push(stroke);
    }
    page.sync_metadata();
    doc.pages.push(page);

    let mut engine = UndoEngine::new(BUDGET_1_MIB, 500);
    let mut seq = SeqGen::new();

    for i in 0..TOTAL_ERASES {
        let hlc = seq.next_hlc(1_000);
        let op_id = seq.next_op(hlc);
        engine
            .begin_transaction(hlc, TransactionLabel::EraseSweep)
            .expect("begin erase");
        engine
            .record_erase_strokes(&mut doc, op_id, "p1", "l1", &[format!("big-{i:03}")])
            .expect("erase big stroke");
        engine.commit_transaction().expect("commit erase");

        assert!(
            engine.current_memory_bytes() <= BUDGET_1_MIB,
            "step {i}: memory {} exceeded 1 MiB budget {}",
            engine.current_memory_bytes(),
            BUDGET_1_MIB
        );
        assert!(engine.undo_depth() >= 1);
    }

    assert_eq!(doc.pages[0].layers[0].strokes.len(), 0);
    let surviving = engine.undo_depth();
    assert!(
        surviving < TOTAL_ERASES as usize,
        "expected budget eviction to trim 300 large erases below 300, got {surviving}"
    );
    assert!(surviving >= 10, "expected newest transactions to survive");

    // Zero arena slot leaks: every surviving EraseStrokes tx owns exactly 1 arena slot.
    assert_eq!(engine.arena().live_slot_count(), surviving);
    assert!(engine.arena().slab_bytes() <= BUDGET_1_MIB * 2);

    // Newest surviving transactions remain bit-exact undoable.
    let first_surviving_idx = (TOTAL_ERASES as usize) - surviving;
    for undo_idx in 0..surviving {
        let expected_step = (TOTAL_ERASES as usize) - 1 - undo_idx;
        let evt = engine.undo(&mut doc).expect("undo surviving");
        assert!(evt.is_some());
        assert_eq!(doc.pages[0].layers[0].strokes.len(), undo_idx + 1);
        assert_eq!(
            doc.pages[0].layers[0].strokes[0],
            original_strokes[expected_step]
        );
    }
    assert!(!engine.can_undo());
    assert_eq!(engine.redo_depth(), surviving);

    // Verify full restored document matches expected surviving slice bit-for-bit via SHA-256.
    let mut expected_doc = InMemoryDocument::default();
    let mut expected_page = make_page("p1", "a", &["l1"]);
    expected_page.layers[0]
        .strokes
        .extend_from_slice(&original_strokes[first_surviving_idx..]);
    expected_page.sync_metadata();
    expected_doc.pages.push(expected_page);
    assert_eq!(doc.state_sha256(), expected_doc.state_sha256());

    // Clearing all history reclaims 100% of arena slots and slab bytes.
    engine.clear_history().expect("clear history");
    assert_eq!(engine.arena().live_slot_count(), 0);
    assert_eq!(engine.arena().live_bytes(), 0);
    assert_eq!(engine.arena().dead_bytes(), 0);
    assert_eq!(engine.arena().slab_bytes(), 0);
    assert_eq!(engine.current_memory_bytes(), 0);
}

// ---------------------------------------------------------------------------
// 4. Spec 05 §5: test_transform_100x_undo_redo_zero_drift
// ---------------------------------------------------------------------------

#[test]
fn test_transform_100x_undo_redo_zero_drift() {
    let mut doc = InMemoryDocument::default();
    let mut page = make_page("p1", "a", &["l1"]);
    let mut stroke_ids = Vec::with_capacity(50);
    for i in 0..50u64 {
        let sid = format!("tr-{i:02}");
        page.layers[0].strokes.push(make_stroke(&sid, 500 + i, 20));
        stroke_ids.push(sid);
    }
    page.sync_metadata();
    doc.pages.push(page);

    let orig_points: Vec<Vec<(f32, f32)>> = doc.pages[0].layers[0]
        .strokes
        .iter()
        .map(|s| s.record.points.iter().map(|p| (p.x, p.y)).collect())
        .collect();
    let pre_hash = doc.state_sha256();

    // Irrational angle rotation + anisotropic scaling + translation.
    let theta: f32 = 1.234_567_9;
    let (sin_t, cos_t) = theta.sin_cos();
    let sx: f32 = 1.372_911;
    let sy: f32 = 0.718_281_8;
    let matrix = Affine2D {
        a: cos_t * sx,
        b: -sin_t * sy,
        c: sin_t * sx,
        d: cos_t * sy,
        tx: 42.195,
        ty: -17.320_509,
    };

    let mut engine = UndoEngine::with_defaults();
    let mut seq = SeqGen::new();
    let hlc = seq.next_hlc(1_000);
    let op_id = seq.next_op(hlc);

    engine
        .begin_transaction(hlc, TransactionLabel::TransformSelection)
        .expect("begin transform");
    engine
        .record_transform_strokes(&mut doc, op_id, "p1", "l1", &stroke_ids, matrix)
        .expect("record transform");
    engine.commit_transaction().expect("commit transform");

    let after_hash = doc.state_sha256();
    assert_ne!(after_hash, pre_hash);

    for _cycle in 0..100 {
        engine.undo(&mut doc).expect("undo").expect("undo event");
        assert_eq!(doc.state_sha256(), pre_hash);

        let mut max_drift: f32 = 0.0;
        for (stroke, expected_pts) in doc.pages[0].layers[0].strokes.iter().zip(&orig_points) {
            for (pt, &(x0, y0)) in stroke.record.points.iter().zip(expected_pts) {
                let dx = (pt.x - x0).abs();
                let dy = (pt.y - y0).abs();
                max_drift = max_drift.max(dx).max(dy);
                assert_eq!(pt.x.to_bits(), x0.to_bits());
                assert_eq!(pt.y.to_bits(), y0.to_bits());
            }
        }
        assert_eq!(max_drift.to_bits(), 0.0_f32.to_bits());

        engine.redo(&mut doc).expect("redo").expect("redo event");
        assert_eq!(doc.state_sha256(), after_hash);
    }
}

// ---------------------------------------------------------------------------
// 5. Spec 05 §5: test_merge_layers_lossless_undo
// ---------------------------------------------------------------------------

#[test]
fn test_merge_layers_lossless_undo() {
    let mut doc = InMemoryDocument::default();
    let mut page = make_page("p1", "a", &["layer-a", "layer-b", "layer-c"]);

    // Customize Layer B metadata to verify 100% lossless restoration.
    page.layers[1].meta.name = "Annotated Highlights".to_string();
    page.layers[1].meta.visible = false;
    page.layers[1].meta.locked = true;
    page.layers[1].meta.opacity = 0.625;
    page.layers[1].meta.stroke_chunk = Some("a".repeat(64));

    for i in 0..3u64 {
        page.layers[0]
            .strokes
            .push(make_stroke(&format!("a-{i}"), 10 + i, 5));
    }
    for i in 0..4u64 {
        page.layers[1]
            .strokes
            .push(make_stroke(&format!("b-{i}"), 20 + i, 6));
    }
    for i in 0..2u64 {
        page.layers[2]
            .strokes
            .push(make_stroke(&format!("c-{i}"), 30 + i, 4));
    }
    page.sync_metadata();
    doc.pages.push(page);

    let pre_hash = doc.state_sha256();
    let expected_layer_b = doc.pages[0].layers[1].clone();

    let mut engine = UndoEngine::with_defaults();
    let mut seq = SeqGen::new();
    let hlc = seq.next_hlc(1_000);
    let op_id = seq.next_op(hlc);

    engine
        .begin_transaction(hlc, TransactionLabel::LayerEdit)
        .expect("begin merge");
    engine
        .record_merge_layers(&mut doc, op_id, "p1", "layer-b", "layer-a")
        .expect("merge layer-b into layer-a");
    engine.commit_transaction().expect("commit merge");

    assert_eq!(doc.pages[0].layers.len(), 2);
    assert_eq!(doc.pages[0].layers[0].meta.id, "layer-a");
    assert_eq!(doc.pages[0].layers[1].meta.id, "layer-c");
    assert_eq!(doc.pages[0].layers[0].strokes.len(), 7);
    assert_eq!(doc.pages[0].meta.stroke_count_before_saving, 9);
    let post_merge_hash = doc.state_sha256();
    assert_ne!(post_merge_hash, pre_hash);

    // Undo restores Layer B at index 1 with exact metadata and ordered strokes.
    engine.undo(&mut doc).expect("undo merge").expect("event");
    assert_eq!(doc.state_sha256(), pre_hash);
    assert_eq!(doc.pages[0].layers.len(), 3);
    assert_eq!(doc.pages[0].layers[1], expected_layer_b);
    assert_eq!(doc.pages[0].layers[1].meta.name, "Annotated Highlights");
    assert!(!doc.pages[0].layers[1].meta.visible);
    assert!(doc.pages[0].layers[1].meta.locked);
    assert_eq!(
        doc.pages[0].layers[1].meta.opacity.to_bits(),
        0.625_f32.to_bits()
    );
    assert_eq!(doc.pages[0].layers[1].strokes.len(), 4);
    assert_eq!(doc.pages[0].layers[0].strokes.len(), 3);

    // Redo re-merges identically.
    engine.redo(&mut doc).expect("redo merge").expect("event");
    assert_eq!(doc.state_sha256(), post_merge_hash);
}

// ---------------------------------------------------------------------------
// 6. Spec 05 §5: test_abort_transaction_on_palm_cancel
// ---------------------------------------------------------------------------

#[test]
fn test_abort_transaction_on_palm_cancel() {
    let mut doc = starter_doc();
    let mut engine = UndoEngine::with_defaults();
    let mut seq = SeqGen::new();

    // Commit one baseline stroke first so undo_depth == 1 before palm cancel.
    let hlc0 = seq.next_hlc(1_000);
    let op0 = seq.next_op(hlc0);
    engine
        .begin_transaction(hlc0, TransactionLabel::DrawStroke)
        .expect("begin baseline");
    engine
        .record_add_stroke(
            &mut doc,
            op0,
            "page-0",
            "layer-0",
            make_stroke("base-0", 1, 8),
        )
        .expect("add base stroke");
    engine.commit_transaction().expect("commit baseline");

    let pre_tx_hash = doc.state_sha256();
    let pre_undo_depth = engine.undo_depth();
    let pre_slots = engine.arena().live_slot_count();

    // Start an uncommitted transaction and push 5 distinct commands.
    let hlc1 = seq.next_hlc(1_000);
    engine
        .begin_transaction(hlc1, TransactionLabel::BatchComposite)
        .expect("begin active tx");
    let op1 = seq.next_op(hlc1);
    engine
        .record_add_stroke(
            &mut doc,
            op1,
            "page-0",
            "layer-0",
            make_stroke("palm-1", 2, 6),
        )
        .expect("cmd 1: add stroke");
    let op2 = seq.next_op(hlc1);
    engine
        .record_recolor_strokes(
            &mut doc,
            op2,
            "page-0",
            "layer-0",
            &[("base-0".to_string(), 0xFFAA_BBCC, 5.5)],
        )
        .expect("cmd 2: recolor");
    let op3 = seq.next_op(hlc1);
    engine
        .record_transform_strokes(
            &mut doc,
            op3,
            "page-0",
            "layer-0",
            &["base-0".to_string()],
            Affine2D {
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: 1.0,
                tx: 25.0,
                ty: -12.5,
            },
        )
        .expect("cmd 3: transform");
    let op4 = seq.next_op(hlc1);
    engine
        .record_split_stroke_by_eraser(
            &mut doc,
            op4,
            "page-0",
            "layer-0",
            "palm-1",
            vec![make_stroke("palm-1a", 3, 3), make_stroke("palm-1b", 4, 3)],
        )
        .expect("cmd 4: split");
    let op5 = seq.next_op(hlc1);
    engine
        .record_modify_attachment(
            &mut doc,
            op5,
            "page-0",
            "att-palm".to_string(),
            Some(r#"{"kind":"temp"}"#.to_string()),
        )
        .expect("cmd 5: attachment");

    assert_ne!(doc.state_sha256(), pre_tx_hash);
    assert!(engine.has_active_transaction());

    // Palm rejection triggers abort_transaction!
    engine
        .abort_transaction(&mut doc)
        .expect("abort transaction");

    assert!(!engine.has_active_transaction());
    assert_eq!(doc.state_sha256(), pre_tx_hash);
    assert_eq!(engine.undo_depth(), pre_undo_depth);
    assert_eq!(engine.redo_depth(), 0);
    assert_eq!(engine.arena().live_slot_count(), pre_slots);
}

// ---------------------------------------------------------------------------
// 7. Extra integration tests: 350 ms coalescing, page-switch flush, atomicity,
//    and SINGLE_TX_HARD_CAP_BYTES minimum-1-step guarantee
// ---------------------------------------------------------------------------

#[test]
fn test_coalescing_350ms_transform_and_recolor() {
    let mut doc = starter_doc();
    let mut engine = UndoEngine::with_defaults();
    let mut seq = SeqGen::new();

    let hlc0 = seq.next_hlc(1_000);
    let op0 = seq.next_op(hlc0);
    engine
        .begin_transaction(hlc0, TransactionLabel::DrawStroke)
        .expect("begin");
    engine
        .record_add_stroke(&mut doc, op0, "page-0", "layer-0", make_stroke("s1", 10, 8))
        .expect("add");
    engine.commit_transaction().expect("commit");
    let after_add_hash = doc.state_sha256();

    // Two consecutive TransformSelection edits 150 ms apart (<= 350 ms) coalesce into 1 step.
    for (dt_ms, tx, ty) in [(1_000, 10.0, 0.0), (150, 0.0, 25.0)] {
        let hlc = seq.next_hlc(dt_ms);
        let op = seq.next_op(hlc);
        engine
            .begin_transaction(hlc, TransactionLabel::TransformSelection)
            .expect("begin transform");
        engine
            .record_transform_strokes(
                &mut doc,
                op,
                "page-0",
                "layer-0",
                &["s1".to_string()],
                Affine2D {
                    a: 1.0,
                    b: 0.0,
                    c: 0.0,
                    d: 1.0,
                    tx,
                    ty,
                },
            )
            .expect("transform");
        engine.commit_transaction().expect("commit transform");
    }

    // 1 DrawStroke + 1 coalesced TransformSelection = depth 2, 2 live arena slots (before + final after).
    assert_eq!(engine.undo_depth(), 2);
    assert_eq!(engine.arena().live_slot_count(), 2);
    let after_transforms_hash = doc.state_sha256();

    // Two RecolorSelection edits 200 ms apart coalesce; a third 400 ms later stays separate.
    let mut after_recolors_hash = String::new();
    for (idx, (dt_ms, rgba, width)) in [
        (1_000, 0xFF11_0000, 3.0),
        (200, 0xFF22_0000, 4.5),
        (400, 0xFF33_0000, 6.0),
    ]
    .into_iter()
    .enumerate()
    {
        let hlc = seq.next_hlc(dt_ms);
        let op = seq.next_op(hlc);
        engine
            .begin_transaction(hlc, TransactionLabel::RecolorSelection)
            .expect("begin recolor");
        engine
            .record_recolor_strokes(
                &mut doc,
                op,
                "page-0",
                "layer-0",
                &[("s1".to_string(), rgba, width)],
            )
            .expect("recolor");
        engine.commit_transaction().expect("commit recolor");
        if idx == 1 {
            assert_eq!(engine.undo_depth(), 3);
            after_recolors_hash = doc.state_sha256();
        }
    }
    assert_eq!(engine.undo_depth(), 4);

    // Undo r3 -> after_recolors; undo coalesced (r1+r2) -> after_transforms; undo (t1+t2) -> after_add.
    engine.undo(&mut doc).expect("undo r3");
    assert_eq!(doc.state_sha256(), after_recolors_hash);
    engine.undo(&mut doc).expect("undo r1+r2");
    assert_eq!(doc.state_sha256(), after_transforms_hash);
    engine.undo(&mut doc).expect("undo t1+t2");
    assert_eq!(doc.state_sha256(), after_add_hash);
}

#[test]
fn test_flush_active_on_page_switch_commit_and_abort() {
    let mut doc = starter_doc();
    let mut engine = UndoEngine::with_defaults();
    let mut seq = SeqGen::new();

    // No active tx -> clean Ok(None).
    assert!(engine
        .flush_active_on_page_switch(&mut doc, true)
        .expect("noop flush")
        .is_none());

    // Open tx flushed with commit = true.
    let hlc1 = seq.next_hlc(1_000);
    let op1 = seq.next_op(hlc1);
    engine
        .begin_transaction(hlc1, TransactionLabel::DrawStroke)
        .expect("begin");
    engine
        .record_add_stroke(
            &mut doc,
            op1,
            "page-0",
            "layer-0",
            make_stroke("sw-1", 1, 4),
        )
        .expect("add");
    let committed = engine
        .flush_active_on_page_switch(&mut doc, true)
        .expect("flush commit");
    assert!(committed.is_some());
    assert!(!engine.has_active_transaction());
    assert_eq!(engine.undo_depth(), 1);
    let hash_after_commit = doc.state_sha256();

    // Open tx flushed with commit = false -> aborts & rolls back cleanly.
    let hlc2 = seq.next_hlc(1_000);
    let op2 = seq.next_op(hlc2);
    engine
        .begin_transaction(hlc2, TransactionLabel::DrawStroke)
        .expect("begin");
    engine
        .record_add_stroke(
            &mut doc,
            op2,
            "page-0",
            "layer-0",
            make_stroke("sw-2", 2, 4),
        )
        .expect("add");
    let aborted = engine
        .flush_active_on_page_switch(&mut doc, false)
        .expect("flush abort");
    assert!(aborted.is_none());
    assert!(!engine.has_active_transaction());
    assert_eq!(engine.undo_depth(), 1);
    assert_eq!(doc.state_sha256(), hash_after_commit);
    assert_eq!(engine.arena().live_slot_count(), 0);
}

#[test]
fn test_atomic_rollback_on_failing_command_inside_multi_command_undo() {
    let mut doc = starter_doc();
    let mut engine = UndoEngine::with_defaults();
    let mut seq = SeqGen::new();

    let hlc = seq.next_hlc(1_000);
    engine
        .begin_transaction(hlc, TransactionLabel::BatchComposite)
        .expect("begin");

    // Command 0: valid AddStroke
    let op0 = seq.next_op(hlc);
    engine
        .record_add_stroke(
            &mut doc,
            op0,
            "page-0",
            "layer-0",
            make_stroke("ok-1", 1, 5),
        )
        .expect("add ok-1");

    // Command 1: corrupted RecolorStrokes referencing a non-existent stroke (will fail during undo!)
    let op1 = seq.next_op(hlc);
    engine
        .push_command(UndoCommand::RecolorStrokes {
            op_id: op1,
            page_id: "page-0".to_string(),
            layer_id: "layer-0".to_string(),
            changes: vec![("does-not-exist".to_string(), 1, 2, 1.0, 2.0, None)],
        })
        .expect("push broken recolor");

    // Command 2: valid AddStroke (runs FIRST during reverse undo, before cmd 1 fails!)
    let op2 = seq.next_op(hlc);
    engine
        .record_add_stroke(
            &mut doc,
            op2,
            "page-0",
            "layer-0",
            make_stroke("ok-2", 2, 5),
        )
        .expect("add ok-2");

    engine.commit_transaction().expect("commit");

    let hash_before_failed_undo = doc.state_sha256();
    let slots_before = engine.arena().live_slot_count();

    let err = engine.undo(&mut doc);
    assert!(err.is_err(), "expected undo to fail on missing stroke");

    // Zero partial mutation: ok-2 is STILL in doc, hash bit-exact, tx back on undo_ring, 0 leaked slots!
    assert_eq!(doc.state_sha256(), hash_before_failed_undo);
    assert_eq!(engine.undo_depth(), 1);
    assert_eq!(engine.redo_depth(), 0);
    assert_eq!(engine.arena().live_slot_count(), slots_before);
}

#[test]
fn test_single_tx_hard_cap_minimum_one_step_undo_guarantee() {
    assert_eq!(SINGLE_TX_HARD_CAP_BYTES, 32 * 1024 * 1024);

    // Tight 8 KiB budget: a single transaction larger than the budget must still be retained
    // as the 1 newest undoable step after evicting all older transactions.
    let tight_budget = 8 * 1024;
    let mut doc = InMemoryDocument::default();
    let mut page = make_page("p1", "a", &["l1"]);
    page.layers[0]
        .strokes
        .push(make_incompressible_stroke("small-1", 1, 50));
    page.layers[0]
        .strokes
        .push(make_incompressible_stroke("giant-1", 2, 1_200));
    page.sync_metadata();
    doc.pages.push(page);

    let mut engine = UndoEngine::new(tight_budget, 10);
    let mut seq = SeqGen::new();

    // Commit small erase first.
    let hlc1 = seq.next_hlc(1_000);
    let op1 = seq.next_op(hlc1);
    engine
        .begin_transaction(hlc1, TransactionLabel::EraseSweep)
        .expect("begin small");
    engine
        .record_erase_strokes(&mut doc, op1, "p1", "l1", &["small-1".to_string()])
        .expect("erase small");
    engine.commit_transaction().expect("commit small");
    assert_eq!(engine.undo_depth(), 1);

    let hash_before_giant = doc.state_sha256();

    // Commit giant erase (> tight_budget) -> evicts small-1, retains giant-1 as the 1 newest step!
    let hlc2 = seq.next_hlc(1_000);
    let op2 = seq.next_op(hlc2);
    engine
        .begin_transaction(hlc2, TransactionLabel::EraseSweep)
        .expect("begin giant");
    engine
        .record_erase_strokes(&mut doc, op2, "p1", "l1", &["giant-1".to_string()])
        .expect("erase giant");
    engine.commit_transaction().expect("commit giant");

    assert!(engine.current_memory_bytes() > tight_budget);
    assert_eq!(engine.undo_depth(), 1);
    assert_eq!(engine.arena().live_slot_count(), 1);

    // Minimum-1-step guarantee: giant erase can still be undone bit-exactly!
    engine.undo(&mut doc).expect("undo giant").expect("event");
    assert_eq!(doc.state_sha256(), hash_before_giant);
}

#[test]
fn test_failed_undo_under_over_budget_redo_preserves_older_history() {
    let tight_budget = 4 * 1024;
    let mut doc = InMemoryDocument::default();
    let mut page = make_page("p1", "a", &["l1"]);
    page.layers[0]
        .strokes
        .push(make_incompressible_stroke("small-erase", 1, 20));
    page.sync_metadata();
    doc.pages.push(page);

    let mut engine = UndoEngine::new(tight_budget, 10);
    let mut seq = SeqGen::new();

    // tx1: valid small EraseStrokes owning 1 live arena slot.
    let hlc1 = seq.next_hlc(1_000);
    let op1 = seq.next_op(hlc1);
    engine
        .begin_transaction(hlc1, TransactionLabel::EraseSweep)
        .expect("begin tx1");
    engine
        .record_erase_strokes(&mut doc, op1, "p1", "l1", &["small-erase".to_string()])
        .expect("erase small");
    engine.commit_transaction().expect("commit tx1");
    assert_eq!(engine.undo_depth(), 1);
    assert_eq!(engine.arena().live_slot_count(), 1);

    // tx2: invalid RecolorStrokes that will fail during undo.
    let hlc2 = seq.next_hlc(1_000);
    let op2 = seq.next_op(hlc2);
    engine
        .begin_transaction(hlc2, TransactionLabel::RecolorSelection)
        .expect("begin tx2");
    engine
        .push_command(UndoCommand::RecolorStrokes {
            op_id: op2,
            page_id: "p1".to_string(),
            layer_id: "l1".to_string(),
            changes: vec![("non-existent-stroke".to_string(), 1, 2, 1.0, 2.0, None)],
        })
        .expect("push broken tx2");
    engine.commit_transaction().expect("commit tx2");
    assert_eq!(engine.undo_depth(), 2);

    // tx3: AddStroke with a large incompressible stroke (0 arena bytes while committed,
    // > tight_budget once undone onto redo_stack).
    let hlc3 = seq.next_hlc(1_000);
    let op3 = seq.next_op(hlc3);
    engine
        .begin_transaction(hlc3, TransactionLabel::DrawStroke)
        .expect("begin tx3");
    engine
        .record_add_stroke(
            &mut doc,
            op3,
            "p1",
            "l1",
            make_incompressible_stroke("large-add", 99, 400),
        )
        .expect("add large stroke");
    engine.commit_transaction().expect("commit tx3");
    assert_eq!(engine.undo_depth(), 3);

    // Undo tx3 -> populates redo_stack with > tight_budget compressed bytes.
    engine.undo(&mut doc).expect("undo tx3").expect("tx3 event");
    assert!(
        engine.current_memory_bytes() > tight_budget,
        "expected redo_stack payload to exceed tight budget"
    );
    assert_eq!(engine.undo_depth(), 2);
    assert_eq!(engine.redo_depth(), 1);
    assert_eq!(engine.arena().live_slot_count(), 2);

    let hash_before_failed_undo = doc.state_sha256();
    let slots_before = engine.arena().live_slot_count();

    // Failing undo on tx2 must NOT evict older tx1 or free any pre-existing arena slot!
    assert!(engine.undo(&mut doc).is_err());
    assert_eq!(doc.state_sha256(), hash_before_failed_undo);
    assert_eq!(engine.undo_depth(), 2);
    assert_eq!(engine.redo_depth(), 1);
    assert_eq!(engine.arena().live_slot_count(), slots_before);
}

// ---------------------------------------------------------------------------
// 8. INKB v2 brush_blob transport, recolor sync, snapshot v2, & full disk cycle
// ---------------------------------------------------------------------------

#[test]
fn test_lossless_arena_page_snapshot_and_hash_preserve_brush_blob_and_reject_v1() {
    let mut arena = PayloadArena::new();
    let with_blob = make_stroke("s-some", 42, 4);
    let mut without_blob = make_stroke("s-none", 43, 3);
    without_blob.record.brush_blob = None;

    // 1. Arena lossless strokes preserve both Some and None brush_blob bit-for-bit.
    let slot = arena
        .store_strokes_lossless(&[
            (with_blob.stroke_id.clone(), with_blob.record.clone()),
            (without_blob.stroke_id.clone(), without_blob.record.clone()),
        ])
        .expect("store lossless v2");
    let loaded = arena.load_strokes_lossless(slot).expect("load lossless v2");
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded[0].1.brush_blob, with_blob.record.brush_blob);
    assert_eq!(loaded[1].1.brush_blob, None);

    // 2. Page snapshot preserves both Some and None brush_blob bit-for-bit.
    let mut page = make_page("p-snap", "m001", &["l0"]);
    page.layers[0].strokes.push(with_blob.clone());
    page.layers[0].strokes.push(without_blob);
    page.sync_metadata();
    let page_slot = store_page_snapshot(&mut arena, &page).expect("store page snapshot v2");
    let loaded_page = load_page_snapshot(&arena, page_slot).expect("load page snapshot v2");
    assert_eq!(loaded_page, page);

    // 3. state_sha256() reflects brush_blob changes even when color/width stay identical.
    let mut doc_a = InMemoryDocument {
        pages: vec![page.clone()],
        ..InMemoryDocument::default()
    };
    let hash_a = doc_a.state_sha256();
    let mut blob_b = doc_a.pages[0].layers[0].strokes[0]
        .record
        .brush_blob
        .expect("some blob");
    let mut cfg_b = decode_brush_blob(&blob_b).expect("decode blob");
    cfg_b.streamline = 0.88;
    blob_b = encode_brush_blob(&cfg_b);
    doc_a.pages[0].layers[0].strokes[0].record.brush_blob = Some(blob_b);
    assert_ne!(doc_a.state_sha256(), hash_a);

    // 4. Old v1 internal snapshot tags (INKL v1, INPG v1) are rejected cleanly.
    let old_inkl_v1 = arena
        .alloc_zstd(&[b'I', b'N', b'K', b'L', 0x01, 0, 0, 0, 0])
        .expect("alloc fake INKL v1");
    assert!(arena.load_strokes_lossless(old_inkl_v1).is_err());

    let old_inpg_v1 = arena
        .alloc_zstd(&[b'I', b'N', b'P', b'G', 0x01, 0, 0, 0, 0])
        .expect("alloc fake INPG v1");
    assert!(load_page_snapshot(&arena, old_inpg_v1).is_err());
}

#[test]
fn test_recolor_updates_brush_blob_atomically_and_rejects_invalid_without_partial_mutation() {
    let mut doc = starter_doc();
    let mut engine = UndoEngine::with_defaults();
    let mut seq = SeqGen::new();

    let s1 = make_stroke("s1", 10, 5);
    let s2 = make_stroke("s2", 11, 5);
    let orig_s1_blob = s1.record.brush_blob.expect("s1 blob");
    let orig_s1_cfg = decode_brush_blob(&orig_s1_blob).expect("s1 cfg");

    let hlc0 = seq.next_hlc(1_000);
    engine
        .begin_transaction(hlc0, TransactionLabel::DrawStroke)
        .expect("begin");
    let op0 = seq.next_op(hlc0);
    engine
        .record_add_stroke(&mut doc, op0, "page-0", "layer-0", s1)
        .expect("add s1");
    let op1 = seq.next_op(hlc0);
    engine
        .record_add_stroke(&mut doc, op1, "page-0", "layer-0", s2)
        .expect("add s2");
    engine.commit_transaction().expect("commit");

    let pre_hash = doc.state_sha256();

    // Failing second update (NaN / >512 width) MUST NOT partially mutate s1!
    for bad_w in [f32::NAN, f32::INFINITY, -1.0, 513.0] {
        let hlc_bad = seq.next_hlc(1_000);
        let op_bad = seq.next_op(hlc_bad);
        engine
            .begin_transaction(hlc_bad, TransactionLabel::RecolorSelection)
            .expect("begin bad");
        let err = engine.record_recolor_strokes(
            &mut doc,
            op_bad,
            "page-0",
            "layer-0",
            &[
                ("s1".to_string(), 0xFFAA_1122, 4.0),
                ("s2".to_string(), 0xFFBB_3344, bad_w),
            ],
        );
        assert!(err.is_err(), "expected invalid width {bad_w} to fail");
        assert_eq!(doc.state_sha256(), pre_hash);
        engine.abort_transaction(&mut doc).expect("abort bad");
    }

    // Valid recolor updates both StrokeRecord and brush_blob, and undo restores bit-for-bit.
    let hlc_ok = seq.next_hlc(1_000);
    let op_ok = seq.next_op(hlc_ok);
    engine
        .begin_transaction(hlc_ok, TransactionLabel::RecolorSelection)
        .expect("begin ok");
    engine
        .record_recolor_strokes(
            &mut doc,
            op_ok,
            "page-0",
            "layer-0",
            &[("s1".to_string(), 0xFFDE_ADBE, 6.375)],
        )
        .expect("recolor s1");
    engine.commit_transaction().expect("commit ok");

    let rec_after = &doc.pages[0].layers[0].strokes[0].record;
    assert_eq!(rec_after.color_rgba8, 0xFFDE_ADBE);
    assert_eq!(rec_after.base_width_pt.to_bits(), 6.375_f32.to_bits());
    let cfg_after = decode_brush_blob(&rec_after.brush_blob.expect("blob")).expect("cfg");
    assert_eq!(cfg_after.rgba_packed, 0xFFDE_ADBE);
    assert_eq!(cfg_after.base_width.to_bits(), 6.375_f32.to_bits());
    assert_eq!(
        cfg_after.nib_angle_rad.to_bits(),
        orig_s1_cfg.nib_angle_rad.to_bits()
    );
    assert_eq!(
        cfg_after.streamline.to_bits(),
        orig_s1_cfg.streamline.to_bits()
    );
    assert_eq!(cfg_after.flags, orig_s1_cfg.flags);

    engine.undo(&mut doc).expect("undo recolor");
    assert_eq!(doc.state_sha256(), pre_hash);
    let rec_undone = &doc.pages[0].layers[0].strokes[0].record;
    assert_eq!(rec_undone.brush_blob, Some(orig_s1_blob));
}

fn save_and_reload_layer_v2(
    pkg_dir: &std::path::Path,
    rec_dir: &std::path::Path,
    doc: &mut InMemoryDocument,
) -> Vec<StrokeRecord> {
    let records: Vec<StrokeRecord> = doc.pages[0].layers[0]
        .strokes
        .iter()
        .map(|s| s.record.clone())
        .collect();
    let raw_inkb = encode_strokes_inkb(&records).expect("encode raw INKB v2");
    let chunk_hash = chunk_store::sha256_hex(&raw_inkb);
    doc.pages[0].layers[0].meta.stroke_chunk = Some(chunk_hash.clone());
    doc.pages[0].sync_metadata();
    let mut updated_base = LnotePackager::open_basenote(pkg_dir).expect("open basenote");
    updated_base.stroke_count_before_saving =
        u64::from(doc.pages[0].meta.stroke_count_before_saving);
    LnotePackager::save_dirty_pages(
        pkg_dir,
        &updated_base,
        std::slice::from_ref(&doc.pages[0].meta),
        &[(chunk_hash, raw_inkb)],
        rec_dir,
    )
    .expect("save dirty pages");

    let reloaded_page = LnotePackager::load_page(pkg_dir, "page-01").expect("load page");
    let hash = reloaded_page.layers[0]
        .stroke_chunk
        .as_deref()
        .expect("chunk hash");
    let disk_raw = chunk_store::read_chunk(pkg_dir, hash).expect("read chunk");
    decode_strokes_inkb(&disk_raw).expect("decode INKB v2 from disk")
}

fn make_e2e_calligraphy_fixture(
    pkg_dir: &std::path::Path,
) -> (
    BrushConfigC,
    [u8; BRUSH_BLOB_V1_LEN],
    InMemoryStroke,
    InMemoryDocument,
) {
    let custom_cfg = BrushConfigC {
        brush_kind: BrushKind::Calligraphy as u8,
        width_source: 2,
        nib_rule: 1,
        rotation_mode: 3,
        base_width: 3.125_789,
        min_width_mul: 0.2,
        max_width_mul: 2.1,
        nib_angle_rad: std::f32::consts::FRAC_PI_4,
        nib_thin: 0.18,
        streamline: 0.62,
        opacity: 0.85,
        rgba_packed: 0xFF12_3456,
        stamp_spacing: 0.15,
        flags: 0x1005,
        reserved: 0,
    };
    let custom_blob = encode_brush_blob(&custom_cfg);
    let stroke = InMemoryStroke {
        stroke_id: "stroke-callig-1".to_string(),
        record: StrokeRecord {
            id: [0x5A; 16],
            brush: BrushKind::Calligraphy,
            color_rgba8: custom_cfg.rgba_packed,
            base_width_pt: custom_cfg.base_width,
            created_at_ms: 1_765_000_000_500,
            author_replica: 77,
            shape_flags: 0x01,
            brush_blob: Some(custom_blob),
            points: vec![
                StrokePoint {
                    x: 100.25,
                    y: 200.50,
                    width: 3.12,
                    force: 0.0,
                    tilt_packed: 0x0012_3456,
                    dt_micros: 0,
                },
                StrokePoint {
                    x: 112.75,
                    y: 215.00,
                    width: 2.85,
                    force: 0.0,
                    tilt_packed: 0x0012_3488,
                    dt_micros: 4_167,
                },
            ],
            point_opacities: None,
        },
    };
    let page = make_page("page-01", "a000", &["layer-01"]);
    let base = BaseNoteMeta {
        document_id: "doc-inkb-v2-e2e".to_string(),
        title: "INKB v2 E2E".to_string(),
        doc_kind: DocumentKind::Notebook,
        folder_id: None,
        order_key: "a0".to_string(),
        cover_id: None,
        tags: Vec::new(),
        stroke_count_before_saving: 0,
        page_order: vec!["page-01".to_string()],
        page_generations: BTreeMap::new(),
        default_template: serde_json::json!({ "kind": "blank" }),
        thumb_file: None,
        is_locked: false,
        vault_header_chunk: None,
        scroll_bookmark: None,
        created_at_ms: 1_765_000_000_000,
        updated_hlc: HlcTimestamp {
            wall_ms: 1_765_000_000_000,
            logical: 0,
            replica_id: 77,
        },
    };
    LnotePackager::create_empty(pkg_dir, &base, &page.meta).expect("create empty pkg");
    (
        custom_cfg,
        custom_blob,
        stroke,
        InMemoryDocument {
            pages: vec![page],
            ..InMemoryDocument::default()
        },
    )
}

#[test]
fn test_end_to_end_draw_delete_undo_recolor_save_undo_resave_reload_brush_blob() {
    let tmp = TempDir::new().expect("tempdir");
    let pkg_dir = tmp.path().join("brush_roundtrip.lnote");
    let rec_dir = tmp.path().join("recovery");
    let (custom_cfg, custom_blob, stroke, mut doc) = make_e2e_calligraphy_fixture(&pkg_dir);

    let mut engine = UndoEngine::with_defaults();
    let mut seq = SeqGen::new();

    // 1. Draw stroke -> 2. Delete & undo -> verify exact custom BrushConfigC / brush_blob.
    let hlc1 = seq.next_hlc(1_000);
    let op1 = seq.next_op(hlc1);
    engine
        .begin_transaction(hlc1, TransactionLabel::DrawStroke)
        .expect("begin draw");
    engine
        .record_add_stroke(&mut doc, op1, "page-01", "layer-01", stroke)
        .expect("add stroke");
    engine.commit_transaction().expect("commit draw");
    assert_eq!(
        doc.pages[0].layers[0].strokes[0].record.brush_blob,
        Some(custom_blob)
    );

    let hlc2 = seq.next_hlc(1_000);
    let op2 = seq.next_op(hlc2);
    engine
        .begin_transaction(hlc2, TransactionLabel::EraseSweep)
        .expect("begin erase");
    engine
        .record_erase_strokes(
            &mut doc,
            op2,
            "page-01",
            "layer-01",
            &["stroke-callig-1".to_string()],
        )
        .expect("erase");
    engine.commit_transaction().expect("commit erase");
    assert_eq!(doc.pages[0].layers[0].strokes.len(), 0);

    engine.undo(&mut doc).expect("undo erase");
    assert_eq!(
        doc.pages[0].layers[0].strokes[0].record.brush_blob,
        Some(custom_blob)
    );
    assert_eq!(
        decode_brush_blob(&doc.pages[0].layers[0].strokes[0].record.brush_blob.unwrap()).unwrap(),
        custom_cfg
    );

    // 3. Recolor & resize -> save with encode_strokes_inkb + LnotePackager -> reload & verify.
    let (new_rgba, new_width) = (0xFF99_4411, 5.625_123);
    let mut expected_recolored_cfg = custom_cfg;
    expected_recolored_cfg.rgba_packed = new_rgba;
    expected_recolored_cfg.base_width = new_width;
    let expected_recolored_blob = encode_brush_blob(&expected_recolored_cfg);

    let hlc3 = seq.next_hlc(1_000);
    let op3 = seq.next_op(hlc3);
    engine
        .begin_transaction(hlc3, TransactionLabel::RecolorSelection)
        .expect("begin recolor");
    engine
        .record_recolor_strokes(
            &mut doc,
            op3,
            "page-01",
            "layer-01",
            &[("stroke-callig-1".to_string(), new_rgba, new_width)],
        )
        .expect("recolor");
    engine.commit_transaction().expect("commit recolor");

    let reloaded_1 = save_and_reload_layer_v2(&pkg_dir, &rec_dir, &mut doc);
    assert_eq!(reloaded_1[0].color_rgba8, new_rgba);
    assert_eq!(reloaded_1[0].base_width_pt.to_bits(), new_width.to_bits());
    assert_eq!(reloaded_1[0].brush_blob, Some(expected_recolored_blob));
    assert_eq!(
        decode_brush_blob(&reloaded_1[0].brush_blob.unwrap()).unwrap(),
        expected_recolored_cfg
    );

    // 4. Undo recolor -> re-save -> reload from disk -> exact original BrushConfigC / brush_blob!
    engine.undo(&mut doc).expect("undo recolor");
    assert_eq!(
        doc.pages[0].layers[0].strokes[0].record.brush_blob,
        Some(custom_blob)
    );
    let reloaded_2 = save_and_reload_layer_v2(&pkg_dir, &rec_dir, &mut doc);
    assert_eq!(reloaded_2[0].color_rgba8, custom_cfg.rgba_packed);
    assert_eq!(
        reloaded_2[0].base_width_pt.to_bits(),
        custom_cfg.base_width.to_bits()
    );
    assert_eq!(reloaded_2[0].brush_blob, Some(custom_blob));
    assert_eq!(
        decode_brush_blob(&reloaded_2[0].brush_blob.unwrap()).unwrap(),
        custom_cfg
    );
}

#[test]
fn test_recolor_undo_restores_exact_old_brush_blob_bit_for_bit_including_coalesced() {
    let mut doc = starter_doc();
    let mut engine = UndoEngine::with_defaults();
    let mut seq = SeqGen::new();

    // Stroke 1: brush_blob.base_width = 2.500_001 while record.base_width_pt = 2.50
    // (same 0.01pt quantized width, distinct IEEE-754 f32 bits).
    let mut s1 = make_stroke("s-bits-1", 101, 4);
    s1.record.base_width_pt = 2.50_f32;
    let mut cfg1 = decode_brush_blob(&s1.record.brush_blob.expect("s1 blob")).expect("cfg1");
    cfg1.base_width = 2.500_001_f32;
    let exact_blob_1 = encode_brush_blob(&cfg1);
    s1.record.brush_blob = Some(exact_blob_1);

    // Stroke 2: brush_blob has -0.0_f32 bits in base_width while record.base_width_pt = +0.0_f32.
    let mut s2 = make_stroke("s-bits-2", 102, 4);
    s2.record.base_width_pt = 0.0_f32;
    let mut cfg2 = decode_brush_blob(&s2.record.brush_blob.expect("s2 blob")).expect("cfg2");
    cfg2.base_width = -0.0_f32;
    let exact_blob_2 = encode_brush_blob(&cfg2);
    s2.record.brush_blob = Some(exact_blob_2);

    let hlc0 = seq.next_hlc(1_000);
    engine
        .begin_transaction(hlc0, TransactionLabel::DrawStroke)
        .expect("begin add");
    let op0 = seq.next_op(hlc0);
    engine
        .record_add_stroke(&mut doc, op0, "page-0", "layer-0", s1)
        .expect("add s1");
    let op1 = seq.next_op(hlc0);
    engine
        .record_add_stroke(&mut doc, op1, "page-0", "layer-0", s2)
        .expect("add s2");
    engine.commit_transaction().expect("commit add");

    let hash_before = doc.state_sha256();

    // Single recolor -> Undo -> verify exact 49-byte original blobs restored bit-for-bit!
    let hlc1 = seq.next_hlc(1_000);
    let op_r1 = seq.next_op(hlc1);
    engine
        .begin_transaction(hlc1, TransactionLabel::RecolorSelection)
        .expect("begin r1");
    engine
        .record_recolor_strokes(
            &mut doc,
            op_r1,
            "page-0",
            "layer-0",
            &[
                ("s-bits-1".to_string(), 0xFF11_2233, 4.0),
                ("s-bits-2".to_string(), 0xFF44_5566, 3.0),
            ],
        )
        .expect("recolor r1");
    engine.commit_transaction().expect("commit r1");

    // Second recolor 100 ms later -> coalesces into r1!
    let hlc2 = seq.next_hlc(100);
    let op_r2 = seq.next_op(hlc2);
    engine
        .begin_transaction(hlc2, TransactionLabel::RecolorSelection)
        .expect("begin r2");
    engine
        .record_recolor_strokes(
            &mut doc,
            op_r2,
            "page-0",
            "layer-0",
            &[
                ("s-bits-1".to_string(), 0xFFAA_BBCC, 7.25),
                ("s-bits-2".to_string(), 0xFFDD_EEFF, 5.5),
            ],
        )
        .expect("recolor r2");
    engine.commit_transaction().expect("commit r2");
    assert_eq!(engine.undo_depth(), 2, "r1 and r2 must coalesce");

    let hash_after_coalesced = doc.state_sha256();

    // Undo coalesced recolor -> MUST restore exact_blob_1 & exact_blob_2 bit-for-bit!
    engine.undo(&mut doc).expect("undo coalesced recolor");
    assert_eq!(
        doc.pages[0].layers[0].strokes[0].record.brush_blob,
        Some(exact_blob_1),
        "Undo must restore exact original 49-byte brush_blob for s1 without regenerating"
    );
    assert_eq!(
        doc.pages[0].layers[0].strokes[1].record.brush_blob,
        Some(exact_blob_2),
        "Undo must restore exact original 49-byte brush_blob (-0.0 bits) for s2 without regenerating"
    );
    assert_eq!(
        doc.pages[0].layers[0].strokes[0]
            .record
            .base_width_pt
            .to_bits(),
        2.50_f32.to_bits()
    );
    assert_eq!(
        doc.pages[0].layers[0].strokes[1]
            .record
            .base_width_pt
            .to_bits(),
        0.0_f32.to_bits()
    );
    assert_eq!(doc.state_sha256(), hash_before);

    // Redo -> applies final coalesced color & width via set_color_and_width!
    engine.redo(&mut doc).expect("redo coalesced recolor");
    assert_eq!(doc.state_sha256(), hash_after_coalesced);
}
