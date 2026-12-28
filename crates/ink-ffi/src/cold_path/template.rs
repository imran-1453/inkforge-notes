use super::{invalid_arg, ColdCoreError};
use ink_storage::template as storage;
use storage::{PaperTemplateSpec, VectorPrimitive};

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum TemplateShape {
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

#[uniffi::export]
#[must_use]
pub fn template_presets() -> Vec<String> {
    storage::presets()
        .into_iter()
        .map(|spec| {
            spec.validated_value()
                .expect("built-in paper spec is valid")
                .to_string()
        })
        .collect()
}

#[uniffi::export]
pub fn template_shapes(template_spec_json: String) -> Result<Vec<TemplateShape>, ColdCoreError> {
    let invalid = |_| invalid_arg("invalid paper template");
    let spec = PaperTemplateSpec::from_json(&template_spec_json).map_err(invalid)?;
    drop(template_spec_json);
    spec.validated_value().map_err(invalid)?;
    Ok(storage::generate_template_primitives(&spec)
        .into_iter()
        .map(TemplateShape::from)
        .collect())
}

impl From<VectorPrimitive> for TemplateShape {
    fn from(shape: VectorPrimitive) -> Self {
        match shape {
            VectorPrimitive::FillRect { x, y, w, h, rgba } => Self::FillRect { x, y, w, h, rgba },
            VectorPrimitive::Line {
                x0,
                y0,
                x1,
                y1,
                width_pt,
                rgba,
            } => Self::Line {
                x0,
                y0,
                x1,
                y1,
                width_pt,
                rgba,
            },
            VectorPrimitive::Dot {
                cx,
                cy,
                radius_pt,
                rgba,
            } => Self::Dot {
                cx,
                cy,
                radius_pt,
                rgba,
            },
            VectorPrimitive::StrokeRect {
                x,
                y,
                w,
                h,
                width_pt,
                rgba,
            } => Self::StrokeRect {
                x,
                y,
                w,
                h,
                width_pt,
                rgba,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_parse_in_display_order() {
        let names = [
            "blank",
            "ruled",
            "collegeRule",
            "grid",
            "dotGrid",
            "cornellRuled",
            "cornellGrid",
            "mcKinsey",
            "singleColumnMargin",
            "twoColumnEqual",
            "twoColumnLeft",
            "threeColumn",
            "musicStaff",
            "isometricGrid",
            "hexGrid",
            "ebbinghausReview",
        ];
        let catalog = template_presets();
        assert_eq!(catalog.len(), names.len());
        for (json, id) in catalog.into_iter().zip(names) {
            let spec = PaperTemplateSpec::from_json(&json).unwrap();
            assert_eq!(spec.id, id);
            let (w, h) = spec.paper_size.dimensions_pt(spec.orientation);
            let shapes = template_shapes(json).unwrap();
            assert!(shapes.len() <= 131_072);
            assert_eq!(
                shapes.first(),
                Some(&TemplateShape::FillRect {
                    x: 0.,
                    y: 0.,
                    w,
                    h,
                    rgba: spec.background_rgba
                })
            );
        }
    }

    #[test]
    fn invalid_templates_return_invalid_argument() {
        for json in [
            "{",
            "{}",
            &template_presets()[0].replace("\"schemaVersion\":1", "\"schemaVersion\":2"),
        ] {
            assert!(matches!(
                template_shapes(json.into()),
                Err(ColdCoreError::InvalidArgument { .. })
            ));
        }
    }
}
