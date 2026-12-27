use core::mem::{align_of, offset_of, size_of};

use ink_contracts::{
    pack_premul_rgba8, BlendMode, CanvasRenderBackend, InkRibbonVertex, InkVertex, StampInstance,
    ViewportCamera, ABI_VERSION,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MockBufferHandle {
    slot: usize,
    id: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MockTextureHandle(u32);

#[derive(Debug, Clone, PartialEq, Eq)]
enum MockRenderError {
    FrameNotStarted,
    InvalidSlot { slot: usize, max_slots: usize },
    InvalidBufferHandle(MockBufferHandle),
    DrawOutOfBounds { offset: u32, count: u32, len: u32 },
}

#[derive(Debug, Clone, PartialEq)]
enum RecordedCall {
    BeginFrame(ViewportCamera),
    UploadRibbon {
        slot: usize,
        count: usize,
        handle: MockBufferHandle,
    },
    UploadFull {
        slot: usize,
        count: usize,
        handle: MockBufferHandle,
    },
    UploadStamps {
        slot: usize,
        count: usize,
        handle: MockBufferHandle,
    },
    DrawRibbon {
        buf: MockBufferHandle,
        offset: u32,
        count: u32,
        blend: BlendMode,
    },
    DrawStamps {
        buf: MockBufferHandle,
        count: u32,
        tex: Option<MockTextureHandle>,
        blend: BlendMode,
    },
    CompositeDualLayer {
        base: MockTextureHandle,
        active: Option<MockTextureHandle>,
        blend: BlendMode,
        dark_mode_strength: f32,
    },
    PresentLowLatency,
}

struct MockRenderBackend {
    max_slots: usize,
    in_frame: bool,
    next_buffer_id: u32,
    buffer_lengths: Vec<(MockBufferHandle, u32)>,
    calls: Vec<RecordedCall>,
}

impl MockRenderBackend {
    fn new(max_slots: usize) -> Self {
        Self {
            max_slots,
            in_frame: false,
            next_buffer_id: 1,
            buffer_lengths: Vec::new(),
            calls: Vec::new(),
        }
    }

    fn allocate_handle(
        &mut self,
        slot: usize,
        count: usize,
    ) -> Result<MockBufferHandle, MockRenderError> {
        if slot >= self.max_slots {
            return Err(MockRenderError::InvalidSlot {
                slot,
                max_slots: self.max_slots,
            });
        }
        let handle = MockBufferHandle {
            slot,
            id: self.next_buffer_id,
        };
        self.next_buffer_id += 1;
        let len = u32::try_from(count).unwrap_or(u32::MAX);
        self.buffer_lengths.push((handle, len));
        Ok(handle)
    }

    fn lookup_len(&self, handle: MockBufferHandle) -> Result<u32, MockRenderError> {
        self.buffer_lengths
            .iter()
            .find_map(|(stored, len)| (*stored == handle).then_some(*len))
            .ok_or(MockRenderError::InvalidBufferHandle(handle))
    }
}

impl CanvasRenderBackend for MockRenderBackend {
    type BufferHandle = MockBufferHandle;
    type TextureHandle = MockTextureHandle;
    type Error = MockRenderError;

    fn begin_frame(&mut self, camera: &ViewportCamera) -> Result<(), Self::Error> {
        self.in_frame = true;
        self.calls.push(RecordedCall::BeginFrame(*camera));
        Ok(())
    }

    fn upload_ribbon_vertices(
        &mut self,
        slot: usize,
        verts: &[InkRibbonVertex],
    ) -> Result<Self::BufferHandle, Self::Error> {
        let handle = self.allocate_handle(slot, verts.len())?;
        self.calls.push(RecordedCall::UploadRibbon {
            slot,
            count: verts.len(),
            handle,
        });
        Ok(handle)
    }

    fn upload_full_vertices(
        &mut self,
        slot: usize,
        verts: &[InkVertex],
    ) -> Result<Self::BufferHandle, Self::Error> {
        let handle = self.allocate_handle(slot, verts.len())?;
        self.calls.push(RecordedCall::UploadFull {
            slot,
            count: verts.len(),
            handle,
        });
        Ok(handle)
    }

    fn upload_stamp_instances(
        &mut self,
        slot: usize,
        stamps: &[StampInstance],
    ) -> Result<Self::BufferHandle, Self::Error> {
        let handle = self.allocate_handle(slot, stamps.len())?;
        self.calls.push(RecordedCall::UploadStamps {
            slot,
            count: stamps.len(),
            handle,
        });
        Ok(handle)
    }

    fn draw_ribbon(
        &mut self,
        buf: Self::BufferHandle,
        offset: u32,
        count: u32,
        blend: BlendMode,
    ) -> Result<(), Self::Error> {
        if !self.in_frame {
            return Err(MockRenderError::FrameNotStarted);
        }
        let len = self.lookup_len(buf)?;
        if offset.saturating_add(count) > len {
            return Err(MockRenderError::DrawOutOfBounds { offset, count, len });
        }
        self.calls.push(RecordedCall::DrawRibbon {
            buf,
            offset,
            count,
            blend,
        });
        Ok(())
    }

    fn draw_stamps(
        &mut self,
        buf: Self::BufferHandle,
        count: u32,
        tex: Option<Self::TextureHandle>,
        blend: BlendMode,
    ) -> Result<(), Self::Error> {
        if !self.in_frame {
            return Err(MockRenderError::FrameNotStarted);
        }
        let len = self.lookup_len(buf)?;
        if count > len {
            return Err(MockRenderError::DrawOutOfBounds {
                offset: 0,
                count,
                len,
            });
        }
        self.calls.push(RecordedCall::DrawStamps {
            buf,
            count,
            tex,
            blend,
        });
        Ok(())
    }

    fn composite_dual_layer(
        &mut self,
        base: Self::TextureHandle,
        active: Option<Self::TextureHandle>,
        blend: BlendMode,
        dark_mode_strength: f32,
    ) -> Result<(), Self::Error> {
        if !self.in_frame {
            return Err(MockRenderError::FrameNotStarted);
        }
        self.calls.push(RecordedCall::CompositeDualLayer {
            base,
            active,
            blend,
            dark_mode_strength,
        });
        Ok(())
    }

    fn present_low_latency(&mut self) -> Result<(), Self::Error> {
        if !self.in_frame {
            return Err(MockRenderError::FrameNotStarted);
        }
        self.in_frame = false;
        self.calls.push(RecordedCall::PresentLowLatency);
        Ok(())
    }
}

struct FrameInputs<'a, T> {
    camera: &'a ViewportCamera,
    ribbon: &'a [InkRibbonVertex],
    full: &'a [InkVertex],
    stamps: &'a [StampInstance],
    brush_tex: T,
    base_tex: T,
    active_tex: T,
}

fn run_generic_frame<B: CanvasRenderBackend>(
    backend: &mut B,
    inputs: &FrameInputs<'_, B::TextureHandle>,
) -> Result<(), B::Error> {
    backend.begin_frame(inputs.camera)?;
    let ribbon_buf = backend.upload_ribbon_vertices(0, inputs.ribbon)?;
    let full_buf = backend.upload_full_vertices(1, inputs.full)?;
    let stamp_buf = backend.upload_stamp_instances(2, inputs.stamps)?;

    backend.draw_ribbon(
        ribbon_buf,
        0,
        u32::try_from(inputs.ribbon.len()).unwrap_or(0),
        BlendMode::SourceOver,
    )?;
    backend.draw_ribbon(
        full_buf,
        0,
        u32::try_from(inputs.full.len()).unwrap_or(0),
        BlendMode::DestinationOut,
    )?;
    backend.draw_stamps(
        stamp_buf,
        u32::try_from(inputs.stamps.len()).unwrap_or(0),
        Some(inputs.brush_tex),
        BlendMode::SourceOver,
    )?;
    backend.draw_stamps(stamp_buf, 1, None, BlendMode::Multiply)?;
    backend.composite_dual_layer(
        inputs.base_tex,
        Some(inputs.active_tex),
        BlendMode::Multiply,
        0.5,
    )?;
    backend.composite_dual_layer(inputs.base_tex, None, BlendMode::SourceOver, 0.0)?;
    backend.present_low_latency()
}

#[test]
fn existing_gpu_abi_layouts_and_version_are_unchanged() {
    assert_eq!(ABI_VERSION, 1);

    assert_eq!(size_of::<InkVertex>(), 56);
    assert_eq!(align_of::<InkVertex>(), 4);

    assert_eq!(size_of::<InkRibbonVertex>(), 24);
    assert_eq!(align_of::<InkRibbonVertex>(), 4);

    assert_eq!(size_of::<StampInstance>(), 32);
    assert_eq!(align_of::<StampInstance>(), 4);
}

#[test]
fn render_backend_repr_c_layouts_and_padding_are_locked() {
    assert_eq!(size_of::<BlendMode>(), 4);
    assert_eq!(align_of::<BlendMode>(), 4);
    assert_eq!(BlendMode::SourceOver as u32, 0);
    assert_eq!(BlendMode::Multiply as u32, 1);
    assert_eq!(BlendMode::DestinationOut as u32, 2);

    assert_eq!(size_of::<ViewportCamera>(), 24);
    assert_eq!(align_of::<ViewportCamera>(), 4);
    assert_eq!(offset_of!(ViewportCamera, pan_x), 0);
    assert_eq!(offset_of!(ViewportCamera, pan_y), 4);
    assert_eq!(offset_of!(ViewportCamera, zoom_scale), 8);
    assert_eq!(offset_of!(ViewportCamera, viewport_w_px), 12);
    assert_eq!(offset_of!(ViewportCamera, viewport_h_px), 16);
    assert_eq!(offset_of!(ViewportCamera, display_rotation_deg), 20);
    assert_eq!(offset_of!(ViewportCamera, reserved), 22);

    let default_cam = ViewportCamera::default();
    assert_eq!(default_cam.reserved, 0);
}

fn sample_ribbon() -> [InkRibbonVertex; 3] {
    let color = pack_premul_rgba8(10, 20, 30, 255);
    [
        InkRibbonVertex {
            pos: [0.0, 0.0],
            rgba_packed: color,
            edge_dist: -1.0,
            arc_length: 0.0,
            flags: 0,
        },
        InkRibbonVertex {
            pos: [10.0, 0.0],
            rgba_packed: color,
            edge_dist: 1.0,
            arc_length: 10.0,
            flags: 0,
        },
        InkRibbonVertex {
            pos: [10.0, 4.0],
            rgba_packed: color,
            edge_dist: 1.0,
            arc_length: 14.0,
            flags: 0,
        },
    ]
}

fn sample_stamps() -> [StampInstance; 2] {
    let color = pack_premul_rgba8(0, 0, 0, 204);
    [
        StampInstance {
            center: [5.0, 5.0],
            size: [3.0, 3.0],
            rotation_rad: 0.25,
            opacity: 0.8,
            rgba_packed: color,
            texture_slot_and_seed: 1,
        },
        StampInstance {
            center: [8.0, 5.0],
            size: [3.0, 3.0],
            rotation_rad: 0.5,
            opacity: 0.8,
            rgba_packed: color,
            texture_slot_and_seed: 2,
        },
    ]
}

#[test]
fn mock_backend_exercises_all_trait_methods() {
    let mut backend = MockRenderBackend::new(3);
    let camera = ViewportCamera {
        pan_x: 12.5,
        pan_y: -4.0,
        zoom_scale: 2.0,
        viewport_w_px: 2388,
        viewport_h_px: 1668,
        display_rotation_deg: 90,
        reserved: 0,
    };

    let ribbon = sample_ribbon();
    let full = [InkVertex::default(); 3];
    let stamps = sample_stamps();
    let brush_tex = MockTextureHandle(10);
    let base_tex = MockTextureHandle(20);
    let active_tex = MockTextureHandle(21);

    let inputs = FrameInputs {
        camera: &camera,
        ribbon: &ribbon,
        full: &full,
        stamps: &stamps,
        brush_tex,
        base_tex,
        active_tex,
    };
    run_generic_frame(&mut backend, &inputs).expect("full mock render pass should succeed");

    let ribbon_handle = MockBufferHandle { slot: 0, id: 1 };
    let full_handle = MockBufferHandle { slot: 1, id: 2 };
    let stamp_handle = MockBufferHandle { slot: 2, id: 3 };
    let expected = vec![
        RecordedCall::BeginFrame(camera),
        RecordedCall::UploadRibbon {
            slot: 0,
            count: 3,
            handle: ribbon_handle,
        },
        RecordedCall::UploadFull {
            slot: 1,
            count: 3,
            handle: full_handle,
        },
        RecordedCall::UploadStamps {
            slot: 2,
            count: 2,
            handle: stamp_handle,
        },
        RecordedCall::DrawRibbon {
            buf: ribbon_handle,
            offset: 0,
            count: 3,
            blend: BlendMode::SourceOver,
        },
        RecordedCall::DrawRibbon {
            buf: full_handle,
            offset: 0,
            count: 3,
            blend: BlendMode::DestinationOut,
        },
        RecordedCall::DrawStamps {
            buf: stamp_handle,
            count: 2,
            tex: Some(brush_tex),
            blend: BlendMode::SourceOver,
        },
        RecordedCall::DrawStamps {
            buf: stamp_handle,
            count: 1,
            tex: None,
            blend: BlendMode::Multiply,
        },
        RecordedCall::CompositeDualLayer {
            base: base_tex,
            active: Some(active_tex),
            blend: BlendMode::Multiply,
            dark_mode_strength: 0.5,
        },
        RecordedCall::CompositeDualLayer {
            base: base_tex,
            active: None,
            blend: BlendMode::SourceOver,
            dark_mode_strength: 0.0,
        },
        RecordedCall::PresentLowLatency,
    ];

    assert!(!backend.in_frame);
    assert_eq!(backend.calls, expected);
}

#[test]
fn mock_backend_propagates_caller_defined_errors() {
    let mut backend = MockRenderBackend::new(3);

    // Presenting before begin_frame must fail.
    assert_eq!(
        backend.present_low_latency(),
        Err(MockRenderError::FrameNotStarted)
    );

    // Uploading into an out-of-range triple-buffer slot must fail.
    let ribbon = [InkRibbonVertex::default(); 2];
    assert_eq!(
        backend.upload_ribbon_vertices(3, &ribbon),
        Err(MockRenderError::InvalidSlot {
            slot: 3,
            max_slots: 3,
        })
    );

    // Drawing with an unknown handle or out-of-bounds range must fail cleanly.
    backend
        .begin_frame(&ViewportCamera::default())
        .expect("begin_frame should succeed");

    let stale_handle = MockBufferHandle { slot: 0, id: 999 };
    assert_eq!(
        backend.draw_ribbon(stale_handle, 0, 1, BlendMode::SourceOver),
        Err(MockRenderError::InvalidBufferHandle(stale_handle))
    );

    let valid_handle = backend
        .upload_ribbon_vertices(0, &ribbon)
        .expect("upload into slot 0 should succeed");
    assert_eq!(
        backend.draw_ribbon(valid_handle, 1, 5, BlendMode::SourceOver),
        Err(MockRenderError::DrawOutOfBounds {
            offset: 1,
            count: 5,
            len: 2,
        })
    );
}
