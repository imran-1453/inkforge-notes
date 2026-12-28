//! Procedural paper and reversible template changes for an in-memory note.
mod generator;
mod paper_size;
mod presets;
mod schema;

pub use generator::{blend_paper_warmth_rgba, generate_template_primitives};
use ink_doc::{BaseNoteMeta, PageRecord};
pub use paper_size::PaperSize;
pub use presets::presets;
pub use schema::{
    Orientation, PaperTemplateSpec, TemplateApplyScope, TemplateStyle, VectorPrimitive,
};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug)]
pub struct TemplateEngine;

#[derive(Debug, thiserror::Error)]
pub enum TemplateError {
    #[error("invalid paper template")]
    InvalidSpec,
    #[error("missing, duplicate or unrelated page")]
    InvalidPage,
}

/// One undo entry. Only the affected template fields are captured.
#[derive(Debug)]
pub struct TemplateChange {
    document_id: String,
    default: Option<Value>,
    overrides: BTreeMap<String, Option<Value>>,
}

fn page_indices(pages: &[PageRecord]) -> Result<BTreeMap<&str, usize>, TemplateError> {
    let indices: BTreeMap<_, _> = pages
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.as_str(), i))
        .collect();
    if indices.len() != pages.len() {
        return Err(TemplateError::InvalidPage);
    }
    Ok(indices)
}

/// JSON representation used by package metadata and legacy page rows.
pub type TemplateValue = Value;

impl PaperTemplateSpec {
    /// Decode the required fields. Call `validated_value` before storing the spec.
    pub fn from_json(json: &str) -> Result<Self, TemplateError> {
        serde_json::from_str(json).map_err(|_| TemplateError::InvalidSpec)
    }

    /// Legacy packages use null, empty strings and empty objects for inheritance.
    pub fn stored(value: Option<&Value>) -> Result<Option<&Value>, TemplateError> {
        use serde::Deserialize;
        let Some(value) = value else { return Ok(None) };
        if value.is_null()
            || value.as_object().is_some_and(serde_json::Map::is_empty)
            || value.as_str().is_some_and(|s| s.trim().is_empty())
        {
            return Ok(None);
        }
        Self::deserialize(value)
            .map_err(|_| TemplateError::InvalidSpec)?
            .validate()?;
        Ok(Some(value))
    }

    /// Validate the dimensions before using this spec for creation or a page edit.
    pub fn validated_value(&self) -> Result<Value, TemplateError> {
        self.validate()?;
        serde_json::to_value(self).map_err(|_| TemplateError::InvalidSpec)
    }

    fn validate(&self) -> Result<(), TemplateError> {
        let [left, top, right, bottom] = self.margins_pt;
        let (w, h) = self.paper_size.dimensions_pt(self.orientation);
        if self.schema_version != 1
            || self.id.trim().is_empty()
            || !self.spacing_pt.is_finite()
            || self.spacing_pt <= 0.
            || !self.line_width_pt.is_finite()
            || self.line_width_pt <= 0.
            || self.margins_pt.iter().any(|v| !v.is_finite() || *v < 0.)
            || left + right >= w
            || top + bottom >= h
            || matches!(self.paper_size, PaperSize::Custom { width_pt, height_pt } if !width_pt.is_finite() || !height_pt.is_finite() || width_pt <= 0. || height_pt <= 0.)
        {
            return Err(TemplateError::InvalidSpec);
        }
        Ok(())
    }
}

impl TemplateEngine {
    /// Supply the active page or, for all-page changes, every page in the note.
    pub fn apply(
        base: &mut BaseNoteMeta,
        pages: &mut [PageRecord],
        active: &str,
        scope: TemplateApplyScope,
        spec: &PaperTemplateSpec,
    ) -> Result<TemplateChange, TemplateError> {
        let value = spec.validated_value()?;
        let indices = page_indices(pages)?;
        let &index = indices.get(active).ok_or(TemplateError::InvalidPage)?;
        let mut change = TemplateChange {
            document_id: base.document_id.clone(),
            default: None,
            overrides: BTreeMap::new(),
        };
        match scope {
            TemplateApplyScope::CurrentPage => {
                if pages[index].pdf_pointer.is_some()
                    || !base.page_order.iter().any(|id| id == active)
                {
                    return Err(TemplateError::InvalidPage);
                }
                change.overrides.insert(
                    active.to_owned(),
                    pages[index].template_override.replace(value),
                );
            }
            TemplateApplyScope::AllPages => {
                if pages.iter().all(|p| p.pdf_pointer.is_some())
                    || indices.len() != base.page_order.len()
                    || !base
                        .page_order
                        .iter()
                        .all(|id| indices.contains_key(id.as_str()))
                    || base
                        .page_order
                        .iter()
                        .collect::<std::collections::BTreeSet<_>>()
                        .len()
                        != indices.len()
                {
                    return Err(TemplateError::InvalidPage);
                }
                change.default = Some(std::mem::replace(&mut base.default_template, value));
                for page in pages.iter_mut().filter(|p| p.pdf_pointer.is_none()) {
                    change
                        .overrides
                        .insert(page.id.clone(), page.template_override.take());
                }
            }
        }
        Ok(change)
    }
}

impl TemplateChange {
    /// Transfer the original values into a document undo transaction.
    #[must_use]
    pub fn into_previous_values(self) -> (Option<Value>, BTreeMap<String, Option<Value>>) {
        (self.default, self.overrides)
    }

    /// Resolve page IDs before writing so a missing page cannot cause a partial undo.
    pub fn undo(
        self,
        base: &mut BaseNoteMeta,
        pages: &mut [PageRecord],
    ) -> Result<(), TemplateError> {
        let indices = page_indices(pages)?;
        if self.document_id != base.document_id
            || !self
                .overrides
                .keys()
                .all(|id| indices.contains_key(id.as_str()))
        {
            return Err(TemplateError::InvalidPage);
        }
        if let Some(value) = self.default {
            base.default_template = value;
        }
        let mut overrides = self.overrides;
        for page in pages {
            if let Some(value) = overrides.remove(&page.id) {
                page.template_override = value;
            }
        }
        Ok(())
    }
}
