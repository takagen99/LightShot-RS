//! The tray icon, drawn at run time (same design as assets/lightshot.svg) so no image decoder
//! is needed.

use tiny_skia::{FillRule, LineCap, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};

/// Straight (not premultiplied) RGBA pixels, `size` x `size`.
pub fn rgba(size: u32) -> Vec<u8> {
    let Some(mut pm) = Pixmap::new(size, size) else {
        return vec![0; (size * size * 4) as usize];
    };
    let k = size as f32 / 64.0;
    let t = Transform::from_scale(k, k);
    let paint = |r, g, b, a| {
        let mut p = Paint::default();
        p.set_color_rgba8(r, g, b, a);
        p.anti_alias = true;
        p
    };
    let mut bg = PathBuilder::new();
    rounded_rect(&mut bg, 3.0, 3.0, 58.0, 58.0, 14.0);
    if let Some(path) = bg.finish() {
        pm.fill_path(&path, &paint(0x18, 0x18, 0x1d, 255), FillRule::Winding, t, None);
    }
    if let Some(r) = Rect::from_xywh(14.0, 16.0, 29.0, 23.0) {
        let path = PathBuilder::from_rect(r);
        pm.fill_path(&path, &paint(0xd6, 0x3a, 0x75, 56), FillRule::Winding, t, None);
        let s = Stroke { width: 2.6, ..Stroke::default() };
        pm.stroke_path(&path, &paint(0xd6, 0x3a, 0x75, 255), &s, t, None);
    }
    if let Some(r) = Rect::from_xywh(11.2, 13.2, 5.6, 5.6) {
        pm.fill_rect(r, &paint(255, 255, 255, 255), t, None);
    }
    let mut cross = PathBuilder::new();
    cross.move_to(43.0, 28.5);
    cross.line_to(43.0, 49.5);
    cross.move_to(32.5, 39.0);
    cross.line_to(53.5, 39.0);
    if let Some(path) = cross.finish() {
        let s = Stroke { width: 3.0, line_cap: LineCap::Round, ..Stroke::default() };
        pm.stroke_path(&path, &paint(255, 255, 255, 255), &s, t, None);
    }
    pm.pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect()
}

fn rounded_rect(pb: &mut PathBuilder, x: f32, y: f32, w: f32, h: f32, r: f32) {
    // 0.5523 places cubic control points to approximate a quarter circle.
    let c = r * 0.5523;
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + c, y, x + w, y + r - c, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + c, x + w - r + c, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - c, y + h, x, y + h - r + c, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - c, x + r - c, y, x + r, y);
    pb.close();
}

#[cfg(test)]
mod tests {
    /// Rewrites assets/lightshot.ico (the program's icon) from `rgba`:
    /// `cargo test write_ico -- --ignored`. Each size is stored as a PNG inside the ICO.
    #[test]
    #[ignore = "regenerates assets/lightshot.ico"]
    fn write_ico() {
        let sizes = [16u32, 24, 32, 48, 64, 128, 256];
        let images: Vec<Vec<u8>> = sizes
            .iter()
            .map(|&size| {
                let mut out = Vec::new();
                let mut enc = png::Encoder::new(&mut out, size, size);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                let mut w = enc.write_header().unwrap();
                w.write_image_data(&super::rgba(size)).unwrap();
                w.finish().unwrap();
                out
            })
            .collect();
        let mut ico = vec![0, 0, 1, 0];
        ico.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
        let mut offset = 6 + 16 * sizes.len() as u32;
        for (size, data) in sizes.iter().zip(&images) {
            let dim = if *size >= 256 { 0 } else { *size as u8 };
            ico.extend_from_slice(&[dim, dim, 0, 0, 1, 0, 32, 0]);
            ico.extend_from_slice(&(data.len() as u32).to_le_bytes());
            ico.extend_from_slice(&offset.to_le_bytes());
            offset += data.len() as u32;
        }
        for data in &images {
            ico.extend_from_slice(data);
        }
        std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/lightshot.ico"), ico).unwrap();
    }

    #[test]
    fn draws_an_opaque_centre_and_clear_corners() {
        let px = super::rgba(32);
        assert_eq!(px.len(), 32 * 32 * 4);
        assert_eq!(px[3], 0, "corner is transparent");
        let centre = ((16 * 32 + 16) * 4) as usize;
        assert_eq!(px[centre + 3], 255);
    }
}
