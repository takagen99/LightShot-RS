//! "Start Lightshot when I sign in": the HKCU Run key on Windows, an XDG autostart entry on Linux.

pub fn set(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    imp::set(enabled, &exe)
}

#[cfg(windows)]
mod imp {
    use std::path::Path;
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};

    pub fn set(enabled: bool, exe: &Path) -> Result<(), String> {
        let run = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Run", KEY_SET_VALUE)
            .map_err(|e| format!("Run key: {e}"))?;
        // A different value name from the C# app's, so both can be installed.
        if enabled {
            run.set_value("Lightshot-rs", &format!("\"{}\"", exe.display()))
                .map_err(|e| format!("Run key: {e}"))
        } else {
            match run.delete_value("Lightshot-rs") {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("Run key: {e}")),
                _ => Ok(()),
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::{Path, PathBuf};

    fn entry_path() -> PathBuf {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
            });
        config.join("autostart").join("lightshot.desktop")
    }

    pub fn set(enabled: bool, exe: &Path) -> Result<(), String> {
        let path = entry_path();
        if !enabled {
            return match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    Err(format!("{}: {e}", path.display()))
                }
                _ => Ok(()),
            };
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=Lightshot\nExec=\"{}\"\nIcon=lightshot\n\
             Terminal=false\nX-GNOME-Autostart-enabled=true\n",
            exe.display()
        );
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
    }
}
