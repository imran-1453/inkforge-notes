use super::{PaperTemplateSpec, TemplateStyle as Style, VectorPrimitive as Shape};

/// Interpolate sRGB channels toward warm cream, retaining the paper's opacity.
#[must_use]
pub fn blend_paper_warmth_rgba(base_rgba: u32, warmth_0_to_1: f32) -> u32 {
    if warmth_0_to_1.is_nan() {
        return base_rgba;
    }
    let t = warmth_0_to_1.clamp(0.0, 1.0);
    let mut channels = base_rgba.to_be_bytes();
    for (channel, target) in channels.iter_mut().zip([255., 254., 234.]) {
        let base = f32::from(*channel);
        *channel = (base + (target - base) * t).round() as u8;
    }
    u32::from_be_bytes(channels)
}

type Bounds = [f32; 4]; // left, top, right, bottom
type Pen = (u32, f32);

struct Canvas {
    shapes: Vec<Shape>,
    step: f32,
    primary: Pen,
    accent: Pen,
}

/// Generate page-space geometry in points, starting with a full-page background.
/// Cap each axis at 16k steps. For dense 2D patterns increase the pitch until
/// the full drawing fits in 131,072 primitives, including clipped border cells.
#[must_use]
pub fn generate_template_primitives(spec: &PaperTemplateSpec) -> Vec<Shape> {
    let (w, h) = spec.paper_size.dimensions_pt(spec.orientation);
    let shapes = vec![Shape::FillRect {
        x: 0.,
        y: 0.,
        w,
        h,
        rgba: spec.background_rgba,
    }];
    let [left, top, right, bottom] = spec.margins_pt.map(|m| m.max(0.0));
    let area = [left, top, w - right, h - bottom];
    let (width, height) = (area[2] - left, area[3] - top);
    if width < 0.01 || height < 0.01 || spec.style == Style::Blank {
        return shapes;
    }
    let positive = |v: f32, default: f32| if v.is_finite() && v > 0. { v } else { default };
    let mut step = positive(spec.spacing_pt, 22.68).clamp(width.max(height) / 16_000., 14_400.);
    if matches!(spec.style, Style::DotGrid | Style::HexGrid) {
        let factor = if spec.style == Style::DotGrid { 1. } else { 3. };
        while factor * (width / step + 3.) * (height / step + 3.) >= 131_072. {
            step *= 2.;
        }
    }
    let mut canvas = Canvas {
        shapes,
        step,
        primary: (
            spec.primary_line_rgba,
            positive(spec.line_width_pt, 0.5).min(step),
        ),
        accent: (spec.accent_line_rgba, 1.),
    };
    canvas.draw(spec.style, area);
    canvas.shapes
}

fn ticks(start: f32, end: f32, step: f32) -> impl Iterator<Item = f32> {
    (1..=((end - start) / step) as usize)
        .map(move |i| start + i as f32 * step)
        .take_while(move |&p| p < end)
}

