//! The capture hotkey.
//!
//! - Windows and Linux on X11: a real global hotkey (global-hotkey: RegisterHotKey / XGrabKey).
//! - Linux on Wayland: apps cannot grab keys, so on GNOME a custom keyboard shortcut is written
//!   with gsettings that runs `lightshot --capture`, which signals the running app (see ipc.rs).
//!   Other Wayland desktops get a note to bind that command themselves.

use crate::settings::Settings;
use crate::{Command, post};
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use std::str::FromStr;

#[derive(Default)]
pub struct Hotkeys {
    manager: Option<GlobalHotKeyManager>,
    current: Option<HotKey>,
}

/// What applying the settings did, for the Settings window.
pub struct Applied {
    pub note: String,
    /// The settings changed (GNOME's old binding was saved or restored) and must be written.
    pub settings_changed: bool,
}

impl Hotkeys {
    pub fn apply(&mut self, settings: &mut Settings) -> Result<Applied, String> {
        #[cfg(target_os = "linux")]
        if crate::capture::is_wayland() {
            return wayland::apply(settings);
        }
        self.apply_global(settings)?;
        #[cfg(windows)]
        let settings_changed = {
            snipping_tool::apply(settings);
            false
        };
        #[cfg(not(windows))]
        let settings_changed = false;
        Ok(Applied { note: String::new(), settings_changed })
    }

    /// Lets the keys through while the Settings window records a new hotkey: a registered
    /// hotkey (or GNOME shortcut) would otherwise swallow the very combination being pressed.
    pub fn suspend(&mut self) {
        if let (Some(manager), Some(hotkey)) = (&self.manager, self.current) {
            let _ = manager.unregister(hotkey);
        }
        #[cfg(target_os = "linux")]
        if crate::capture::is_wayland() {
            wayland::set_binding("");
        }
    }

    /// Undoes `suspend`: the hotkey in `settings` works again.
    pub fn resume(&mut self, settings: &Settings) {
        if let (Some(manager), Some(hotkey)) = (&self.manager, self.current) {
            let _ = manager.register(hotkey);
        }
        #[cfg(target_os = "linux")]
        if crate::capture::is_wayland() {
            if let Ok(accel) = gnome_accelerator(&settings.hotkey) {
                wayland::set_binding(&accel);
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = settings;
    }

    fn apply_global(&mut self, settings: &Settings) -> Result<(), String> {
        let hotkey = HotKey::from_str(&settings.hotkey)
            .map_err(|e| format!("\"{}\" is not a valid hotkey: {e}", settings.hotkey))?;
        if self.manager.is_none() {
            let manager = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
            GlobalHotKeyEvent::set_event_handler(Some(|event: GlobalHotKeyEvent| {
                if event.state == HotKeyState::Pressed {
                    post(Command::Capture);
                }
            }));
            self.manager = Some(manager);
        }
        let manager = self.manager.as_ref().ok_or("hotkey manager unavailable")?;
        if self.current == Some(hotkey) {
            return Ok(());
        }
        if let Some(old) = self.current.take() {
            let _ = manager.unregister(old);
        }
        manager
            .register(hotkey)
            .map_err(|e| format!("{} could not be registered (another app may own it): {e}", settings.hotkey))?;
        self.current = Some(hotkey);
        Ok(())
    }
}

/// The hotkey string for a key pressed with modifiers, in global-hotkey's syntax
/// ("Ctrl+PrintScreen", "Ctrl+Insert", "Ctrl+Shift+S"). `code` is a W3C key code name as winit
/// spells it. None for a bare modifier or a key global-hotkey can't register.
pub fn from_key(code: &str, ctrl: bool, shift: bool, alt: bool, super_key: bool) -> Option<String> {
    let modifier_keys = [
        "ControlLeft", "ControlRight", "ShiftLeft", "ShiftRight", "AltLeft", "AltRight",
        "SuperLeft", "SuperRight", "Meta", "Hyper", "Fn", "FnLock",
    ];
    if modifier_keys.contains(&code) {
        return None;
    }
    let key = code
        .strip_prefix("Key")
        .or_else(|| code.strip_prefix("Digit"))
        .filter(|k| k.len() == 1)
        .unwrap_or(code);
    let mut text = String::new();
    for (on, name) in [(ctrl, "Ctrl"), (alt, "Alt"), (shift, "Shift"), (super_key, "Super")] {
        if on {
            text.push_str(name);
            text.push('+');
        }
    }
    text.push_str(key);
    validate(&text).ok().map(|_| text)
}

/// Checks a hotkey string without registering it.
pub fn validate(text: &str) -> Result<(), String> {
    HotKey::from_str(text).map(|_| ()).map_err(|e| format!("\"{text}\" is not a valid hotkey: {e}"))
}

#[cfg(windows)]
mod snipping_tool {
    //! Windows 11 sends PrintScreen to Snipping Tool unless
    //! HKCU\Control Panel\Keyboard\PrintScreenKeyForSnippingEnabled is 0.
    use crate::settings::Settings;
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};

    pub fn apply(settings: &Settings) {
        if !settings.hotkey.eq_ignore_ascii_case("PrintScreen") {
            return;
        }
        let Ok(key) = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(r"Control Panel\Keyboard", KEY_READ | KEY_WRITE)
        else {
            return;
        };
        let current: Option<u32> = key.get_value("PrintScreenKeyForSnippingEnabled").ok();
        let wanted = if settings.takeover_print { 0u32 } else { 1 };
        // An absent value means "on" in Windows 11, so only write when it differs.
        if current.unwrap_or(1) != wanted
            && let Err(e) = key.set_value("PrintScreenKeyForSnippingEnabled", &wanted)
        {
            crate::log::write(&format!("could not change the Snipping Tool PrintScreen setting: {e}"));
        }
    }
}

/// GNOME accelerator syntax for a global-hotkey string: "Ctrl+Shift+S" -> "<Primary><Shift>s".
#[cfg_attr(all(not(target_os = "linux"), not(test)), expect(dead_code, reason = "GNOME only"))]
pub fn gnome_accelerator(text: &str) -> Result<String, String> {
    validate(text)?;
    let mut mods = String::new();
    let mut key = None;
    for token in text.split('+').map(str::trim) {
        match token.to_ascii_uppercase().as_str() {
            "CTRL" | "CONTROL" | "COMMANDORCONTROL" | "COMMANDORCTRL" | "CMDORCTRL" | "CMDORCONTROL" => {
                mods.push_str("<Primary>")
            }
            "SHIFT" => mods.push_str("<Shift>"),
            "ALT" | "OPTION" => mods.push_str("<Alt>"),
            "SUPER" | "META" | "COMMAND" | "CMD" => mods.push_str("<Super>"),
            _ => key = Some(gnome_key(token)),
        }
    }
    let key = key.ok_or_else(|| format!("\"{text}\" has no key"))?;
    Ok(mods + &key)
}

#[cfg_attr(all(not(target_os = "linux"), not(test)), expect(dead_code, reason = "GNOME only"))]
fn gnome_key(token: &str) -> String {
    let upper = token.to_ascii_uppercase();
    let bare = upper.strip_prefix("KEY").filter(|r| r.len() == 1).unwrap_or(&upper);
    let bare = bare.strip_prefix("DIGIT").filter(|r| r.len() == 1).unwrap_or(bare);
    match bare {
        "PRINTSCREEN" | "PRINT" => "Print".into(),
        "SPACE" => "space".into(),
        "ENTER" | "RETURN" => "Return".into(),
        "ESCAPE" | "ESC" => "Escape".into(),
        "TAB" => "Tab".into(),
        "INSERT" => "Insert".into(),
        "DELETE" => "Delete".into(),
        "HOME" => "Home".into(),
        "END" => "End".into(),
        "PAGEUP" => "Page_Up".into(),
        "PAGEDOWN" => "Page_Down".into(),
        b if b.len() == 1 => b.to_ascii_lowercase(),
        b if b.starts_with('F') && b[1..].parse::<u8>().is_ok() => b.into(),
        _ => token.into(),
    }
}

#[cfg(target_os = "linux")]
mod wayland {
    use super::{Applied, gnome_accelerator};
    use crate::settings::Settings;
    use std::process::Command;

