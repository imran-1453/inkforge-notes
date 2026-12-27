use super::PaperSize;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Orientation {
    Portrait,
    Landscape,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TemplateStyle {
    Blank,
    Ruled,
    CollegeRule,
    Grid,
    DotGrid,
    CornellRuled,
    CornellGrid,
    McKinsey,
    SingleColumnMargin,
    TwoColumnEqual,
    TwoColumnLeft,
    ThreeColumn,
    MusicStaff,
    IsometricGrid,
    HexGrid,
    EbbinghausReview,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PaperTemplateSpec {
    pub schema_version: u16,
    pub id: String,
    pub style: TemplateStyle,
    pub paper_size: PaperSize,
    pub orientation: Orientation,
    pub background_rgba: u32,
    pub primary_line_rgba: u32,
    pub accent_line_rgba: u32,
    pub spacing_pt: f32,
    pub line_width_pt: f32,
    pub margins_pt: [f32; 4],
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TemplateApplyScope {
    CurrentPage,
    AllPages,
}

#[derive(Debug, Clone, PartialEq)]
pub enum VectorPrimitive {
    FillRect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        rgba: u32,
    },
    Line {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        width_pt: f32,
        rgba: u32,
    },
    Dot {
        cx: f32,
        cy: f32,
        radius_pt: f32,
        rgba: u32,
    },
    StrokeRect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        width_pt: f32,
        rgba: u32,
    },
}
