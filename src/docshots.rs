//! Renders the README screenshots: `cargo run --features screenshots -- --render-screenshots
//! docs/screenshots`. The windows are laid out off screen over a made-up desktop (no real screen
//! content ends up in the pictures) and saved with Slint's snapshot, so no input is needed.

use crate::annotate::{self, Canvas, Shape, Tool};
use crate::overlay::{PALETTE, STROKES};
use crate::{OverlayWindow, SettingsWindow, ToastWindow, WindowKind};
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};
use std::path::{Path, PathBuf};
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, Point, Rect,
    SpreadMode, Transform,
};

const W: f32 = 1280.0;
const H: f32 = 720.0;
const OFF_SCREEN: i32 = -32000;

pub fn run(dir: PathBuf) -> Result<(), String> {
    crate::select_backend(Some("software"))?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let _ = slint::invoke_from_event_loop(move || {
        let _ = slint::spawn_local(async move {
            if let Err(e) = render_all(&dir).await {
                eprintln!("screenshots: {e}");
            }
            let _ = slint::quit_event_loop();
        });
    });
    slint::run_event_loop_until_quit().map_err(|e| e.to_string())
}

async fn render_all(dir: &Path) -> Result<(), String> {
    let font = annotate::load_font().ok_or("no system font for the text")?;
    save_rgba(&dir.join("app-icon.png"), 256, 256, &crate::icon::rgba(256))?;

    // The overlay, sized like a 1280 x 720 screen.
    crate::next_window(WindowKind::OverlayPrewarm);
    let overlay = OverlayWindow::new().map_err(|e| e.to_string())?;
    overlay.window().set_position(slint::PhysicalPosition::new(OFF_SCREEN, OFF_SCREEN));
    overlay.window().set_size(slint::LogicalSize::new(W, H));
    overlay.show().map_err(|e| e.to_string())?;
    let native = overlay.window().winit_window().await.map_err(|e| e.to_string())?;
    let k = native.scale_factor() as f32;
    let desktop = demo_desktop(k, &font);
    overlay.set_backdrop(to_image(&desktop));

    // 1. A fresh selection, before annotating.
    let sel = (140.0, 125.0, 760.0, 330.0);
    set_selection(&overlay, sel);
    overlay.set_tool(0);
    overlay.set_color_index(0);
    overlay.set_size_label("3 px".into());
    overlay.set_show_annotated(false);
    snap(overlay.window(), &dir.join("select.png"))?;

    // 2. The same selection annotated, the rectangle picked for moving or resizing.
    let px = |x: f32, y: f32| (x * k, y * k);
    let red = PALETTE[0];
    let shapes = [
        shape(Tool::Marker, PALETTE[2], STROKES[3] * k, vec![px(156.0, 263.0), px(540.0, 263.0)], ""),
        shape(Tool::Rectangle, red, STROKES[2] * k, vec![px(150.0, 280.0), px(572.0, 316.0)], ""),
        shape(Tool::Arrow, red, STROKES[2] * k, vec![px(700.0, 370.0), px(584.0, 306.0)], ""),
        shape(Tool::Text, red, 22.0 * k, vec![px(640.0, 378.0)], "New in 1.4!"),
        shape(Tool::Pixelate, red, STROKES[2] * k, vec![px(156.0, 392.0), px(478.0, 420.0)], ""),
    ];
    let (sx, sy, sw, sh) = (sel.0 * k, sel.1 * k, sel.2 * k, sel.3 * k);
    let crop = desktop.crop(sx as u32, sy as u32, sw as u32, sh as u32);
    let refs: Vec<&Shape> = shapes.iter().collect();
    let annotated = annotate::render(&crop, &refs, (sx.floor(), sy.floor()), Some(&font));
    overlay.set_annotated(to_image(&annotated));
    overlay.set_show_annotated(true);
    overlay.set_tool(1);
    overlay.set_can_undo(true);
    overlay.set_shape_picked(true);
    overlay.set_shape_kind(0);
    overlay.set_shape_x(150.0);
    overlay.set_shape_y(280.0);
    overlay.set_shape_w(422.0);
    overlay.set_shape_h(36.0);
    snap(overlay.window(), &dir.join("annotate.png"))?;
    let _ = overlay.hide();

    // 3. Settings, and the hotkey recorder listening.
    crate::next_window(WindowKind::OverlayPrewarm);
    let settings = SettingsWindow::new().map_err(|e| e.to_string())?;
    settings.window().set_position(slint::PhysicalPosition::new(OFF_SCREEN, OFF_SCREEN));
    settings.set_hotkey("Ctrl+PrintScreen".into());
    settings.set_save_dir(r"C:\Users\you\Pictures\Lightshot".into());
    settings.set_run_at_startup(true);
    settings.set_takeover_print(true);
    settings.set_show_takeover(true);
    settings.set_takeover_label("PrintScreen opens Lightshot (replaces the system screenshot key)".into());
    settings.set_takeover_note("Unticked, Snipping Tool gets PrintScreen back. Windows may need a sign-out to notice.".into());
    settings.show().map_err(|e| e.to_string())?;
    let _ = settings.window().winit_window().await;
    snap(settings.window(), &dir.join("settings.png"))?;
    settings.set_recording(true);
    snap(settings.window(), &dir.join("settings-hotkey.png"))?;
    let _ = settings.hide();

    // 4. The toasts after Save and Copy.
    for (file, message, detail) in [
        ("toast-saved.png", "Saved Lightshot_2026-12-13_14-03-22.png", r"to C:\Users\you\Pictures\Lightshot  ·  click to show it"),
        ("toast-copied.png", "Copied to the clipboard", "760 x 330 pixels"),
    ] {
        crate::next_window(WindowKind::Toast);
        let toast = ToastWindow::new().map_err(|e| e.to_string())?;
        toast.window().set_position(slint::PhysicalPosition::new(OFF_SCREEN, OFF_SCREEN));
        toast.set_message(message.into());
        toast.set_detail(detail.into());
        toast.set_clickable(true);
        toast.show().map_err(|e| e.to_string())?;
        let _ = toast.window().winit_window().await;
        snap(toast.window(), &dir.join(file))?;
        let _ = toast.hide();
    }
    Ok(())
}

