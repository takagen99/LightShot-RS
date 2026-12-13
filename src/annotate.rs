//! Annotation shapes and the one renderer both the overlay preview and the export use, so what
//! the user sees in the selection is exactly what gets copied or saved.

use ab_glyph::{Font, FontArc, PxScale, ScaleFont, point};
use tiny_skia::{
    FillRule, IntSize, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform,
};

/// Same numbers as the `tool` property in ui/app.slint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Rectangle,
    Ellipse,
    Arrow,
    Line,
    Pen,
    Marker,
    Text,
    Pixelate,
}

impl Tool {
    pub fn from_index(i: i32) -> Tool {
        match i {
            1 => Tool::Rectangle,
            2 => Tool::Ellipse,
            3 => Tool::Arrow,
            4 => Tool::Line,
            5 => Tool::Pen,
            6 => Tool::Marker,
            7 => Tool::Text,
            8 => Tool::Pixelate,
            _ => Tool::Select,
        }
    }

    pub fn index(self) -> i32 {
        self as i32
    }

    /// Tools whose shape is a polyline of every pointer position rather than start and end.
    pub fn is_freehand(self) -> bool {
        matches!(self, Tool::Pen | Tool::Marker)
    }
}

/// One annotation, in the monitor image's pixel coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub tool: Tool,
    pub color: [u8; 3],
    /// Stroke width in image pixels; for text, the font size in image pixels.
    pub width: f32,
    pub points: Vec<(f32, f32)>,
    pub text: String,
}

impl Shape {
    /// A shape too small to see (a click without a drag) is dropped instead of committed.
    pub fn is_visible(&self) -> bool {
        match self.tool {
            Tool::Text => !self.text.trim().is_empty(),
            Tool::Pen | Tool::Marker => !self.points.is_empty(),
            _ => match (self.points.first(), self.points.last()) {
                (Some(a), Some(b)) => (a.0 - b.0).abs() >= 2.0 || (a.1 - b.1).abs() >= 2.0,
                _ => false,
            },
        }
    }
}

/// (left, top, right, bottom) in image pixels.
pub type Bounds = (f32, f32, f32, f32);

impl Shape {
    /// The box the shape occupies (stroke width not included). Text needs the font to measure.
    pub fn bounds(&self, font: Option<&FontArc>) -> Option<Bounds> {
        let first = *self.points.first()?;
        if self.tool == Tool::Text {
            let (w, h) = font.map_or((0.0, 0.0), |f| text_extent(f, &self.text, self.width));
            return Some((first.0, first.1, first.0 + w, first.1 + h));
        }
        let mut b = (first.0, first.1, first.0, first.1);
        for &(x, y) in &self.points[1..] {
            b = (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y));
        }
        Some(b)
    }

    /// Whether a press at `p` lands on the shape: on its stroke for outlines and lines (within
    /// `reach`), anywhere inside for text and pixelate.
    pub fn hit(&self, p: (f32, f32), reach: f32, font: Option<&FontArc>) -> bool {
        let half = match self.tool {
            Tool::Marker => self.width * 2.0,
            _ => self.width / 2.0,
        };
        let near = reach + half;
        let Some(b) = self.bounds(font) else {
            return false;
        };
        let inside = |m: f32| p.0 >= b.0 - m && p.0 <= b.2 + m && p.1 >= b.1 - m && p.1 <= b.3 + m;
        match self.tool {
            Tool::Select => false,
            Tool::Text | Tool::Pixelate => inside(reach),
            Tool::Rectangle => {
                inside(near)
                    && ((p.0 - b.0).abs() <= near
                        || (p.0 - b.2).abs() <= near
                        || (p.1 - b.1).abs() <= near
                        || (p.1 - b.3).abs() <= near)
            }
            Tool::Ellipse => {
                let (cx, cy) = ((b.0 + b.2) / 2.0, (b.1 + b.3) / 2.0);
                let (rx, ry) = (((b.2 - b.0) / 2.0).max(0.5), ((b.3 - b.1) / 2.0).max(0.5));
                let (dx, dy) = ((p.0 - cx) / rx, (p.1 - cy) / ry);
                let r = (dx * dx + dy * dy).sqrt();
                (r - 1.0).abs() * rx.min(ry) <= near
            }
            Tool::Line | Tool::Arrow | Tool::Pen | Tool::Marker => {
                if self.points.len() == 1 {
                    let q = self.points[0];
                    return ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt() <= near;
                }
                self.points.windows(2).any(|s| segment_distance(p, s[0], s[1]) <= near)
            }
        }
    }

    pub fn translated(&self, dx: f32, dy: f32) -> Shape {
        Shape { points: self.points.iter().map(|&(x, y)| (x + dx, y + dy)).collect(), ..self.clone() }
    }

    /// The shape stretched from its box `from` onto `to`. Text keeps its proportions: the font
    /// grows with the box height.
    pub fn fitted(&self, from: Bounds, to: Bounds) -> Shape {
        if self.tool == Tool::Text {
            let ratio = if from.3 - from.1 > 0.5 { (to.3 - to.1) / (from.3 - from.1) } else { 1.0 };
            return Shape {
                points: vec![(to.0, to.1)],
                width: (self.width * ratio).clamp(4.0, 400.0),
                ..self.clone()
            };
        }
        let map = |v: f32, a0: f32, a1: f32, b0: f32, b1: f32| {
            if (a1 - a0).abs() < 0.5 { b0 + (b1 - b0) / 2.0 } else { b0 + (v - a0) / (a1 - a0) * (b1 - b0) }
        };
        Shape {
            points: self
                .points
                .iter()
                .map(|&(x, y)| (map(x, from.0, from.2, to.0, to.2), map(y, from.1, from.3, to.1, to.3)))
                .collect(),
            ..self.clone()
        }
    }

    /// Lines and arrows are edited by their two end points; everything else by its box.
    pub fn has_end_points(&self) -> bool {
        matches!(self.tool, Tool::Line | Tool::Arrow)
    }
}

