use ink_doc::{BaseNoteMeta, DocumentKind, PageRecord};
use ink_storage::template::{
    blend_paper_warmth_rgba, presets, Orientation, PaperSize, PaperTemplateSpec,
    TemplateApplyScope, TemplateEngine,
};
use serde_json::json;

#[test]
fn test_presets_total_json_under_20kb() {
    let all = presets();
    assert_eq!(all.len(), 16);
    let bytes = serde_json::to_vec(&all).unwrap();
    println!("Catalog size: {} bytes", bytes.len());
    assert!(bytes.len() < 20_480);
    assert_eq!(
        serde_json::from_slice::<Vec<PaperTemplateSpec>>(&bytes).unwrap(),
        all
    );
    for (i, s) in all.iter().enumerate() {
        assert!(all[..i].iter().all(|p| s.id != p.id && s.style != p.style));
    }
}

#[test]
fn test_iso216_exact_dimensions() {
    use PaperSize::{Custom, Legal, Letter, Tabloid, A3, A4, A5, A6};
    for (size, w, h) in [
        (A3, 841.89, 1190.55),
        (A4, 595.28, 841.89),
        (A5, 419.53, 595.28),
        (A6, 297.64, 419.53),
        (Letter, 612., 792.),
        (Legal, 612., 1008.),
        (Tabloid, 792., 1224.),
        (
            Custom {
                width_pt: 0.,
                height_pt: 15_000.,
            },
            72.,
            14_400.,
        ),
    ] {
        assert_eq!(size.dimensions_pt(Orientation::Portrait), (w, h));
        assert_eq!(size.dimensions_pt(Orientation::Landscape), (h, w));
    }
}

fn note() -> (BaseNoteMeta, Vec<PageRecord>) {
    let pages: Vec<_> = (0..5)
        .map(|i| PageRecord {
            id: format!("p{i}"),
            width_pt: 595.28,
            height_pt: 841.89,
            rotation_deg: 0,
            template_override: (i % 2 == 0).then(|| json!({"old":i})),
            pdf_pointer: None,
            expand_margins_pt: [0.; 4],
            layers: vec![],
            attachment_chunk: None,
            stroke_count_before_saving: 0,
            ocr_dirty: false,
            edited_at_ms: 0,
        })
        .collect();
    let base = BaseNoteMeta {
        document_id: "doc".into(),
        title: "Note".into(),
        doc_kind: DocumentKind::Notebook,
        folder_id: None,
        order_key: "a".into(),
        cover_id: None,
        tags: vec![],
        stroke_count_before_saving: 0,
        page_order: pages.iter().map(|p| p.id.clone()).collect(),
        page_generations: std::collections::BTreeMap::new(),
        default_template: json!({"default":true}),
        thumb_file: None,
        is_locked: false,
        vault_header_chunk: None,
        scroll_bookmark: None,
        created_at_ms: 0,
        updated_hlc: ink_contracts::HlcTimestamp {
            wall_ms: 0,
            logical: 0,
            replica_id: 0,
        },
    };
    (base, pages)
}

#[test]
fn test_paper_warmth_and_dual_cta_apply_scope() {
    assert_eq!(blend_paper_warmth_rgba(u32::MAX, 0.), u32::MAX);
    assert_eq!(blend_paper_warmth_rgba(u32::MAX, 1.), 0xFFFE_EAFF);
    let (mut base, mut pages) = note();
    let spec = &presets()[5];
    let json = serde_json::to_value(spec).unwrap();
    let undo = TemplateEngine::apply(
        &mut base,
        &mut pages,
        "p2",
        TemplateApplyScope::CurrentPage,
        spec,
    )
    .unwrap();
    assert_eq!(pages[2].template_override.as_ref(), Some(&json));
    assert_eq!(pages[0], note().1[0]);
    assert_eq!(base, note().0);
    undo.undo(&mut base, &mut pages).unwrap();
    assert_eq!((&base, &pages), (&note().0, &note().1));
    let undo = TemplateEngine::apply(
        &mut base,
        &mut pages,
        "p2",
        TemplateApplyScope::AllPages,
        spec,
    )
    .unwrap();
    assert_eq!(base.default_template, json);
    assert!(pages.iter().all(|p| p.template_override.is_none()));
    pages.reverse();
    undo.undo(&mut base, &mut pages).unwrap();
    pages.reverse();
    assert_eq!((base, pages), note());
}

#[test]
fn incomplete_batch_and_invalid_spec_leave_note_untouched() {
    let (mut base, mut pages) = note();
    let mut spec = presets().remove(1);
    assert!(TemplateEngine::apply(
        &mut base,
        &mut pages[..2],
        "p1",
        TemplateApplyScope::AllPages,
        &spec
    )
    .is_err());
    spec.spacing_pt = f32::NAN;
    assert!(TemplateEngine::apply(
        &mut base,
        &mut pages,
        "p1",
        TemplateApplyScope::CurrentPage,
        &spec
    )
    .is_err());
    assert_eq!((base, pages), note());
}

#[test]
fn mixed_note_excludes_pdf_from_apply_and_undo() {
    use TemplateApplyScope::*;
    let (mut base, mut pages) = note();
    let pdf = ink_contracts::PdfPagePointer {
        pdf_hash: "a".repeat(64),
        page_index: 1,
    };
    pages[0].pdf_pointer = Some(pdf.clone());
    let before = pages.clone();
    let spec = &presets()[5];
    let change = TemplateEngine::apply(&mut base, &mut pages, "p0", AllPages, spec).unwrap();
    assert_eq!(pages[0], before[0]);
    assert!(pages[1..].iter().all(|p| p.template_override.is_none()));
    change.undo(&mut base, &mut pages[1..]).unwrap();
    assert_eq!(pages, before);
    assert!(TemplateEngine::apply(&mut base, &mut pages, "p0", CurrentPage, spec).is_err());
    assert_eq!(pages, before);
    for page in &mut pages {
        page.pdf_pointer = Some(pdf.clone());
    }
    let before = pages.clone();
    assert!(TemplateEngine::apply(&mut base, &mut pages, "p0", AllPages, spec).is_err());
    assert_eq!((base, pages), (note().0, before));
}
