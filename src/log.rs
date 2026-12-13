//! A one-line-per-event log in the config folder (lightshot.log), plus stderr.

use std::io::Write;

pub fn write(message: &str) {
    let line = format!("{} {message}\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
    eprint!("{line}");
    let dir = crate::settings::config_dir();
    let _ = std::fs::create_dir_all(&dir);
    // The C# app writes lightshot.log in the same Windows folder.
    let path = dir.join(if cfg!(windows) { "lightshot-rs.log" } else { "lightshot.log" });
    // Keep the log small: start over past 256 KB.
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(line.as_bytes());
    }
}