fn set_selection(o: &OverlayWindow, (x, y, w, h): (f32, f32, f32, f32)) {
    o.set_has_sel(true);
    o.set_sel_x(x);
    o.set_sel_y(y);
    o.set_sel_w(w);
    o.set_sel_h(h);
    o.set_size_text(format!("{} x {}", w as u32, h as u32).into());
}

fn shape(tool: Tool, color: [u8; 3], width: f32, points: Vec<(f32, f32)>, text: &str) -> Shape {
    Shape { tool, color, width, points, text: text.into() }
}

fn to_image(c: &Canvas) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&c.rgba, c.width, c.height))
}

fn snap(window: &slint::Window, path: &Path) -> Result<(), String> {
    let shot = window.take_snapshot().map_err(|e| e.to_string())?;
    save_rgba(path, shot.width(), shot.height(), shot.as_bytes())
}

fn save_rgba(path: &Path, w: u32, h: u32, rgba: &[u8]) -> Result<(), String> {
    let err = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let file = std::fs::File::create(path).map_err(|e| err(&e))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| err(&e))?;
    writer.write_image_data(rgba).map_err(|e| err(&e))?;
    writer.finish().map_err(|e| err(&e))?;
    println!("wrote {}", path.display());
    Ok(())
}

/// A made-up desktop: a wallpaper, a release-notes window and a build-status card. Drawn at
/// `k` physical pixels per logical pixel so it is sharp on any display scale.
fn demo_desktop(k: f32, font: &ab_glyph::FontArc) -> Canvas {
    let (pw, ph) = ((W * k) as u32, (H * k) as u32);
    let Some(mut pm) = Pixmap::new(pw, ph) else {
        return Canvas { width: 1, height: 1, rgba: vec![0, 0, 0, 255] };
    };
    let t = Transform::from_scale(k, k);
    if let Some(shader) = LinearGradient::new(
        Point::from_xy(0.0, 0.0),
        Point::from_xy(W, H),
        vec![
            GradientStop::new(0.0, Color::from_rgba8(0x3a, 0x12, 0x2a, 255)),
            GradientStop::new(1.0, Color::from_rgba8(0x0e, 0x0e, 0x16, 255)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let paint = Paint { shader, ..Paint::default() };
        if let Some(r) = Rect::from_xywh(0.0, 0.0, W, H) {
            pm.fill_rect(r, &paint, t, None);
        }
    }
    let fill = |pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, rgb: (u8, u8, u8)| {
        let mut p = Paint::default();
        p.set_color_rgba8(rgb.0, rgb.1, rgb.2, 255);
        p.anti_alias = true;
        let mut pb = PathBuilder::new();
        pb.push_rect(Rect::from_xywh(x + r, y, w - 2.0 * r, h).unwrap_or(Rect::from_xywh(x, y, w, h).unwrap()));
        pb.push_rect(Rect::from_xywh(x, y + r, w, h - 2.0 * r).unwrap_or(Rect::from_xywh(x, y, w, h).unwrap()));
        for (cx, cy) in [(x + r, y + r), (x + w - r, y + r), (x + r, y + h - r), (x + w - r, y + h - r)] {
            pb.push_circle(cx, cy, r);
        }
        if let Some(path) = pb.finish() {
            pm.fill_path(&path, &p, FillRule::Winding, t, None);
        }
    };
    // Release-notes window.
    fill(&mut pm, 120.0, 70.0, 820.0, 560.0, 10.0, (0xf6, 0xf6, 0xf8));
    fill(&mut pm, 120.0, 70.0, 820.0, 40.0, 10.0, (0xe6, 0xe6, 0xec));
    fill(&mut pm, 120.0, 95.0, 820.0, 15.0, 0.0, (0xe6, 0xe6, 0xec));
    for (i, c) in [(0xff, 0x5f, 0x57), (0xfe, 0xbc, 0x2e), (0x28, 0xc8, 0x40)].iter().enumerate() {
        fill(&mut pm, 138.0 + i as f32 * 20.0, 84.0, 12.0, 12.0, 6.0, *c);
    }
    // Bar chart.
    for (i, h) in [40.0, 62.0, 50.0, 84.0, 72.0, 104.0].iter().enumerate() {
        fill(&mut pm, 700.0 + i as f32 * 36.0, 610.0 - h, 24.0, *h, 4.0, (0xc2, 0x18, 0x5b));
    }
    // Build-status card.
    fill(&mut pm, 980.0, 70.0, 250.0, 150.0, 10.0, (0x1c, 0x1c, 0x24));
    fill(&mut pm, 1000.0, 150.0, 210.0, 8.0, 4.0, (0x2c, 0x2c, 0x36));
    fill(&mut pm, 1000.0, 150.0, 170.0, 8.0, 4.0, (0x43, 0xa0, 0x47));
    let canvas = Canvas { width: pw, height: ph, rgba: pm.take() };

    let text = |s: &str, x: f32, y: f32, size: f32, rgb: [u8; 3]| Shape {
        tool: Tool::Text,
        color: rgb,
        width: size * k,
        points: vec![(x * k, y * k)],
        text: s.into(),
    };
    let dark = [0x22, 0x22, 0x2a];
    let grey = [0x6a, 0x6a, 0x76];
    let lines = [
        text("Release notes · Project Aurora", 210.0, 80.0, 14.0, grey),
        text("What's new in 1.4", 160.0, 140.0, 30.0, dark),
        text("Faster start-up on ARM64 machines such as the GB10", 160.0, 216.0, 17.0, dark),
        text("A redesigned capture toolbar with undo and redo", 160.0, 252.0, 17.0, dark),
        text("Shapes can now be moved and resized after drawing", 160.0, 288.0, 17.0, dark),
        text("Save and copy confirmations in a quiet toast", 160.0, 324.0, 17.0, dark),
        text("Questions? Write to the team:", 160.0, 372.0, 15.0, grey),
        text("aurora-team@example.com  ·  +1 555 0100", 160.0, 397.0, 15.0, dark),
        text("Weekly active installs", 700.0, 474.0, 14.0, grey),
        text("Build status", 1000.0, 88.0, 15.0, [0xed, 0xed, 0xf0]),
        text("main · passing", 1000.0, 114.0, 13.0, [0x7b, 0xd8, 0x82]),
        text("arm64 .deb  82%", 1000.0, 172.0, 12.0, [0xa2, 0xa2, 0xab]),
    ];
    let refs: Vec<&Shape> = lines.iter().collect();
    annotate::render(&canvas, &refs, (0.0, 0.0), Some(font))
}
