//! Where a finished capture goes: the clipboard or a PNG file.

use crate::annotate::Canvas;
use std::cell::RefCell;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

thread_local! {
    // On X11 the clipboard's owner must stay alive to serve paste requests, so one clipboard
    // lives as long as the tray app (on the UI thread).
    static CLIPBOARD: RefCell<Option<arboard::Clipboard>> = const { RefCell::new(None) };
}

pub fn copy_to_clipboard(image: &Canvas) -> Result<(), String> {
    CLIPBOARD.with(|cell| {
        let mut cell = cell.borrow_mut();
        if cell.is_none() {
            *cell = Some(arboard::Clipboard::new().map_err(|e| format!("clipboard: {e}"))?);
        }
        let clipboard = cell.as_mut().ok_or("clipboard unavailable")?;
        clipboard
            .set_image(arboard::ImageData {
                width: image.width as usize,
                height: image.height as usize,
                bytes: image.rgba.as_slice().into(),
            })
            .map_err(|e| format!("clipboard: {e}"))
    })
}

/// Saves as `Lightshot_YYYY-MM-DD_HH-MM-SS.png` in `dir` (created if missing).
pub fn save_png(image: &Canvas, dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let stamp = chrono::Local::now().format("Lightshot_%Y-%m-%d_%H-%M-%S").to_string();
    let path = unique_path(dir, &stamp);
    write_png(image, &path)?;
    Ok(path)
}

fn unique_path(dir: &Path, stem: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.png"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{stem}_{n}.png")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

pub fn write_png(image: &Canvas, path: &Path) -> Result<(), String> {
    let err = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let file = std::fs::File::create(path).map_err(|e| err(&e))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), image.width, image.height);
    // Captures are opaque: RGB is a quarter smaller than RGBA.
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let rgb: Vec<u8> = image.rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    let mut writer = encoder.write_header().map_err(|e| err(&e))?;
    writer.write_image_data(&rgb).map_err(|e| err(&e))?;
    writer.finish().map_err(|e| err(&e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_readable_png() {
        let dir = std::env::temp_dir().join(format!("lightshot-test-{}", std::process::id()));
        let image = Canvas { width: 2, height: 1, rgba: vec![255, 0, 0, 255, 0, 0, 255, 255] };
        let path = save_png(&image, &dir).unwrap();
        let second = save_png(&image, &dir).unwrap();
        assert_ne!(path, second, "a second save in the same second gets its own name");

        let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!((info.width, info.height, info.color_type), (2, 1, png::ColorType::Rgb));
        assert_eq!(&buf[..6], &[255, 0, 0, 0, 0, 255]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