impl Canvas {
    fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, (rgba, width_pt): Pen) {
        self.shapes.push(Shape::Line {
            x0,
            y0,
            x1,
            y1,
            width_pt,
            rgba,
        });
    }

    fn frame(&mut self, x: f32, y: f32, w: f32, h: f32, width_pt: f32) {
        self.shapes.push(Shape::StrokeRect {
            x,
            y,
            w,
            h,
            width_pt,
            rgba: self.accent.0,
        });
    }

    fn rules(&mut self, [left, top, right, bottom]: Bounds, grid: bool) {
        for y in ticks(top, bottom, self.step) {
            self.line(left, y, right, y, self.primary);
        }
        if grid {
            for x in ticks(left, right, self.step) {
                self.line(x, top, x, bottom, self.primary);
            }
        }
    }

    fn draw(&mut self, style: Style, area: Bounds) {
        let [left, top, right, bottom] = area;
        let (w, h) = (right - left, bottom - top);
        match style {
            Style::Blank => (),
            Style::Ruled | Style::Grid | Style::CollegeRule => {
                self.rules(area, style == Style::Grid);
                if style == Style::CollegeRule {
                    let x = left + w * 0.12;
                    self.line(x, top, x, bottom, self.accent);
                }
            }
            Style::DotGrid => {
                let radius_pt = self.primary.1.min(self.step * 0.4);
                for cy in ticks(top, bottom - radius_pt, self.step) {
                    for cx in ticks(left, right - radius_pt, self.step) {
                        self.shapes.push(Shape::Dot {
                            cx,
                            cy,
                            radius_pt,
                            rgba: self.primary.0,
                        });
                    }
                }
            }
            Style::CornellRuled | Style::CornellGrid => {
                let header = top + 0.10 * h;
                let summary = bottom - 0.15 * h;
                let cue = left + 0.28 * w;
                self.line(left, header, right, header, self.accent);
                self.line(left, summary, right, summary, self.accent);
                self.line(cue, header, cue, summary, self.accent);
                self.rules([cue, header, right, summary], style == Style::CornellGrid);
            }
            Style::McKinsey => {
                let header = h * 0.12;
                self.frame(left, top, w, header, 1.5);
                self.draw(Style::ThreeColumn, [left, top + header, right, bottom]);
            }
            Style::SingleColumnMargin
            | Style::TwoColumnEqual
            | Style::TwoColumnLeft
            | Style::ThreeColumn => {
                let dividers: &[f32] = match style {
                    Style::SingleColumnMargin => &[0.18],
                    Style::TwoColumnEqual => &[0.5],
                    Style::TwoColumnLeft => &[1. / 3.],
                    _ => &[1. / 3., 2. / 3.],
                };
                self.rules(area, false);
                for fraction in dividers {
                    let x = left + w * fraction;
                    self.line(x, top, x, bottom, self.accent);
                }
            }
            Style::MusicStaff => {
                let mut y = top;
                while y + 24. <= bottom {
                    for i in 0..5 {
                        let row = y + i as f32 * 6.;
                        self.line(left, row, right, row, self.primary);
                    }
                    for x in [left, right] {
                        self.line(x, y, x, y + 24., self.primary);
                    }
                    y += 60.;
                }
            }
            Style::IsometricGrid => self.isometric(area),
            Style::HexGrid => self.hexagons(area),
            Style::EbbinghausReview => self.review(area),
        }
    }

    // Intersect a segment's parameter interval with both axes of the writing area.
    fn clipped(&mut self, [left, top, right, bottom]: Bounds, x: f32, y: f32, dx: f32, dy: f32) {
        let (mut first, mut last) = (0_f32, 1_f32);
        for (start, delta, min, max) in [(x, dx, left, right), (y, dy, top, bottom)] {
            if delta == 0. {
                if start < min || start > max {
                    return;
                }
                continue;
            }
            let from = (min - start) / delta;
            let to = (max - start) / delta;
            first = first.max(from.min(to));
            last = last.min(from.max(to));
        }
        if first < last {
            self.line(
                (x + first * dx).clamp(left, right),
                (y + first * dy).clamp(top, bottom),
                (x + last * dx).clamp(left, right),
                (y + last * dy).clamp(top, bottom),
                self.primary,
            );
        }
    }

    fn isometric(&mut self, area: Bounds) {
        let [left, top, right, bottom] = area;
        let width = right - left;
        let rise = width / 3_f32.sqrt();
        for x in ticks(left, right, self.step * 3_f32.sqrt() / 2.) {
            self.line(x, top, x, bottom, self.primary);
        }
        let rows = ((bottom - top) / self.step).ceil() as i32;
        let extra = (rise / self.step).ceil() as i32;
        for i in -extra..=rows + extra {
            let y = top + i as f32 * self.step;
            self.clipped(area, left, y, width, rise);
            self.clipped(area, left, y, width, -rise);
        }
    }

    fn hexagons(&mut self, area: Bounds) {
        let [left, top, right, bottom] = area;
        let radius = self.step;
        let dx = 1.5 * radius;
        let dy = 3_f32.sqrt() * radius;
        // Each cell owns its top edge and both right edges. Neighbors supply
        // the other three, avoiding duplicate strokes with translucent inks.
        for col in -1..=((right - left) / dx) as i32 {
            let x = left + radius / 2. + col as f32 * dx;
            let offset = if col % 2 == 0 { 0. } else { dy / 2. };
            for row in -1..=((bottom - top) / dy) as i32 {
                let y = top + offset + row as f32 * dy;
                self.clipped(area, x, y, radius, 0.);
                self.clipped(area, x + radius, y, radius / 2., dy / 2.);
                self.clipped(area, x + radius, y + dy, radius / 2., -dy / 2.);
            }
        }
    }

    fn review(&mut self, [left, top, right, bottom]: Bounds) {
        let header = top + 0.10 * (bottom - top);
        let divider = right - 0.2 * (right - left);
        self.line(left, header, right, header, self.accent);
        self.line(divider, top, divider, bottom, self.accent);
        self.rules([left, header, divider, bottom], false);
        let row = (bottom - header) / 6.;
        let size = 14_f32.min(row * 0.5).min((right - divider) / 3.);
        let x = divider + size * 0.25;
        for (i, days) in ["1", "2", "4", "7", "15", "30"].iter().enumerate() {
            let y = header + (i as f32 + 0.5) * row - size / 2.;
            self.frame(x, y, size, size, 1.);
            for (j, digit) in days.bytes().enumerate() {
                self.digit(digit, x + (1.35 + j as f32 * 0.65) * size, y, size);
            }
        }
    }

    // Seven-segment labels keep review intervals visible without embedded fonts.
    fn digit(&mut self, digit: u8, x: f32, y: f32, size: f32) {
        let mask = match digit {
            b'0' => 0x3f,
            b'1' => 0x06,
            b'2' => 0x5b,
            b'3' => 0x4f,
            b'4' => 0x66,
            b'5' => 0x6d,
            b'7' => 0x07,
            _ => return,
        };
        let half = size / 2.;
        let segments = [
            (0., 0., 1., 0.),
            (1., 0., 1., 1.),
            (1., 1., 1., 2.),
            (0., 2., 1., 2.),
            (0., 1., 0., 2.),
            (0., 0., 0., 1.),
            (0., 1., 1., 1.),
        ];
        for (i, (a, b, c, d)) in segments.into_iter().enumerate() {
            if mask & (1 << i) != 0 {
                self.line(
                    x + a * half,
                    y + b * half,
                    x + c * half,
                    y + d * half,
                    self.accent,
                );
            }
        }
    }
}