    const MEDIA_KEYS: &str = "org.gnome.settings-daemon.plugins.media-keys";
    const BINDING_SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys.custom-keybinding";
    const BINDING_PATH: &str = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/lightshot/";
    const SHELL_KEYS: &str = "org.gnome.shell.keybindings";

    fn is_gnome() -> bool {
        std::env::var("XDG_CURRENT_DESKTOP")
            .is_ok_and(|d| d.split(':').any(|p| p.eq_ignore_ascii_case("GNOME")))
    }

    fn gsettings(args: &[&str]) -> Result<String, String> {
        let out = Command::new("gsettings")
            .args(args)
            .output()
            .map_err(|e| format!("gsettings: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            Err(format!("gsettings {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()))
        }
    }

    /// GVariant string literal.
    fn quote(s: &str) -> String {
        format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
    }

    pub fn apply(settings: &mut Settings) -> Result<Applied, String> {
        if !is_gnome() {
            return Ok(Applied {
                note: "This desktop does not let apps grab keys. Bind the command \
                       `lightshot --capture` to a key in its keyboard settings."
                    .into(),
                settings_changed: false,
            });
        }
        let accel = gnome_accelerator(&settings.hotkey)?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let command = format!("\"{}\" --capture", exe.display());

        let list_text = gsettings(&["get", MEDIA_KEYS, "custom-keybindings"])?;
        let mut list = crate::hotkey::parse_string_array(&list_text);
        if !list.iter().any(|p| p == BINDING_PATH) {
            list.push(BINDING_PATH.into());
            gsettings(&["set", MEDIA_KEYS, "custom-keybindings", &crate::hotkey::format_string_array(&list)])?;
        }
        let schema = format!("{BINDING_SCHEMA}:{BINDING_PATH}");
        gsettings(&["set", &schema, "name", &quote("Lightshot")])?;
        gsettings(&["set", &schema, "command", &quote(&command)])?;
        gsettings(&["set", &schema, "binding", &quote(&accel)])?;

        let settings_changed = takeover(settings, &accel);
        Ok(Applied {
            note: format!("Registered as the GNOME keyboard shortcut {accel}."),
            settings_changed,
        })
    }

