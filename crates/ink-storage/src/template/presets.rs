use super::{Orientation, PaperSize, PaperTemplateSpec, TemplateStyle};

/// Built-in JSON catalog in display order. Colors are packed as 0xRRGGBBAA.
#[must_use]
pub fn presets() -> Vec<PaperTemplateSpec> {
    use TemplateStyle::{
        Blank, CollegeRule, CornellGrid, CornellRuled, DotGrid, EbbinghausReview, Grid, HexGrid,
        IsometricGrid, McKinsey, MusicStaff, Ruled, SingleColumnMargin, ThreeColumn,
        TwoColumnEqual, TwoColumnLeft,
    };
    [
        ("blank", Blank),
        ("ruled", Ruled),
        ("collegeRule", CollegeRule),
        ("grid", Grid),
        ("dotGrid", DotGrid),
        ("cornellRuled", CornellRuled),
        ("cornellGrid", CornellGrid),
        ("mcKinsey", McKinsey),
        ("singleColumnMargin", SingleColumnMargin),
        ("twoColumnEqual", TwoColumnEqual),
        ("twoColumnLeft", TwoColumnLeft),
        ("threeColumn", ThreeColumn),
        ("musicStaff", MusicStaff),
        ("isometricGrid", IsometricGrid),
        ("hexGrid", HexGrid),
        ("ebbinghausReview", EbbinghausReview),
    ]
    .into_iter()
    .map(|(id, style)| PaperTemplateSpec {
        schema_version: 1,
        id: id.into(),
        style,
        paper_size: PaperSize::A4,
        orientation: Orientation::Portrait,
        background_rgba: u32::MAX,
        primary_line_rgba: 0x9FB4_C9FF,
        accent_line_rgba: 0xBC53_60FF,
        spacing_pt: if style == CollegeRule { 20.25 } else { 22.68 },
        line_width_pt: 0.5,
        margins_pt: [28.35; 4],
    })
    .collect()
}
