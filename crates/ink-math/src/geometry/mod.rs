//! Centerline curve fitting, adaptive quadrature, variable-width ribbon outlining, and GPU
//! tessellation (`T-005`).
//!
//! Owned by Dev A (Imran). See `docs/specs/01_ink_math_signal_processing.md` §`T-005`.

pub mod centerline;
pub mod outline;
pub mod quadrature;
pub mod tessellate;

pub use crate::options::{CapStyle, CentreLineCurve, CentreLineOptions, FoldRule, OutlineOptions};
pub use tessellate::{RibbonTessellator, RibbonVertexFrame};

/// Diagnostic trace captured during ribbon outline extraction and tessellation (`T-005`).
///
/// Consumed by `T-012` (`ink-sandbox`) debug visualizations and `T-011` (`ink-eraser`) verification.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OutlineDebugTrace {
    /// Resampled centerline `(x, y, radius)` tuples.
    pub centerline_samples: Vec<[f32; 3]>,
    /// Left offset contour vertices `(x, y)`.
    pub left_edge: Vec<[f32; 2]>,
    /// Right offset contour vertices `(x, y)`.
    pub right_edge: Vec<[f32; 2]>,
    /// Centerline sample indices where sharp turns triggered a sub-ribbon split.
    pub split_indices: Vec<usize>,
    /// Number of inner-edge vertices trimmed by [`FoldRule::Trim`].
    pub trimmed_count: usize,
    /// Number of folded regions patched by [`FoldRule::Patch`].
    pub patched_count: usize,
}

impl OutlineDebugTrace {
    /// Clears all recorded trace vectors and counters while retaining existing capacities.
    pub fn clear(&mut self) {
        self.centerline_samples.clear();
        self.left_edge.clear();
        self.right_edge.clear();
        self.split_indices.clear();
        self.trimmed_count = 0;
        self.patched_count = 0;
    }
}

/// Vertex and index counts emitted into caller-provided output buffers.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct StrokeMeshCounts {
    /// Number of vertices written (`0..vertex_count`).
    pub vertex_count: usize,
    /// Number of `u32` triangle indices written (`0..index_count`, always a multiple of 3).
    pub index_count: usize,
}
