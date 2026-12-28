//! Platform-independent GPU render backend contract (`T-018`).
//!
//! Enables the Rust core to share identical vertex and stamp buffer layouts across
//! iPadOS Metal 3, future Android GLES 3.2 (`GLFrontBufferedRenderer`), and the
//! Windows `ink-sandbox` development harness without introducing cross-platform
//! swapchain wrappers (`wgpu` / `Vello`) onto iPadOS.

use core::mem::{align_of, offset_of, size_of};

use crate::{InkRibbonVertex, InkVertex, StampInstance};

/// Fixed-function geometry blending mode for ribbon, full-vertex, and stamp draws.
///
/// Discriminants match Swift `InkBlend` (`apple/InkForgeApp/Metal/PipelineLibrary.swift`).
/// Exact layout: 4 bytes, 4-byte aligned (`#[repr(u32)]`).
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DrawBlendMode {
    SourceOver = 0,
    Maximum = 1,
    DestinationOut = 2,
}

/// Texture compositing mode for combining the isolated active stroke onto the base page.
///
/// Discriminants match Swift `InkCompositeMode` (`PipelineLibrary.swift`) and Metal
/// `InkCompositeMode` (`ShaderTypes.h`).
/// Exact layout: 4 bytes, 4-byte aligned (`#[repr(u32)]`).
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompositeMode {
    SourceOver = 0,
    Multiply = 1,
    Erase = 2,
    Screen = 3,
}

/// Per-frame viewport camera and surface orientation descriptor.
///
/// Coordinates are in page points with the Y axis pointing downward.
/// Exact layout: 24 bytes, 4-byte aligned, zero implicit padding.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ViewportCamera {
    /// X coordinate of the visible area's top-left corner in page points (Y down).
    pub pan_x: f32,
    /// Y coordinate of the visible area's top-left corner in page points (Y down).
    pub pan_y: f32,
    /// Drawable pixels per page point, including display scale.
    pub zoom_scale: f32,
    /// Render target width in drawable pixels.
    pub viewport_w_px: u32,
    /// Render target height in drawable pixels.
    pub viewport_h_px: u32,
    /// Android `SurfaceFlinger` pre-rotation / iPad orientation in degrees (`0`, `90`, `180`, `270`).
    pub display_rotation_deg: u16,
    /// Explicit trailing padding for 4-byte C-ABI alignment and determinism (must be `0`).
    pub reserved: u16,
}

// Compile-time ABI layout locks for render backend types.
const _: () = assert!(size_of::<DrawBlendMode>() == 4);
const _: () = assert!(align_of::<DrawBlendMode>() == 4);
const _: () = assert!(DrawBlendMode::SourceOver as u32 == 0);
const _: () = assert!(DrawBlendMode::Maximum as u32 == 1);
const _: () = assert!(DrawBlendMode::DestinationOut as u32 == 2);

const _: () = assert!(size_of::<CompositeMode>() == 4);
const _: () = assert!(align_of::<CompositeMode>() == 4);
const _: () = assert!(CompositeMode::SourceOver as u32 == 0);
const _: () = assert!(CompositeMode::Multiply as u32 == 1);
const _: () = assert!(CompositeMode::Erase as u32 == 2);
const _: () = assert!(CompositeMode::Screen as u32 == 3);

const _: () = assert!(size_of::<ViewportCamera>() == 24);
const _: () = assert!(align_of::<ViewportCamera>() == 4);
const _: () = assert!(offset_of!(ViewportCamera, pan_x) == 0);
const _: () = assert!(offset_of!(ViewportCamera, pan_y) == 4);
const _: () = assert!(offset_of!(ViewportCamera, zoom_scale) == 8);
const _: () = assert!(offset_of!(ViewportCamera, viewport_w_px) == 12);
const _: () = assert!(offset_of!(ViewportCamera, viewport_h_px) == 16);
const _: () = assert!(offset_of!(ViewportCamera, display_rotation_deg) == 20);
const _: () = assert!(offset_of!(ViewportCamera, reserved) == 22);

/// Platform-independent canvas render backend sharing identical GPU buffer layouts
/// (`InkRibbonVertex`, `InkVertex`, `StampInstance`) across Metal 3, Android GLES 3.2,
/// and Windows `ink-sandbox`.
pub trait CanvasRenderBackend {
    type BufferHandle: Copy;
    type TextureHandle: Copy;
    type Error;

    fn begin_frame(&mut self, camera: &ViewportCamera) -> Result<(), Self::Error>;

    fn upload_ribbon_vertices(
        &mut self,
        slot: usize,
        verts: &[InkRibbonVertex],
    ) -> Result<Self::BufferHandle, Self::Error>;

    fn upload_full_vertices(
        &mut self,
        slot: usize,
        verts: &[InkVertex],
    ) -> Result<Self::BufferHandle, Self::Error>;

    fn upload_stamp_instances(
        &mut self,
        slot: usize,
        stamps: &[StampInstance],
    ) -> Result<Self::BufferHandle, Self::Error>;

    fn draw_ribbon(
        &mut self,
        buf: Self::BufferHandle,
        offset: u32,
        count: u32,
        blend: DrawBlendMode,
    ) -> Result<(), Self::Error>;

    fn draw_full(
        &mut self,
        buf: Self::BufferHandle,
        offset: u32,
        count: u32,
        blend: DrawBlendMode,
    ) -> Result<(), Self::Error>;

    /// Draws `count` [`StampInstance`] entries starting at `offset`.
    ///
    /// `largest_radii` (`[rx, ry]` in page points) lets backends pick between point-sprite and
    /// instanced-quad stamp pipelines (matching Metal `InkShader.stamp`).
    fn draw_stamps(
        &mut self,
        buf: Self::BufferHandle,
        offset: u32,
        count: u32,
        largest_radii: [f32; 2],
        tex: Option<Self::TextureHandle>,
        blend: DrawBlendMode,
    ) -> Result<(), Self::Error>;

    /// Composites the isolated active stroke over `base` in one pass.
    ///
    /// `active_opacity` scales the active stroke layer (normally `1.0`, matching
    /// `StrokeStyleUniforms.activeOpacity`). Dark mode belongs to the T-016 paper/ink
    /// shader and is intentionally outside this contract.
    fn composite_dual_layer(
        &mut self,
        base: Self::TextureHandle,
        active: Option<Self::TextureHandle>,
        blend: CompositeMode,
        active_opacity: f32,
    ) -> Result<(), Self::Error>;

    /// Submits the frame for minimum glass latency (iPadOS `UIUpdateLink` /
    /// Android `ASurfaceTransaction` front-buffer).
    fn present_low_latency(&mut self) -> Result<(), Self::Error>;
}
