//! Grabs the whole desktop once, before any overlay shows (freeze-frame).
//!
//! - Windows: GDI BitBlt of the virtual screen.
//! - Linux on X11: XGetImage of the root window.
//! - Linux on Wayland: the xdg-desktop-portal Screenshot call (the only way a Wayland app may
//!   read the screen); X11 falls back to it too when the X server refuses.

use crate::annotate::Canvas;

#[cfg(target_os = "linux")]
mod portal;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "linux")]
mod x11;

/// The desktop in physical pixels. `x`, `y` is where the image's top-left corner sits on the
/// virtual desktop (negative when a monitor is left of or above the primary one).
pub struct Frame {
    pub x: i32,
    pub y: i32,
    pub image: Canvas,
}

/// A monitor's rectangle on the virtual desktop, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Every monitor, read from the window system. Empty where apps can't know the layout (Wayland):
/// the overlay then asks winit once its first window exists.
pub fn monitors() -> Vec<MonitorRect> {
    #[cfg(windows)]
    return windows::monitors();
    #[cfg(target_os = "linux")]
    return if is_wayland() { Vec::new() } else { x11::monitors() };
    #[cfg(not(any(windows, target_os = "linux")))]
    Vec::new()
}

/// Where a toast may go: the work area (screen minus taskbar) of the monitor under the pointer,
/// with that monitor's scale factor.
pub fn toast_area() -> Option<(MonitorRect, f32)> {
    #[cfg(windows)]
    return windows::work_area_at_cursor();
    #[cfg(not(windows))]
    monitors().first().map(|m| (*m, 1.0))
}

#[cfg(windows)]
pub fn capture_desktop() -> Result<Frame, String> {
    windows::capture()
}

#[cfg(target_os = "linux")]
pub fn capture_desktop() -> Result<Frame, String> {
    if is_wayland() {
        return portal::capture();
    }
    match x11::capture() {
        Ok(frame) => Ok(frame),
        Err(x11_error) => portal::capture()
            .map_err(|portal_error| format!("{x11_error}; portal: {portal_error}")),
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn capture_desktop() -> Result<Frame, String> {
    Err("screen capture is only implemented for Windows and Linux".into())
}

#[cfg(target_os = "linux")]
pub fn is_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t.eq_ignore_ascii_case("wayland"))
}

/// Turns 4-byte BGRX/BGRA pixels into opaque RGBA in place.
#[cfg_attr(not(any(windows, target_os = "linux")), expect(dead_code, reason = "no backend"))]
fn bgra_to_rgba(pixels: &mut [u8]) {
    for p in pixels.as_chunks_mut::<4>().0.iter_mut() {
        p.swap(0, 2);
        p[3] = 255;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn bgra_becomes_opaque_rgba() {
        let mut px = vec![1, 2, 3, 0, 10, 20, 30, 7];
        super::bgra_to_rgba(&mut px);
        assert_eq!(px, vec![3, 2, 1, 255, 30, 20, 10, 255]);
    }
}
