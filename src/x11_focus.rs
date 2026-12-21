//! Keyboard focus for the X11 overlay. The overlay is an override-redirect window (so GNOME Shell
//! neither animates it nor keeps its top bar above it), which the window manager does not manage:
//! it will not give the overlay focus, nor give it back to the previous window afterwards. Both are
//! done here with SetInputFocus, which any client may send.

use x11rb::protocol::xproto::{ConnectionExt, InputFocus, MapState};
use x11rb::CURRENT_TIME;

/// The window holding the keyboard now, if it is a real window (not None or PointerRoot).
pub fn current() -> Option<u32> {
    let (conn, _) = x11rb::connect(None).ok()?;
    let focus = conn.get_input_focus().ok()?.reply().ok()?.focus;
    // 0 is None, 1 is PointerRoot.
    (focus > 1).then_some(focus)
}

/// Gives `window` the keyboard. False while it is not on screen yet (try again shortly).
pub fn focus(window: u32) -> bool {
    let Ok((conn, _)) = x11rb::connect(None) else { return true };
    let viewable = conn
        .get_window_attributes(window)
        .ok()
        .and_then(|c| c.reply().ok())
        .is_some_and(|a| a.map_state == MapState::VIEWABLE);
    if !viewable {
        return false;
    }
    // Wait for the server's answer: closing the connection straight after sending can lose it.
    let _ = conn.set_input_focus(InputFocus::PARENT, window, CURRENT_TIME).map(|c| c.check());
    true
}

/// Hands the keyboard back to `window` if it is still on screen.
pub fn restore(window: u32) {
    focus(window);
}
