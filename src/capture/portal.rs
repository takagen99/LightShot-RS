//! Wayland capture through org.freedesktop.portal.Screenshot (non-interactive). The portal
//! writes a PNG of the whole desktop and answers with its file URI; we read it and delete it.
//!
//! GNOME asks once whether Lightshot may take screenshots, then remembers the answer.

use super::Frame;
use crate::annotate::Canvas;
use std::collections::HashMap;
use std::io::BufReader;
use std::path::PathBuf;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const DESTINATION: &str = "org.freedesktop.portal.Desktop";
const OBJECT: &str = "/org/freedesktop/portal/desktop";

pub fn capture() -> Result<Frame, String> {
    let path = request_screenshot()?;
    let result = read_png(&path);
    let _ = std::fs::remove_file(&path);
    let image = result?;
    Ok(Frame { x: 0, y: 0, image })
}

fn request_screenshot() -> Result<PathBuf, String> {
    let err = |e: zbus::Error| format!("screenshot portal: {e}");
    let conn = Connection::session().map_err(err)?;
    // Listen on the Request object before calling, so a fast answer can't be missed. Its path
    // is fixed by the caller's bus name and the handle_token we pass.
    let token = format!("lightshot_{}_{}", std::process::id(), unique());
    let sender = conn
        .unique_name()
        .map(|n| n.to_string().trim_start_matches(':').replace('.', "_"))
        .ok_or("screenshot portal: no D-Bus name")?;
    let request_path = format!("{OBJECT}/request/{sender}/{token}");
    let request = Proxy::new(
        &conn,
        DESTINATION,
        request_path.as_str(),
        "org.freedesktop.portal.Request",
    )
    .map_err(err)?;
    let mut responses = request.receive_signal("Response").map_err(err)?;

    let portal =
        Proxy::new(&conn, DESTINATION, OBJECT, "org.freedesktop.portal.Screenshot").map_err(err)?;
    let mut options: HashMap<&str, Value> = HashMap::new();
    options.insert("handle_token", Value::from(token.as_str()));
    options.insert("interactive", Value::from(false));
    let _handle: OwnedObjectPath = portal.call("Screenshot", &("", options)).map_err(err)?;

    let message = responses.next().ok_or("screenshot portal: no response")?;
    let (code, results): (u32, HashMap<String, OwnedValue>) =
        message.body().deserialize().map_err(err)?;
    match code {
        0 => {}
        1 => return Err("the screenshot was cancelled or not allowed".into()),
        _ => return Err("the screenshot portal failed".into()),
    }
    let uri = results
        .get("uri")
        .and_then(|v| String::try_from(&**v).ok())
        .ok_or("screenshot portal: no file in the answer")?;
    file_uri_to_path(&uri).ok_or_else(|| format!("screenshot portal: unexpected URI {uri}"))
}

fn unique() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

/// `file:///home/me/a%20b.png` -> `/home/me/a b.png`.
fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(std::ffi::OsString::from_vec(out)))
}

fn read_png(path: &PathBuf) -> Result<Canvas, String> {
    let err = |e: &dyn std::fmt::Display| format!("reading {}: {e}", path.display());
    let file = std::fs::File::open(path).map_err(|e| err(&e))?;
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| err(&e))?;
    let size = reader.output_buffer_size().ok_or_else(|| err(&"image too large"))?;
    let mut buf = vec![0; size];
    let info = reader.next_frame(&mut buf).map_err(|e| err(&e))?;
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => {
            buf.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
            buf
        }
        png::ColorType::Rgb => buf.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => {
            buf.as_chunks::<2>().0.iter().flat_map(|p| [p[0], p[0], p[0], 255]).collect()
        }
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Err(err(&"unexpanded palette image")),
    };
    Ok(Canvas { width: info.width, height: info.height, rgba })
}

#[cfg(test)]
mod tests {
    use super::file_uri_to_path;
    use std::path::PathBuf;

    #[test]
    fn decodes_file_uris() {
        assert_eq!(
            file_uri_to_path("file:///tmp/Screenshot%20from%202026.png"),
            Some(PathBuf::from("/tmp/Screenshot from 2026.png"))
        );
        assert_eq!(file_uri_to_path("https://x"), None);
        assert_eq!(file_uri_to_path("file:///bad%zz"), None);
    }
}