fn segment_distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (vx, vy) = (b.0 - a.0, b.1 - a.1);
    let len2 = vx * vx + vy * vy;
    let t = if len2 > 0.0 { (((p.0 - a.0) * vx + (p.1 - a.1) * vy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    let (cx, cy) = (a.0 + t * vx, a.1 + t * vy);
    ((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt()
}

/// Width and height of `text` drawn at `size` pixels, laid out as draw_text lays it out.
pub fn text_extent(font: &FontArc, text: &str, size: f32) -> (f32, f32) {
    let scaled = font.as_scaled(PxScale::from(size));
    let mut width: f32 = 0.0;
    let mut lines = 0;
    for line in text.lines() {
        lines += 1;
        let mut x = 0.0;
        let mut prev = None;
        for c in line.chars() {
            let id = scaled.glyph_id(c);
            if let Some(p) = prev {
                x += scaled.kern(p, id);
            }
            x += scaled.h_advance(id);
            prev = Some(id);
        }
        width = width.max(x);
    }
    let lines = lines.max(1) as f32;
    let height = lines * scaled.height() + (lines - 1.0) * scaled.line_gap();
    (width, height)
}

/// Mosaic block size in pixels for a stroke width.
pub fn pixel_block(width: f32) -> u32 {
    (width * 3.0).max(4.0) as u32
}

/// An opaque RGBA image (alpha always 255).
#[derive(Clone, Debug, PartialEq)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Canvas {
    /// Copies the area (x, y, w, h), clamped to the image. Never empty: at least 1 x 1.
    pub fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> Canvas {
        let x = x.min(self.width.saturating_sub(1));
        let y = y.min(self.height.saturating_sub(1));
        let w = w.clamp(1, self.width - x);
        let h = h.clamp(1, self.height - y);
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for row in y..y + h {
            let start = ((row * self.width + x) * 4) as usize;
            rgba.extend_from_slice(&self.rgba[start..start + (w * 4) as usize]);
        }
        Canvas { width: w, height: h, rgba }
    }
}

/// Draws `shapes` over `base`. `origin` is where `base` sits in the shapes' coordinates (the
/// selection's top-left corner on the monitor image).
pub fn render(
    base: &Canvas,
    shapes: &[&Shape],
    origin: (f32, f32),
    font: Option<&FontArc>,
) -> Canvas {
    let Some(size) = IntSize::from_wh(base.width, base.height) else {
        return base.clone();
    };
    // Opaque pixels are the same premultiplied and straight, so the bytes go in as they are.
    let Some(mut pixmap) = Pixmap::from_vec(base.rgba.clone(), size) else {
        return base.clone();
    };
    let shift = Transform::from_translate(-origin.0, -origin.1);
    for shape in shapes {
        draw(&mut pixmap, shape, origin, shift, font);
    }
    Canvas {
        width: base.width,
        height: base.height,
        rgba: pixmap.take(),
    }
}

fn paint(color: [u8; 3], alpha: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(color[0], color[1], color[2], alpha);
    p.anti_alias = true;
    p
}

fn stroke(width: f32) -> Stroke {
    Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    }
}

fn bounds(points: &[(f32, f32)]) -> Option<tiny_skia::Rect> {
    let a = *points.first()?;
    let b = *points.last()?;
    tiny_skia::Rect::from_ltrb(a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1))
}

fn draw(
    pixmap: &mut Pixmap,
    shape: &Shape,
    origin: (f32, f32),
    shift: Transform,
    font: Option<&FontArc>,
) {
    let w = shape.width;
    match shape.tool {
        Tool::Select => {}
        Tool::Rectangle => {
            if let Some(r) = bounds(&shape.points) {
                let path = PathBuilder::from_rect(r);
                let mut s = stroke(w);
                s.line_join = LineJoin::Miter;
                pixmap.stroke_path(&path, &paint(shape.color, 255), &s, shift, None);
            }
        }
        Tool::Ellipse => {
            if let Some(path) = bounds(&shape.points).and_then(PathBuilder::from_oval) {
                pixmap.stroke_path(&path, &paint(shape.color, 255), &stroke(w), shift, None);
            }
        }
        Tool::Line => {
            if let (Some(a), Some(b)) = (shape.points.first(), shape.points.last()) {
                let mut pb = PathBuilder::new();
                pb.move_to(a.0, a.1);
                pb.line_to(b.0, b.1);
                if let Some(path) = pb.finish() {
                    pixmap.stroke_path(&path, &paint(shape.color, 255), &stroke(w), shift, None);
                }
            }
        }
        Tool::Arrow => draw_arrow(pixmap, shape, shift),
        Tool::Pen => draw_polyline(pixmap, &shape.points, shape.color, 255, w, shift),
        Tool::Marker => draw_polyline(pixmap, &shape.points, shape.color, 110, w * 4.0, shift),
        Tool::Pixelate => {
            if let Some(r) = bounds(&shape.points) {
                pixelate(pixmap, r, origin, pixel_block(w));
            }
        }
        Tool::Text => {
            if let (Some(font), Some(at)) = (font, shape.points.first()) {
                let at = (at.0 - origin.0, at.1 - origin.1);
                draw_text(pixmap, font, &shape.text, at, w, shape.color);
            }
        }
    }
}

fn draw_arrow(pixmap: &mut Pixmap, shape: &Shape, shift: Transform) {
    let (Some(&a), Some(&b)) = (shape.points.first(), shape.points.last()) else {
        return;
    };
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1.0 {
        return;
    }
    let (ux, uy) = (dx / len, dy / len);
    let head = (shape.width * 4.0).max(12.0).min(len);
    let half = head * 0.5;
    // The shaft stops inside the head so its round cap doesn't poke out of the tip.
    let base = (b.0 - ux * head, b.1 - uy * head);
    let mut shaft = PathBuilder::new();
    shaft.move_to(a.0, a.1);
    shaft.line_to(base.0 + ux * half * 0.5, base.1 + uy * half * 0.5);
    let p = paint(shape.color, 255);
    if let Some(path) = shaft.finish() {
        pixmap.stroke_path(&path, &p, &stroke(shape.width), shift, None);
    }
    let mut tip = PathBuilder::new();
    tip.move_to(b.0, b.1);
    tip.line_to(base.0 - uy * half, base.1 + ux * half);
    tip.line_to(base.0 + uy * half, base.1 - ux * half);
    tip.close();
    if let Some(path) = tip.finish() {
        pixmap.fill_path(&path, &p, FillRule::Winding, shift, None);
    }
}

fn draw_polyline(
    pixmap: &mut Pixmap,
    points: &[(f32, f32)],
    color: [u8; 3],
    alpha: u8,
    width: f32,
    shift: Transform,
) {
    let Some(&first) = points.first() else {
        return;
    };
    let p = paint(color, alpha);
    if points.len() == 1 {
        if let Some(dot) = PathBuilder::from_circle(first.0, first.1, width / 2.0) {
            pixmap.fill_path(&dot, &p, FillRule::Winding, shift, None);
        }
        return;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(first.0, first.1);
    for &(x, y) in &points[1..] {
        pb.line_to(x, y);
    }
    if let Some(path) = pb.finish() {
        pixmap.stroke_path(&path, &p, &stroke(width), shift, None);
    }
}

/// Replaces each `block` x `block` square inside `r` with its average color. Blocks are aligned
/// to the monitor image, not the selection, so moving the selection doesn't shift the mosaic.
fn pixelate(pixmap: &mut Pixmap, r: tiny_skia::Rect, origin: (f32, f32), block: u32) {
    let (pw, ph) = (pixmap.width() as i64, pixmap.height() as i64);
    let (ox, oy) = (origin.0.round() as i64, origin.1.round() as i64);
    let x0 = (r.left().round() as i64).max(ox);
    let y0 = (r.top().round() as i64).max(oy);
    let x1 = (r.right().round() as i64).min(ox + pw);
    let y1 = (r.bottom().round() as i64).min(oy + ph);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let b = block as i64;
    let data = pixmap.data_mut();
    let mut by = y0.div_euclid(b) * b;
    while by < y1 {
        let mut bx = x0.div_euclid(b) * b;
        while bx < x1 {
            let (cx0, cy0) = (bx.max(x0) - ox, by.max(y0) - oy);
            let (cx1, cy1) = ((bx + b).min(x1) - ox, (by + b).min(y1) - oy);
            let mut sum = [0u64; 3];
            let mut n = 0u64;
            for y in cy0..cy1 {
                for x in cx0..cx1 {
                    let i = ((y * pw + x) * 4) as usize;
                    sum[0] += data[i] as u64;
                    sum[1] += data[i + 1] as u64;
                    sum[2] += data[i + 2] as u64;
                    n += 1;
                }
            }
            if let (Some(r), Some(g), Some(b)) =
                (sum[0].checked_div(n), sum[1].checked_div(n), sum[2].checked_div(n))
            {
                let avg = [r as u8, g as u8, b as u8];
                for y in cy0..cy1 {
                    for x in cx0..cx1 {
                        let i = ((y * pw + x) * 4) as usize;
                        data[i..i + 3].copy_from_slice(&avg);
                    }
                }
            }
            bx += b;
        }
        by += b;
    }
}

/// Draws `text` with its top-left corner at `at` (pixmap coordinates).
fn draw_text(
    pixmap: &mut Pixmap,
    font: &FontArc,
    text: &str,
    at: (f32, f32),
    size: f32,
    color: [u8; 3],
) {
    let scale = PxScale::from(size);
    let scaled = font.as_scaled(scale);
    let (pw, ph) = (pixmap.width() as i32, pixmap.height() as i32);
    let data = pixmap.data_mut();
    let mut baseline = at.1 + scaled.ascent();
    for line in text.lines() {
        let mut x = at.0;
        let mut prev = None;
        for c in line.chars() {
            let id = scaled.glyph_id(c);
            if let Some(p) = prev {
                x += scaled.kern(p, id);
            }
            let glyph = id.with_scale_and_position(scale, point(x, baseline));
            x += scaled.h_advance(id);
            prev = Some(id);
            let Some(outline) = font.outline_glyph(glyph) else {
                continue;
            };
            let b = outline.px_bounds();
            outline.draw(|gx, gy, coverage| {
                let px = b.min.x as i32 + gx as i32;
                let py = b.min.y as i32 + gy as i32;
                if px < 0 || py < 0 || px >= pw || py >= ph {
                    return;
                }
                let a = coverage.clamp(0.0, 1.0);
                let i = ((py * pw + px) * 4) as usize;
                for (ch, &c) in color.iter().enumerate() {
                    let old = data[i + ch] as f32;
                    data[i + ch] = (old + (c as f32 - old) * a).round() as u8;
                }
            });
        }
        baseline += scaled.height() + scaled.line_gap();
    }
}

/// A system font for the text tool, or None (the tool is then hidden).
pub fn load_font() -> Option<FontArc> {
    let candidates: &[&str] = if cfg!(windows) {
        &[r"C:\Windows\Fonts\segoeui.ttf", r"C:\Windows\Fonts\arial.ttf"]
    } else {
        &[
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/opentype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
            "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
        ]
    };
    candidates.iter().find_map(|path| {
        let bytes = std::fs::read(path).ok()?;
        FontArc::try_from_vec(bytes).ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, rgb: [u8; 3]) -> Canvas {
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..w * h {
            rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
        Canvas { width: w, height: h, rgba }
    }

    fn px(c: &Canvas, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * c.width + x) * 4) as usize;
        [c.rgba[i], c.rgba[i + 1], c.rgba[i + 2], c.rgba[i + 3]]
    }

    fn shape(tool: Tool, points: Vec<(f32, f32)>) -> Shape {
        Shape { tool, color: [255, 0, 0], width: 4.0, points, text: String::new() }
    }

    #[test]
    fn crop_clamps_to_the_image() {
        let c = solid(10, 10, [1, 2, 3]);
        let out = c.crop(8, 8, 5, 5);
        assert_eq!((out.width, out.height), (2, 2));
        assert_eq!(out.rgba.len(), 16);
        let out = c.crop(20, 20, 0, 0);
        assert_eq!((out.width, out.height), (1, 1));
    }

    #[test]
    fn rectangle_is_drawn_on_its_edge_only() {
        let base = solid(40, 40, [0, 0, 0]);
        let s = shape(Tool::Rectangle, vec![(10.0, 10.0), (30.0, 30.0)]);
        let out = render(&base, &[&s], (0.0, 0.0), None);
        assert_eq!(px(&out, 10, 20), [255, 0, 0, 255]);
        assert_eq!(px(&out, 20, 20), [0, 0, 0, 255]);
        assert!(out.rgba.chunks(4).all(|p| p[3] == 255), "result stays opaque");
    }

    #[test]
    fn shapes_are_placed_relative_to_the_origin() {
        let base = solid(20, 20, [0, 0, 0]);
        let s = shape(Tool::Line, vec![(100.0, 110.0), (119.0, 110.0)]);
        let out = render(&base, &[&s], (100.0, 100.0), None);
        assert_eq!(px(&out, 10, 10), [255, 0, 0, 255]);
        assert_eq!(px(&out, 10, 2), [0, 0, 0, 255]);
    }

    #[test]
    fn pixelate_averages_each_block() {
        let mut base = solid(8, 8, [0, 0, 0]);
        // Left half white, right half black: one 8-wide block averages to mid grey.
        for y in 0..8 {
            for x in 0..4 {
                let i = ((y * 8 + x) * 4) as usize;
                base.rgba[i..i + 3].copy_from_slice(&[255, 255, 255]);
            }
        }
        let mut s = shape(Tool::Pixelate, vec![(0.0, 0.0), (8.0, 8.0)]);
        s.width = 8.0 / 3.0 + 0.01; // block of 8
        let out = render(&base, &[&s], (0.0, 0.0), None);
        assert_eq!(px(&out, 0, 0), [127, 127, 127, 255]);
        assert_eq!(px(&out, 7, 7), [127, 127, 127, 255]);
    }

    #[test]
    fn tiny_shapes_are_not_visible() {
        assert!(!shape(Tool::Rectangle, vec![(5.0, 5.0), (5.5, 5.5)]).is_visible());
        assert!(shape(Tool::Rectangle, vec![(5.0, 5.0), (9.0, 5.5)]).is_visible());
        assert!(shape(Tool::Pen, vec![(5.0, 5.0)]).is_visible());
        let mut t = shape(Tool::Text, vec![(5.0, 5.0)]);
        assert!(!t.is_visible());
        t.text = "hi".into();
        assert!(t.is_visible());
    }

    #[test]
    fn hits_strokes_not_empty_space() {
        let rect = shape(Tool::Rectangle, vec![(10.0, 10.0), (50.0, 50.0)]);
        assert!(rect.hit((10.0, 30.0), 3.0, None), "on the left edge");
        assert!(!rect.hit((30.0, 30.0), 3.0, None), "the inside stays free for drawing");
        let line = shape(Tool::Line, vec![(0.0, 0.0), (100.0, 0.0)]);
        assert!(line.hit((50.0, 4.0), 3.0, None));
        assert!(!line.hit((50.0, 10.0), 3.0, None));
        let ellipse = shape(Tool::Ellipse, vec![(0.0, 0.0), (100.0, 50.0)]);
        assert!(ellipse.hit((50.0, 0.0), 3.0, None), "top of the ellipse");
        assert!(!ellipse.hit((50.0, 25.0), 3.0, None), "centre");
        let blur = shape(Tool::Pixelate, vec![(0.0, 0.0), (20.0, 20.0)]);
        assert!(blur.hit((10.0, 10.0), 3.0, None));
    }

    #[test]
    fn moves_and_fits_shapes() {
        let pen = shape(Tool::Pen, vec![(0.0, 0.0), (10.0, 5.0), (20.0, 10.0)]);
        assert_eq!(pen.translated(5.0, -2.0).points, vec![(5.0, -2.0), (15.0, 3.0), (25.0, 8.0)]);
        let b = pen.bounds(None).unwrap();
        assert_eq!(b, (0.0, 0.0, 20.0, 10.0));
        let fitted = pen.fitted(b, (100.0, 100.0, 140.0, 120.0));
        assert_eq!(fitted.points, vec![(100.0, 100.0), (120.0, 110.0), (140.0, 120.0)]);
    }

    #[test]
    fn tool_index_round_trips() {
        for i in 0..9 {
            assert_eq!(Tool::from_index(i).index(), i);
        }
        assert_eq!(Tool::from_index(42), Tool::Select);
    }
}
