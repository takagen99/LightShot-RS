//! Settings in a small `key = value` file:
//! Windows `%APPDATA%\Lightshot\lightshot-rs.conf`, Linux `$XDG_CONFIG_HOME/lightshot/settings.conf`
//! (or `~/.config/lightshot/settings.conf`). Unknown keys are ignored, bad values keep defaults.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// "PrintScreen", "Ctrl+Shift+S", ... (global-hotkey's syntax).
    pub hotkey: String,
    pub save_dir: PathBuf,
    pub run_at_startup: bool,
    /// Take PrintScreen from Snipping Tool (Windows) or GNOME's screenshot UI (Wayland).
    pub takeover_print: bool,
    pub tool: i32,
    /// Index into overlay::PALETTE.
    pub color: usize,
    /// Index into overlay::STROKES.
    pub stroke: usize,
    /// Index into overlay::FONTS_PT.
    pub font_size: usize,
    /// What GNOME's show-screenshot-ui binding was before the takeover, to put it back.
    pub gnome_saved_screenshot_ui: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            hotkey: "PrintScreen".into(),
            save_dir: pictures_dir().join("Lightshot"),
            run_at_startup: false,
            takeover_print: true,
            tool: 0,
            color: 0,
            stroke: 2,
            font_size: 4,
            gnome_saved_screenshot_ui: String::new(),
        }
    }
}

impl Settings {
    pub fn load() -> Settings {
        match std::fs::read_to_string(settings_path()) {
            Ok(text) => Settings::parse(&text),
            Err(_) => Settings::default(),
        }
    }

    pub fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "hotkey" if !value.is_empty() => s.hotkey = value.into(),
                "save_dir" if !value.is_empty() => s.save_dir = PathBuf::from(value),
                "run_at_startup" => s.run_at_startup = parse_bool(value, s.run_at_startup),
                "takeover_print" => s.takeover_print = parse_bool(value, s.takeover_print),
                "tool" => s.tool = value.parse().ok().filter(|t| (0..=8).contains(t)).unwrap_or(s.tool),
                "color" => s.color = value.parse().ok().filter(|&c| c < 10).unwrap_or(s.color),
                "stroke" => s.stroke = value.parse().ok().filter(|&w| w < 10).unwrap_or(s.stroke),
                "font_size" => s.font_size = value.parse().ok().filter(|&f| f < 9).unwrap_or(s.font_size),
                "gnome_saved_screenshot_ui" => s.gnome_saved_screenshot_ui = value.into(),
                _ => {}
            }
        }
        s
    }

    pub fn to_text(&self) -> String {
        format!(
            "# Lightshot settings\n\
             hotkey = {}\n\
             save_dir = {}\n\
             run_at_startup = {}\n\
             takeover_print = {}\n\
             tool = {}\n\
             color = {}\n\
             stroke = {}\n\
             font_size = {}\n\
             gnome_saved_screenshot_ui = {}\n",
            self.hotkey,
            self.save_dir.display(),
            self.run_at_startup,
            self.takeover_print,
            self.tool,
            self.color,
            self.stroke,
            self.font_size,
            self.gnome_saved_screenshot_ui,
        )
    }

    pub fn prefs(&self) -> crate::overlay::Prefs {
        crate::overlay::Prefs {
            tool: self.tool,
            color: self.color,
            stroke: self.stroke,
            font_size: self.font_size,
        }
    }

    pub fn set_prefs(&mut self, p: crate::overlay::Prefs) {
        (self.tool, self.color, self.stroke, self.font_size) = (p.tool, p.color, p.stroke, p.font_size);
    }

    pub fn save(&self) -> Result<(), String> {
        let path = settings_path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::write(&path, self.to_text()).map_err(|e| format!("{}: {e}", path.display()))
    }
}

fn parse_bool(value: &str, fallback: bool) -> bool {
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => true,
        "false" | "0" | "no" | "off" => false,
        _ => fallback,
    }
}

fn home_dir() -> PathBuf {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_dir() -> PathBuf {
    if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(home_dir)
            .join("Lightshot")
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home_dir().join(".config"))
            .join("lightshot")
    }
}

fn settings_path() -> PathBuf {
    // The C# app keeps settings.json in %APPDATA%\Lightshot; use another name beside it.
    config_dir().join(if cfg!(windows) { "lightshot-rs.conf" } else { "settings.conf" })
}

/// The user's Pictures folder (XDG_PICTURES_DIR from user-dirs.dirs on Linux).
fn pictures_dir() -> PathBuf {
    let home = home_dir();
    if !cfg!(windows) {
        let dirs = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("user-dirs.dirs");
        if let Some(p) = std::fs::read_to_string(dirs)
            .ok()
            .and_then(|text| xdg_pictures(&text, &home))
        {
            return p;
        }
    }
    home.join("Pictures")
}

fn xdg_pictures(user_dirs: &str, home: &Path) -> Option<PathBuf> {
    let line = user_dirs.lines().find(|l| l.trim_start().starts_with("XDG_PICTURES_DIR="))?;
    let value = line.split_once('=')?.1.trim().trim_matches('"');
    let path = match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(value),
    };
    path.is_absolute().then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_text() {
        let s = Settings {
            hotkey: "Ctrl+Shift+S".into(),
            save_dir: PathBuf::from("/tmp/shots dir"),
            run_at_startup: true,
            takeover_print: false,
            tool: 3,
            color: 9,
            stroke: 7,
            font_size: 8,
            gnome_saved_screenshot_ui: "['Print']".into(),
        };
        assert_eq!(Settings::parse(&s.to_text()), s);
    }

    #[test]
    fn bad_values_keep_defaults() {
        let d = Settings::default();
        let s = Settings::parse("tool = 99\ncolor = -1\nstroke = x\nfont_size = 9\nrun_at_startup = maybe\nnoise\n");
        assert_eq!(s.prefs(), d.prefs());
        assert_eq!(s.run_at_startup, d.run_at_startup);
    }

    #[test]
    #[cfg(unix)]
    fn reads_xdg_pictures_dir() {
        let home = Path::new("/home/me");
        let text = "# comment\nXDG_PICTURES_DIR=\"$HOME/Bilder\"\n";
        assert_eq!(xdg_pictures(text, home), Some(PathBuf::from("/home/me/Bilder")));
        assert_eq!(xdg_pictures("XDG_PICTURES_DIR=\"relative\"", home), None);
    }
}
