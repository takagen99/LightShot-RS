<p align="center"><img src="docs/screenshots/app-icon.png" width="96" alt="LightShot-RS icon"></p>

# LightShot-RS

[![Made with Slint](https://img.shields.io/badge/Made_with-Slint-2379F4)](https://slint.dev)

A fast, lightweight screenshot tool that lives in the tray, for Linux (x64 and arm64, including
the NVIDIA GB10 / DGX Spark) and Windows. It is written in Rust with [Slint](https://slint.dev)
and is a port of [RoeSnip](https://github.com/roe69/roesnip) by Roe, with RoeSnip's look and feel,
a dark pink accent, and a smaller feature set. The Windows program is one 12 MB file.

Press the hotkey, drag over the frozen screen, mark it up, then copy or save.

## Screenshots

![Annotating a selection: highlighter, a picked rectangle with its handles, an arrow, text and pixelate](docs/screenshots/annotate.png)
*Annotating a selection. The rectangle is picked: drag it to move it, or drag its handles to
resize it.*

![A fresh selection with its size badge and the toolbar](docs/screenshots/select.png)
*A fresh selection: dashed edge, corner brackets, the size badge and the two-row toolbar.*

| | |
| --- | --- |
| ![Settings](docs/screenshots/settings.png) | ![Recording a new hotkey](docs/screenshots/settings-hotkey.png) |
| **Settings**: hotkey, PrintScreen takeover, save folder, start at sign-in | **Change the hotkey**: click it, then press the new combination |
| ![Saved toast](docs/screenshots/toast-saved.png) | ![Copied toast](docs/screenshots/toast-copied.png) |
| **Saved**: click the toast to show the file | **Copied** to the clipboard |

The desktop in these pictures is made up. `cargo run --features screenshots --
--render-screenshots docs/screenshots` draws them again.

## What it does

- **Tray app.** Press the hotkey (PrintScreen by default), or left-click the tray icon. The tray
  menu has Capture, Open save folder, Settings and Quit.
- **Freeze, then select.** Every monitor is frozen and dimmed. Drag out a region on any monitor,
  then move it, or resize it by its edges and corners.
- **Annotate.** Rectangle, ellipse, arrow, line, freehand, highlighter, pixelate and text, with
  10 colors, stroke sizes from 1 to 32 px and text sizes from 8 to 72 pt.
- **Edit what you drew.** A new shape is picked straight away. Click any shape's line to pick it
  with any tool. Drag it to move it, or drag its handles to resize it; lines and arrows have one
  handle at each end. Delete or Backspace removes it. Undo and redo (Ctrl+Z, Ctrl+Y) cover every
  change.
- **Copy or save.**
  - **Copy** (Enter or Ctrl+C) puts the image on the clipboard.
  - **Save** (Ctrl+S) writes `Lightshot_YYYY-MM-DD_HH-MM-SS.png` to the save folder
    (`Pictures/Lightshot` by default).
  - A toast confirms either one; click the Save toast to show the file.
  - Esc cancels. Enter or Ctrl+C with nothing selected copies the whole monitor.
- **Settings.**
  - Record the hotkey by pressing it, for example Ctrl+PrintScreen or Ctrl+Insert.
  - Take PrintScreen over from Snipping Tool (Windows) or GNOME's screenshot tool (Linux).
  - Choose the save folder, and whether to start at sign-in.
- **No update checks** and no network access.

Compared with RoeSnip, LightShot-RS leaves out:
- HDR capture and tone mapping (JPEG XR export, the nits loupe);
- the color picker;
- screen recording;
- upload and share providers;
- selections that span several monitors.

## Command line

```
lightshot              start the tray app (a second launch opens Settings in the running one)
lightshot --capture    take a screenshot (starts the tray app first if needed)
lightshot --settings   open Settings
lightshot --quit       quit the running tray app
```

## Build and install on the NVIDIA GB10 (DGX Spark, arm64)

Run these steps on the GB10 itself. They also work on other Ubuntu or Debian machines, arm64 or
x64. [docs/BUILD-LINUX.md](docs/BUILD-LINUX.md) has the details, first-run notes and
troubleshooting.

```sh
# 1. Build tools
sudo apt update
sudo apt install -y git curl build-essential pkg-config \
    libfontconfig1-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
cargo install cargo-deb

# 2. Source
git clone https://github.com/takagen99/LightShot-RS.git
cd LightShot-RS

# 3. Test and build the package
cargo test --release
cargo deb                 # target/debian/lightshot_0.1.0-1_arm64.deb

# 4. Install
sudo apt install ./target/debian/lightshot_*_arm64.deb
```

Then start **Lightshot** from the applications menu. On GNOME (Wayland, the default):
- Lightshot adds a keyboard shortcut named "Lightshot" under Settings > Keyboard > Custom
  Shortcuts.
- GNOME asks once whether Lightshot may take screenshots; allow it.
- The tray icon needs the AppIndicator extension, which DGX OS and Ubuntu enable by default.

## Build on Windows

```powershell
cargo build --release     # target\release\lightshot.exe
cargo test
```

## How it works

| System | Capture | Hotkey |
| --- | --- | --- |
| Windows | GDI copy of the whole desktop | RegisterHotKey |
| Linux, X11 | XGetImage of the root window | XGrabKey |
| Linux, Wayland | xdg-desktop-portal Screenshot | A GNOME custom shortcut that runs `lightshot --capture` |

- On Wayland, apps can neither read the screen nor grab keys, so Lightshot asks the screenshot
  portal. It also writes a GNOME keyboard shortcut with `gsettings`.
- When PrintScreen is the hotkey, Lightshot takes PrintScreen from GNOME's screenshot tool, and
  gives it back when you untick that option.
- On other Wayland desktops, bind `lightshot --capture` to a key yourself.
- On Windows, the overlay windows are created once and reused, with Windows' open and close
  animations switched off, so captures appear and disappear instantly.
- On an HDR Windows desktop, GDI returns Windows' own SDR conversion, which looks washed out.
  RoeSnip's HDR path is not part of this port.

| What | Windows | Linux |
| --- | --- | --- |
| Settings | `%APPDATA%\Lightshot\lightshot-rs.conf` | `~/.config/lightshot/settings.conf` |
| Log | `%APPDATA%\Lightshot\lightshot-rs.log` | `~/.config/lightshot/lightshot.log` |
| Start at sign-in | `HKCU\...\Run\Lightshot-rs` | `~/.config/autostart/lightshot.desktop` |

## Credits

- **[RoeSnip](https://github.com/roe69/roesnip)** by Roe (MIT). LightShot-RS is a Rust port of
  RoeSnip, and the C# source was its reference throughout. Taken from RoeSnip:
  - the design tokens, the toolbar layout and its icon shapes;
  - the selection border and corner brackets, the size badge and the default palette;
  - the stroke and text size presets, the Settings layout and the toast;
  - the GNOME PrintScreen takeover and the app icon design.
  RoeSnip's copyright notice is kept in [LICENSE](LICENSE).
- **[Slint](https://slint.dev)**, the UI toolkit, used under the Slint Royalty-free License 2.0.
  That license asks for the "Made with Slint" attribution shown at the top of this page.
- **[ImageView-RS](https://github.com/takagen99/ImageView-RS)**: the project layout, build
  profile, `.deb` packaging and GB10 build guide follow it.
- **Rust crates**, with thanks to their authors:

  | Crate | Used for | License |
  | --- | --- | --- |
  | [tiny-skia](https://github.com/linebender/tiny-skia) | Drawing annotations and the tray icon | BSD-3-Clause |
  | [ab_glyph](https://github.com/alexheretic/ab-glyph) | Text annotations | Apache-2.0 |
  | [png](https://github.com/image-rs/image-png) | Saving and reading PNG | MIT or Apache-2.0 |
  | [arboard](https://github.com/1Password/arboard) | Clipboard | MIT or Apache-2.0 |
  | [global-hotkey](https://github.com/tauri-apps/global-hotkey) | Hotkey on Windows and X11 | MIT or Apache-2.0 |
  | [tray-icon](https://github.com/tauri-apps/tray-icon) | Tray icon on Windows | MIT or Apache-2.0 |
  | [ksni](https://github.com/iovxw/ksni) | Tray icon on Linux | Unlicense |
  | [zbus](https://github.com/z-galaxy/zbus) | The screenshot portal on Wayland | MIT |
  | [x11rb](https://github.com/psychon/x11rb) | X11 capture and monitors | MIT or Apache-2.0 |
  | [rfd](https://github.com/PolyMeilex/rfd) | The folder picker | MIT |
  | [chrono](https://github.com/chronotope/chrono) | File names with the date | MIT or Apache-2.0 |
  | [windows-sys](https://github.com/microsoft/windows-rs) | Windows capture, named pipe, DPI | MIT or Apache-2.0 |
  | [winreg](https://github.com/gentoo90/winreg-rs) | Start at sign-in, Snipping Tool setting | MIT |
  | [winresource](https://github.com/BenjaminRi/winresource) | The `.exe` icon | MIT |
  | [cargo-deb](https://github.com/kornelski/cargo-deb) | The Debian package | MIT |

## Not affiliated with Lightshot by Skillbrains

LightShot-RS is an independent open-source project. It is not affiliated with, endorsed by or
connected to Skillbrains or their Lightshot screenshot tool.

## License

MIT. See [LICENSE](LICENSE). This keeps RoeSnip's copyright notice (Copyright (c) 2026 Roe)
alongside this port's.