    /// Points Lightshot's GNOME shortcut at `accel` ("" disables it). Best effort.
    pub fn set_binding(accel: &str) {
        if !is_gnome() {
            return;
        }
        let schema = format!("{BINDING_SCHEMA}:{BINDING_PATH}");
        if let Err(e) = gsettings(&["set", &schema, "binding", &quote(accel)]) {
            crate::log::write(&e);
        }
    }

    /// GNOME's own screenshot UI holds Print; take it while Lightshot uses Print, give it back
    /// otherwise. Returns true when the saved binding in `settings` changed.
    fn takeover(settings: &mut Settings, accel: &str) -> bool {
        let key = "show-screenshot-ui";
        let want = settings.takeover_print && accel == "Print";
        if want {
            let Ok(current) = gsettings(&["get", SHELL_KEYS, key]) else {
                return false;
            };
            let bindings = crate::hotkey::parse_string_array(&current);
            if !bindings.iter().any(|b| b == "Print") {
                return false;
            }
            let rest: Vec<String> = bindings.into_iter().filter(|b| b != "Print").collect();
            if gsettings(&["set", SHELL_KEYS, key, &crate::hotkey::format_string_array(&rest)]).is_err() {
                return false;
            }
            settings.gnome_saved_screenshot_ui = current;
            true
        } else if !settings.gnome_saved_screenshot_ui.is_empty() {
            let saved = std::mem::take(&mut settings.gnome_saved_screenshot_ui);
            if let Err(e) = gsettings(&["set", SHELL_KEYS, key, &saved]) {
                crate::log::write(&format!("could not give PrintScreen back to GNOME: {e}"));
            }
            true
        } else {
            false
        }
    }
}

/// Parses gsettings' printed string arrays: "['a', 'b']" or "@as []".
#[cfg_attr(all(not(target_os = "linux"), not(test)), expect(dead_code, reason = "GNOME only"))]
pub fn parse_string_array(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\'' && c != '"' {
            continue;
        }
        let quote = c;
        let mut item = String::new();
        while let Some(d) = chars.next() {
            match d {
                '\\' => {
                    if let Some(e) = chars.next() {
                        item.push(e);
                    }
                }
                d if d == quote => break,
                d => item.push(d),
            }
        }
        out.push(item);
    }
    out
}

#[cfg_attr(all(not(target_os = "linux"), not(test)), expect(dead_code, reason = "GNOME only"))]
pub fn format_string_array(items: &[String]) -> String {
    if items.is_empty() {
        return "@as []".into();
    }
    let quoted: Vec<String> = items
        .iter()
        .map(|s| format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'")))
        .collect();
    format!("[{}]", quoted.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_to_gnome_accelerators() {
        assert_eq!(gnome_accelerator("PrintScreen").unwrap(), "Print");
        assert_eq!(gnome_accelerator("Ctrl+Shift+S").unwrap(), "<Primary><Shift>s");
        assert_eq!(gnome_accelerator("Alt+F9").unwrap(), "<Alt>F9");
        assert_eq!(gnome_accelerator("Super+KeyA").unwrap(), "<Super>a");
        assert!(gnome_accelerator("Ctrl+Nonsense").is_err());
    }

    #[test]
    fn string_arrays_round_trip() {
        let items = parse_string_array("['/a/', '/b/it\\'s/']");
        assert_eq!(items, vec!["/a/".to_string(), "/b/it's/".to_string()]);
        assert_eq!(parse_string_array(&format_string_array(&items)), items);
        assert!(parse_string_array("@as []").is_empty());
        assert_eq!(format_string_array(&[]), "@as []");
    }

    #[test]
    fn builds_hotkeys_from_key_presses() {
        assert_eq!(from_key("PrintScreen", true, false, false, false).as_deref(), Some("Ctrl+PrintScreen"));
        assert_eq!(from_key("Insert", true, false, false, false).as_deref(), Some("Ctrl+Insert"));
        assert_eq!(from_key("KeyS", true, true, false, false).as_deref(), Some("Ctrl+Shift+S"));
        assert_eq!(from_key("Digit5", false, false, true, false).as_deref(), Some("Alt+5"));
        assert_eq!(from_key("PrintScreen", false, false, false, false).as_deref(), Some("PrintScreen"));
        assert_eq!(from_key("ControlLeft", true, false, false, false), None);
        assert_eq!(from_key("NoSuchKey", true, false, false, false), None);
        let ctrl_ins = from_key("Insert", true, false, false, false).unwrap();
        assert_eq!(gnome_accelerator(&ctrl_ins).unwrap(), "<Primary>Insert");
    }

    #[test]
    fn validates_hotkeys() {
        assert!(validate("PrintScreen").is_ok());
        assert!(validate("Ctrl+Shift+S").is_ok());
        assert!(validate("Ctrl+").is_err());
    }
}
