use core::mem::{align_of, offset_of, size_of};

use ink_contracts::{
    pack_premul_rgba8, CanvasRenderBackend, CompositeMode, DrawBlendMode, InkRibbonVertex,
    InkVertex, StampInstance, ViewportCamera, ABI_VERSION,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Buf(usize, u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Tex(u32);

#[derive(Debug, Clone, PartialEq, Eq)]
enum ErrKind {
    NoFrame,
    BadSlot(usize),
    OutOfBounds(u32, u32, u32),
}

#[derive(Debug, Clone, PartialEq)]
enum Call {
    Begin(ViewportCamera),
    UpRibbon(usize, usize, Buf),
    UpFull(usize, usize, Buf),
    UpStamps(usize, usize, Buf),
    Ribbon(Buf, u32, u32, DrawBlendMode),
    Full(Buf, u32, u32, DrawBlendMode),
    Stamps(Buf, u32, u32, [f32; 2], Option<Tex>, DrawBlendMode),
    Composite(Tex, Option<Tex>, CompositeMode, f32),
    Present,
}

#[derive(Default)]
struct Mock {
    in_frame: bool,
    next_id: u32,
    lens: Vec<(Buf, u32)>,
    calls: Vec<Call>,
}

impl Mock {
    fn alloc(&mut self, slot: usize, count: usize) -> Result<Buf, ErrKind> {
        if slot >= 3 {
            return Err(ErrKind::BadSlot(slot));
        }
        self.next_id += 1;
        let buf = Buf(slot, self.next_id);
        let len = u32::try_from(count).unwrap_or(u32::MAX);
        self.lens.push((buf, len));
        Ok(buf)
    }

    fn check_draw(&self, buf: Buf, off: u32, n: u32) -> Result<(), ErrKind> {
        if !self.in_frame {
            return Err(ErrKind::NoFrame);
        }
        let len = self.lens.iter().find_map(|&(b, l)| (b == buf).then_some(l));
        let len = len.unwrap_or(0);
        if off.saturating_add(n) > len {
            return Err(ErrKind::OutOfBounds(off, n, len));
        }
        Ok(())
    }
}

impl CanvasRenderBackend for Mock {
    type BufferHandle = Buf;
    type TextureHandle = Tex;
    type Error = ErrKind;

    fn begin_frame(&mut self, cam: &ViewportCamera) -> Result<(), ErrKind> {
        self.in_frame = true;
        self.calls.push(Call::Begin(*cam));
        Ok(())
    }

    fn upload_ribbon_vertices(&mut self, s: usize, v: &[InkRibbonVertex]) -> Result<Buf, ErrKind> {
        let b = self.alloc(s, v.len())?;
        self.calls.push(Call::UpRibbon(s, v.len(), b));
        Ok(b)
    }

    fn upload_full_vertices(&mut self, s: usize, v: &[InkVertex]) -> Result<Buf, ErrKind> {
        let b = self.alloc(s, v.len())?;
        self.calls.push(Call::UpFull(s, v.len(), b));
        Ok(b)
    }

    fn upload_stamp_instances(&mut self, s: usize, v: &[StampInstance]) -> Result<Buf, ErrKind> {
        let b = self.alloc(s, v.len())?;
        self.calls.push(Call::UpStamps(s, v.len(), b));
        Ok(b)
    }

    fn draw_ribbon(&mut self, b: Buf, o: u32, n: u32, m: DrawBlendMode) -> Result<(), ErrKind> {
        self.check_draw(b, o, n)?;
        self.calls.push(Call::Ribbon(b, o, n, m));
        Ok(())
    }

    fn draw_full(&mut self, b: Buf, o: u32, n: u32, m: DrawBlendMode) -> Result<(), ErrKind> {
        self.check_draw(b, o, n)?;
        self.calls.push(Call::Full(b, o, n, m));
        Ok(())
    }

    fn draw_stamps(
        &mut self,
        buf: Buf,
        off: u32,
        cnt: u32,
        radii: [f32; 2],
        tex: Option<Tex>,
        blend: DrawBlendMode,
    ) -> Result<(), ErrKind> {
        self.check_draw(buf, off, cnt)?;
        self.calls
            .push(Call::Stamps(buf, off, cnt, radii, tex, blend));
        Ok(())
    }

    fn composite_dual_layer(
        &mut self,
        base: Tex,
        active: Option<Tex>,
        blend: CompositeMode,
        opacity: f32,
    ) -> Result<(), ErrKind> {
        if !self.in_frame {
            return Err(ErrKind::NoFrame);
        }
        self.calls
            .push(Call::Composite(base, active, blend, opacity));
        Ok(())
    }

    fn present_low_latency(&mut self) -> Result<(), ErrKind> {
        if !self.in_frame {
            return Err(ErrKind::NoFrame);
        }
        self.in_frame = false;
        self.calls.push(Call::Present);
        Ok(())
    }
}

fn check_layout<T>(size: usize, align: usize) {
    assert_eq!((size_of::<T>(), align_of::<T>()), (size, align));
}

#[test]
fn layouts_and_enum_values_are_locked() {
    assert_eq!(ABI_VERSION, 1);
    check_layout::<InkVertex>(56, 4);
    check_layout::<InkRibbonVertex>(24, 4);
    check_layout::<StampInstance>(32, 4);
    check_layout::<DrawBlendMode>(4, 4);
    check_layout::<CompositeMode>(4, 4);
    check_layout::<ViewportCamera>(24, 4);

    assert_eq!(DrawBlendMode::SourceOver as u32, 0);
    assert_eq!(DrawBlendMode::Maximum as u32, 1);
    assert_eq!(DrawBlendMode::DestinationOut as u32, 2);

    assert_eq!(CompositeMode::SourceOver as u32, 0);
    assert_eq!(CompositeMode::Multiply as u32, 1);
    assert_eq!(CompositeMode::Erase as u32, 2);
    assert_eq!(CompositeMode::Screen as u32, 3);

    assert_eq!(offset_of!(ViewportCamera, pan_x), 0);
    assert_eq!(offset_of!(ViewportCamera, pan_y), 4);
    assert_eq!(offset_of!(ViewportCamera, zoom_scale), 8);
    assert_eq!(offset_of!(ViewportCamera, viewport_w_px), 12);
    assert_eq!(offset_of!(ViewportCamera, viewport_h_px), 16);
    assert_eq!(offset_of!(ViewportCamera, display_rotation_deg), 20);
    assert_eq!(offset_of!(ViewportCamera, reserved), 22);
    assert_eq!(ViewportCamera::default().reserved, 0);
}

fn run_frame<B: CanvasRenderBackend>(
    b: &mut B,
    cam: &ViewportCamera,
    tex: (B::TextureHandle, B::TextureHandle, B::TextureHandle),
) -> Result<(), B::Error> {
    let mut ribbon = [InkRibbonVertex::default(); 3];
    ribbon[0].rgba_packed = pack_premul_rgba8(10, 20, 30, 255);
    let full = [InkVertex::default(); 3];
    let stamps = [StampInstance::default(); 2];

    b.begin_frame(cam)?;
    let r = b.upload_ribbon_vertices(0, &ribbon)?;
    let f = b.upload_full_vertices(1, &full)?;
    let s = b.upload_stamp_instances(2, &stamps)?;
    b.draw_ribbon(r, 0, 3, DrawBlendMode::SourceOver)?;
    b.draw_full(f, 0, 3, DrawBlendMode::DestinationOut)?;
    b.draw_stamps(s, 1, 1, [4.0, 2.5], Some(tex.0), DrawBlendMode::Maximum)?;
    b.composite_dual_layer(tex.1, Some(tex.2), CompositeMode::Multiply, 0.85)?;
    b.composite_dual_layer(tex.1, None, CompositeMode::Screen, 1.0)?;
    b.present_low_latency()
}

#[test]
fn mock_backend_exercises_all_methods_and_errors() {
    let mut m = Mock::default();
    let cam = ViewportCamera {
        pan_x: 12.5,
        pan_y: -4.0,
        zoom_scale: 2.0,
        viewport_w_px: 2388,
        viewport_h_px: 1668,
        display_rotation_deg: 90,
        reserved: 0,
    };
    let (brush, base, active) = (Tex(10), Tex(20), Tex(21));
    run_frame(&mut m, &cam, (brush, base, active)).expect("mock frame");

    assert!(!m.in_frame);
    let expected = vec![
        Call::Begin(cam),
        Call::UpRibbon(0, 3, Buf(0, 1)),
        Call::UpFull(1, 3, Buf(1, 2)),
        Call::UpStamps(2, 2, Buf(2, 3)),
        Call::Ribbon(Buf(0, 1), 0, 3, DrawBlendMode::SourceOver),
        Call::Full(Buf(1, 2), 0, 3, DrawBlendMode::DestinationOut),
        Call::Stamps(
            Buf(2, 3),
            1,
            1,
            [4.0, 2.5],
            Some(brush),
            DrawBlendMode::Maximum,
        ),
        Call::Composite(base, Some(active), CompositeMode::Multiply, 0.85),
        Call::Composite(base, None, CompositeMode::Screen, 1.0),
        Call::Present,
    ];
    assert_eq!(m.calls, expected);

    assert_eq!(m.present_low_latency(), Err(ErrKind::NoFrame));
    assert_eq!(m.upload_ribbon_vertices(3, &[]), Err(ErrKind::BadSlot(3)));
    m.begin_frame(&ViewportCamera::default()).expect("begin");
    let buf = m
        .upload_stamp_instances(0, &[StampInstance::default(); 2])
        .expect("up");
    assert_eq!(
        m.draw_stamps(buf, 1, 2, [2.0, 2.0], None, DrawBlendMode::SourceOver),
        Err(ErrKind::OutOfBounds(1, 2, 2))
    );
}
