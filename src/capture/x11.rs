//! X11 capture: one GetImage of the root window, which spans every monitor.

use super::{Frame, MonitorRect, bgra_to_rgba};
use x11rb::protocol::randr::ConnectionExt as _;
use crate::annotate::Canvas;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, ImageFormat, ImageOrder};

/// Monitors from RandR 1.5; empty when the server can't say.
pub fn monitors() -> Vec<MonitorRect> {
    let Ok((conn, screen_num)) = x11rb::connect(None) else {
        return Vec::new();
    };
    let root = conn.setup().roots[screen_num].root;
    let Ok(reply) = conn.randr_get_monitors(root, true).map_err(|_| ()).and_then(|c| c.reply().map_err(|_| ()))
    else {
        return Vec::new();
    };
    reply
        .monitors
        .iter()
        .map(|m| MonitorRect { x: m.x as i32, y: m.y as i32, width: m.width as u32, height: m.height as u32 })
        .collect()
}

pub fn capture() -> Result<Frame, String> {
    let (conn, screen_num) = x11rb::connect(None).map_err(|e| format!("X11: {e}"))?;
    let setup = conn.setup();
    let screen = &setup.roots[screen_num];
    let (w, h) = (screen.width_in_pixels, screen.height_in_pixels);
    let reply = conn
        .get_image(ImageFormat::Z_PIXMAP, screen.root, 0, 0, w, h, !0)
        .map_err(|e| format!("X11 GetImage: {e}"))?
        .reply()
        .map_err(|e| format!("X11 GetImage: {e}"))?;

    let bpp = setup
        .pixmap_formats
        .iter()
        .find(|f| f.depth == reply.depth)
        .map_or(0, |f| f.bits_per_pixel);
    let visual = screen
        .allowed_depths
        .iter()
        .flat_map(|d| d.visuals.iter())
        .find(|v| v.visual_id == reply.visual);
    let red_mask = visual.map_or(0x00ff_0000, |v| v.red_mask);
    if bpp != 32 || setup.image_byte_order != ImageOrder::LSB_FIRST {
        return Err(format!(
            "unsupported X11 pixel format (depth {}, {bpp} bits per pixel)",
            reply.depth
        ));
    }
    let expected = w as usize * h as usize * 4;
    let mut pixels = reply.data;
    if pixels.len() < expected {
        return Err(format!("X11 returned {} bytes, expected {expected}", pixels.len()));
    }
    pixels.truncate(expected);
    match red_mask {
        0x00ff_0000 => bgra_to_rgba(&mut pixels),
        0x0000_00ff => pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255),
        other => return Err(format!("unsupported X11 red mask {other:#x}")),
    }
    Ok(Frame {
        x: 0,
        y: 0,
        image: Canvas { width: w as u32, height: h as u32, rgba: pixels },
    })
}
