//! Short confirmations ("Copied", "Saved ... to ...") and errors, as RoeSnip shows them: a small
//! card at the bottom-right of the work area that never takes focus and goes away on its own.
//! On Wayland, where an app can't place its own windows, a desktop notification is used.

use crate::{ToastWindow, WindowKind};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::path::PathBuf;
use std::time::Duration;

const WIDTH: f32 = 360.0;
const HEIGHT: f32 = 84.0;
const MARGIN: f32 = 12.0;

thread_local! {
    static CURRENT: RefCell<Option<(ToastWindow, slint::Timer)>> = const { RefCell::new(None) };
}

/// Shows a toast. `reveal`: clicking it shows that file in the file manager.
pub fn show(message: &str, detail: &str, error: bool, reveal: Option<PathBuf>, duration_ms: u64) {
    #[cfg(target_os = "linux")]
    if crate::capture::is_wayland() {
        notify(message, detail, error);
        return;
    }
    if let Err(e) = show_window(message, detail, error, reveal, duration_ms) {
        crate::log::write(&format!("toast: {e}"));
    }
}

fn show_window(
    message: &str,
    detail: &str,
    error: bool,
    reveal: Option<PathBuf>,
    duration_ms: u64,
) -> Result<(), String> {
    hide();
    crate::next_window(WindowKind::Toast);
    let toast = ToastWindow::new().map_err(|e| e.to_string())?;
    toast.set_message(message.into());
    toast.set_detail(detail.into());
    toast.set_error(error);
    toast.set_clickable(reveal.is_some());
    toast.on_clicked(move || {
        if let Some(path) = &reveal {
            reveal_in_file_manager(path);
        }
        hide();
    });
    if let Some((area, scale)) = crate::capture::toast_area() {
        let x = area.x as f32 + area.width as f32 - (WIDTH + MARGIN) * scale;
        let y = area.y as f32 + area.height as f32 - (HEIGHT + MARGIN) * scale;
        toast.window().set_position(slint::PhysicalPosition::new(x as i32, y as i32));
    }
    toast.show().map_err(|e| e.to_string())?;
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::SingleShot, Duration::from_millis(duration_ms), hide);
    CURRENT.with(|c| *c.borrow_mut() = Some((toast, timer)));
    Ok(())
}

fn hide() {
    if let Some((toast, _timer)) = CURRENT.with(|c| c.borrow_mut().take()) {
        let _ = toast.hide();
    }
}

/// Opens the file manager with `path` selected (Windows) or its folder open (Linux).
pub fn reveal_in_file_manager(path: &std::path::Path) {
    let result = if cfg!(windows) {
        std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .spawn()
    } else {
        std::process::Command::new("xdg-open")
            .arg(path.parent().unwrap_or(path))
            .spawn()
    };
    if let Err(e) = result {
        crate::log::write(&format!("could not show {}: {e}", path.display()));
    }
}

#[cfg(target_os = "linux")]
fn notify(message: &str, detail: &str, error: bool) {
    let mut cmd = std::process::Command::new("notify-send");
    cmd.args(["--app-name=Lightshot", "--icon=lightshot", "--expire-time=5000"]);
    if error {
        cmd.arg("--urgency=critical");
    }
    cmd.arg(message);
    if !detail.is_empty() {
        cmd.arg(detail);
    }
    if let Err(e) = cmd.spawn() {
        crate::log::write(&format!("notify-send: {e}"));
    }
}
