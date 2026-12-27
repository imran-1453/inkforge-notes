use super::Orientation;
use serde::{Deserialize, Serialize};

fn bounded(v: f32) -> f32 {
    if v.is_nan() {
        72.0
    } else {
        v.clamp(72.0, 14_400.0)
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PaperSize {
    A3,
    A4,
    A5,
    A6,
    Letter,
    Legal,
    Tabloid,
    Custom { width_pt: f32, height_pt: f32 },
}

impl PaperSize {
    #[must_use]
    pub fn dimensions_pt(&self, orientation: Orientation) -> (f32, f32) {
        let (w, h) = match *self {
            Self::A3 => (841.89, 1_190.55),
            Self::A4 => (595.28, 841.89),
            Self::A5 => (419.53, 595.28),
            Self::A6 => (297.64, 419.53),
            Self::Letter => (612.0, 792.0),
            Self::Legal => (612.0, 1_008.0),
            Self::Tabloid => (792.0, 1_224.0),
            Self::Custom {
                width_pt,
                height_pt,
            } => (bounded(width_pt), bounded(height_pt)),
        };
        match orientation {
            Orientation::Portrait => (w, h),
            Orientation::Landscape => (h, w),
        }
    }
}
