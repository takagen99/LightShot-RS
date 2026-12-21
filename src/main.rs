// No console window on Windows.
#![windows_subsystem = "windows"]

//! Lightshot: a lightweight tray screenshot tool. Press the hotkey, drag a region over the
//! frozen screen, annotate it, then copy it or save it as PNG.

mod annotate;
mod capture;
#[cfg(feature = "screenshots")]
mod docshots;
mod hotkey;
mod icon;
mod ipc;
mod log;
mod output;
mod overlay;
mod settings;
mod startup;
mod toast;
mod tray;
#[cfg(target_os = "linux")]
mod x11_focus;

use settings::Settings;
use slint::ComponentHandle;
use std::cell::{Cell, RefCell};

slint::include_modules!();

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Things the tray, the hotkey and other processes ask the app to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Capture,
    Settings,
    OpenFolder,
    Quit,
}

impl Command {
    fn as_str(self) -> &'static str {
        match self {
            Command::Capture => "capture",
            Command::Settings => "settings",
            Command::OpenFolder => "open-folder",
            Command::Quit => "quit",
        }
    }

    fn parse(text: &str) -> Option<Command> {
        [Command::Capture, Command::Settings, Command::OpenFolder, Command::Quit]
            .into_iter()
            .find(|c| c.as_str() == text)
    }
}

/// Runs `command` on the UI thread. Callable from any thread.
pub fn post(command: Command) {
    let _ = slint::invoke_from_event_loop(move || handle(command));
}

struct App {
    settings: Settings,
    hotkeys: hotkey::Hotkeys,
    hotkey_note: String,
    font: Option<ab_glyph::FontArc>,
    settings_window: Option<SettingsWindow>,
    _tray: Option<tray::Tray>,
}

/// What the next window created is, for the attributes it needs at creation (see `run`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WindowKind {
    Normal,
    /// A capture overlay: not in the taskbar.
    Overlay,
    /// A toast: not in the taskbar, never takes focus.
    Toast,
    /// An overlay created ahead of time, off screen: like Overlay, but must not take focus.
    OverlayPrewarm,
}

/// Marks the next window created as `kind`. Call right before `SomeWindow::new()`.
pub fn next_window(kind: WindowKind) {
    NEXT_WINDOW.set(kind);
}

thread_local! {
    static NEXT_WINDOW: Cell<WindowKind> = const { Cell::new(WindowKind::Normal) };
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static CAPTURING: Cell<bool> = const { Cell::new(false) };
}

fn with_app<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|app| app.borrow_mut().as_mut().map(f))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("lightshot {VERSION}");
        return;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "lightshot {VERSION}\n\nUsage: lightshot [--capture | --settings]\n\n  \
             (no option)  start the tray app\n  \
             --capture    take a screenshot (starts the tray app if it is not running)\n  \
             --settings   open the Settings window\n  \
             --quit       quit the running tray app"
        );
        return;
    }
    #[cfg(feature = "screenshots")]
    if args.first().is_some_and(|a| a == "--render-screenshots") {
        let dir = args.get(1).map_or_else(|| "docs/screenshots".into(), std::path::PathBuf::from);
        if let Err(e) = docshots::run(dir) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    let first = if args.iter().any(|a| a == "--capture") {
        Some(Command::Capture)
    } else if args.iter().any(|a| a == "--settings") {
        Some(Command::Settings)
    } else if args.iter().any(|a| a == "--quit") {
        Some(Command::Quit)
    } else {
        None
    };

    // A second launch hands its request to the running app; a plain one opens Settings there,
    // so starting Lightshot again visibly does something.
    if ipc::send(first.unwrap_or(Command::Settings).as_str()) {
        return;
    }
    if first == Some(Command::Quit) {
        return;
    }

    if let Err(e) = run(first) {
        log::write(&format!("Lightshot could not start: {e}"));
        std::process::exit(1);
    }
}

/// Picks Slint's winit backend (with `renderer`, or the default one) and the per-window
/// attributes that `next_window` asks for.
pub fn select_backend(renderer: Option<&str>) -> Result<(), String> {
    let mut selector = slint::BackendSelector::new().backend_name("winit".into());
    if let Some(r) = renderer {
        selector = selector.renderer_name(r.into());
    }
    selector
        .with_winit_window_attributes_hook(|attrs| {
            let kind = NEXT_WINDOW.replace(WindowKind::Normal);
            #[cfg(windows)]
            let attrs = {
                use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
                attrs.with_skip_taskbar(kind != WindowKind::Normal)
            };
            // On X11 the overlay bypasses the window manager (override-redirect): GNOME Shell
            // then shows and hides it instantly instead of zooming it in and out, and it covers
            // the top bar without going fullscreen. Ignored on Wayland.
            #[cfg(target_os = "linux")]
            let attrs = {
                use slint::winit_030::winit::platform::x11::WindowAttributesExtX11;
                attrs.with_override_redirect(kind == WindowKind::Overlay && !capture::is_wayland())
            };
            attrs.with_active(!matches!(kind, WindowKind::Toast | WindowKind::OverlayPrewarm))
        })
        .select()
        .map_err(|e| e.to_string())
}

fn run(first: Option<Command>) -> Result<(), String> {
    select_backend(None)?;
    ipc::serve(|text| match Command::parse(&text) {
        Some(command) => post(command),
        None => log::write(&format!("ignored unknown command {text:?}")),
    })?;

    let mut settings = Settings::load();
    // The startup entry names this exe's path; rewrite it so a moved or rebuilt-elsewhere
    // Lightshot still starts at sign-in.
    if settings.run_at_startup
        && let Err(e) = startup::set(true)
    {
        log::write(&format!("could not refresh the startup entry: {e}"));
    }
    let mut hotkeys = hotkey::Hotkeys::default();
    let hotkey_note = match hotkeys.apply(&mut settings) {
        Ok(applied) => {
            if applied.settings_changed {
                let _ = settings.save();
            }
            applied.note
        }
        Err(e) => {
            log::write(&e);
            e
        }
    };
    let tray = match tray::create(&format!("Lightshot {VERSION} ({})", settings.hotkey)) {
        Ok(t) => Some(t),
        Err(e) => {
            log::write(&e);
            None
        }
    };
    APP.with(|app| {
        *app.borrow_mut() = Some(App {
            settings,
            hotkeys,
            hotkey_note,
            font: annotate::load_font(),
            settings_window: None,
            _tray: tray,
        })
    });
    // Overlay windows ready before the first capture (see overlay::prewarm).
    let _ = slint::invoke_from_event_loop(overlay::prewarm);
    if let Some(command) = first {
        post(command);
    }
    slint::run_event_loop_until_quit().map_err(|e| e.to_string())
}

fn handle(command: Command) {
    match command {
        Command::Capture => start_capture(),
        Command::Settings => open_settings(),
        Command::OpenFolder => {
            if let Some(dir) = with_app(|a| a.settings.save_dir.clone()) {
                let _ = std::fs::create_dir_all(&dir);
                open_folder(&dir);
            }
        }
        Command::Quit => {
            let _ = slint::quit_event_loop();
        }
    }
}

fn start_capture() {
    if CAPTURING.get() || overlay::is_open() {
        return;
    }
    CAPTURING.set(true);
    // The Wayland portal can take a moment (and may ask for permission): keep the UI thread free.
    std::thread::spawn(|| {
        let result = capture::capture_desktop();
        let _ = slint::invoke_from_event_loop(move || {
            let opened = result.and_then(|frame| {
                let options = with_app(|a| overlay::Options {
                    save_dir: a.settings.save_dir.clone(),
                    font: a.font.clone(),
                    prefs: a.settings.prefs(),
                })
                .ok_or("the app is not running")?;
                overlay::open(frame, options)
            });
            if let Err(e) = opened {
                CAPTURING.set(false);
                log::write(&format!("capture failed: {e}"));
                toast::show("Capture failed", &e, true, None, 6000);
            }
        });
    });
}

/// Called by the overlay once its windows are closed.
pub fn session_finished(outcome: overlay::Outcome, prefs: overlay::Prefs) {
    CAPTURING.set(false);
    with_app(|a| {
        if a.settings.prefs() != prefs {
            a.settings.set_prefs(prefs);
            let _ = a.settings.save();
        }
    });
    let result = match outcome {
        overlay::Outcome::Cancelled => Ok(()),
        overlay::Outcome::Copy(image) => output::copy_to_clipboard(&image).map(|()| {
            toast::show(
                "Copied to the clipboard",
                &format!("{} x {} pixels", image.width, image.height),
                false,
                None,
                3000,
            );
        }),
        overlay::Outcome::Save(image, dir) => output::save_png(&image, &dir).map(|path| {
            log::write(&format!("saved {}", path.display()));
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let folder = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
            toast::show(
                &format!("Saved {name}"),
                &format!("to {folder}  ·  click to show it"),
                false,
                Some(path),
                6000,
            );
        }),
    };
    if let Err(e) = result {
        log::write(&e);
        toast::show("Lightshot", &e, true, None, 6000);
    }
}

fn open_settings() {
    let existing = with_app(|a| a.settings_window.as_ref().map(|w| w.clone_strong())).flatten();
    if let Some(window) = existing {
        let _ = window.show();
        return;
    }
    let Ok(window) = SettingsWindow::new() else {
        return;
    };
    let Some((settings, note)) = with_app(|a| (a.settings.clone(), a.hotkey_note.clone())) else {
        return;
    };
    window.set_hotkey(settings.hotkey.clone().into());
    window.set_save_dir(settings.save_dir.display().to_string().into());
    window.set_run_at_startup(settings.run_at_startup);
    window.set_takeover_print(settings.takeover_print);
    window.set_hotkey_note(note.into());
    let (show_takeover, label, takeover_note) = takeover_option();
    window.set_show_takeover(show_takeover);
    window.set_takeover_label(label.into());
    window.set_takeover_note(takeover_note.into());

    let weak = window.as_weak();
    window.on_record_hotkey(move || {
        if let Some(w) = weak.upgrade() {
            start_recording(&w);
        }
    });
    let weak = window.as_weak();
    window.window().on_close_requested(move || {
        if let Some(w) = weak.upgrade() {
            stop_recording(&w, None);
        }
        slint::CloseRequestResponse::HideWindow
    });
    let weak = window.as_weak();
    window.on_browse(move || {
        let Some(w) = weak.upgrade() else { return };
        let start = std::path::PathBuf::from(w.get_save_dir().as_str());
        if let Some(dir) = rfd::FileDialog::new().set_directory(start).pick_folder() {
            w.set_save_dir(dir.display().to_string().into());
        }
    });
    let weak = window.as_weak();
    window.on_cancel(move || {
        if let Some(w) = weak.upgrade() {
            stop_recording(&w, None);
            let _ = w.hide();
        }
    });
    let weak = window.as_weak();
    window.on_save(move || {
        let Some(w) = weak.upgrade() else { return };
        stop_recording(&w, None);
        match save_settings(&w) {
            Ok(()) => {
                let _ = w.hide();
            }
            Err(e) => w.set_status(e.into()),
        }
    });
    let _ = window.show();
    // Like RoeSnip: centered on its screen and not resizable.
    let weak = window.as_weak();
    let _ = slint::spawn_local(async move {
        use slint::winit_030::WinitWindowAccessor;
        let Some(w) = weak.upgrade() else { return };
        let Ok(native) = w.window().winit_window().await else { return };
        native.set_resizable(false);
        watch_hotkey_keys(&w);
        if let Some(monitor) = native.current_monitor() {
            let (m, size) = (monitor.position(), monitor.size());
            let outer = native.outer_size();
            let x = m.x + (size.width as i32 - outer.width as i32) / 2;
            let y = m.y + (size.height as i32 - outer.height as i32) / 2;
            native.set_outer_position(slint::winit_030::winit::dpi::PhysicalPosition::new(x, y));
        }
    });
    with_app(|a| a.settings_window = Some(window));
}

/// Starts recording a new hotkey in the Settings window.
fn start_recording(w: &SettingsWindow) {
    if w.get_recording() {
        return;
    }
    w.set_status("".into());
    w.set_recording(true);
    with_app(|a| a.hotkeys.suspend());
}

/// Ends recording, taking `hotkey` when one was pressed. The new hotkey only takes effect on Save;
/// until then the current one works again.
fn stop_recording(w: &SettingsWindow, hotkey: Option<String>) {
    if !w.get_recording() {
        return;
    }
    w.set_recording(false);
    if let Some(hotkey) = hotkey {
        w.set_hotkey(hotkey.into());
    }
    with_app(|a| {
        let App { hotkeys, settings, .. } = a;
        hotkeys.resume(settings);
    });
}

/// Reads key presses straight from the window system while recording: Slint's own key events
/// don't carry PrintScreen, and Windows only reports PrintScreen when it is released.
fn watch_hotkey_keys(w: &SettingsWindow) {
    use slint::winit_030::winit::event::{ElementState, WindowEvent};
    use slint::winit_030::winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
    use slint::winit_030::{EventResult, WinitWindowAccessor};

    let weak = w.as_weak();
    let mods = Cell::new(ModifiersState::empty());
    w.window().on_winit_window_event(move |_, event| {
        let Some(w) = weak.upgrade() else {
            return EventResult::Propagate;
        };
        if let WindowEvent::ModifiersChanged(m) = event {
            mods.set(m.state());
        }
        if !w.get_recording() {
            return EventResult::Propagate;
        }
        match event {
            WindowEvent::Focused(false) => {
                stop_recording(&w, None);
                EventResult::Propagate
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else {
                    return EventResult::PreventDefault;
                };
                let m = mods.get();
                let pressed = event.state == ElementState::Pressed;
                if code == KeyCode::Escape && m.is_empty() {
                    if pressed {
                        stop_recording(&w, None);
                    }
                } else if pressed || code == KeyCode::PrintScreen {
                    let name = format!("{code:?}");
                    let is_modifier = ["Control", "Shift", "Alt", "Super", "Meta"]
                        .iter()
                        .any(|m| name.starts_with(m));
                    if !is_modifier {
                        match hotkey::from_key(&name, m.control_key(), m.shift_key(), m.alt_key(), m.super_key()) {
                            Some(hotkey) => stop_recording(&w, Some(hotkey)),
                            None => w.set_status(format!("{name} can't be used as a hotkey; try another key.").into()),
                        }
                    }
                }
                EventResult::PreventDefault
            }
            _ => EventResult::Propagate,
        }
    });
}

/// Whether to offer "take over PrintScreen" on this system, with its label and note.
fn takeover_option() -> (bool, &'static str, &'static str) {
    const LABEL: &str = "PrintScreen opens Lightshot (replaces the system screenshot key)";
    if cfg!(windows) {
        return (true, LABEL, "Unticked, Snipping Tool gets PrintScreen back. Windows may need a sign-out to notice.");
    }
    #[cfg(target_os = "linux")]
    if capture::is_wayland() {
        return (true, LABEL, "Unticked, GNOME's screenshot tool gets PrintScreen back.");
    }
    (false, "", "")
}

fn save_settings(w: &SettingsWindow) -> Result<(), String> {
    let hotkey = w.get_hotkey().trim().to_string();
    hotkey::validate(&hotkey)?;
    let save_dir = std::path::PathBuf::from(w.get_save_dir().trim());
    if save_dir.as_os_str().is_empty() {
        return Err("Choose a save folder.".into());
    }
    let run_at_startup = w.get_run_at_startup();
    let takeover = w.get_takeover_print();
    let note = with_app(|a| -> Result<String, String> {
        let old = a.settings.clone();
        let mut new = Settings {
            hotkey,
            save_dir,
            run_at_startup,
            takeover_print: takeover,
            ..old.clone()
        };
        let applied = a.hotkeys.apply(&mut new)?;
        if new.run_at_startup != old.run_at_startup {
            startup::set(new.run_at_startup)?;
        }
        new.save()?;
        a.settings = new;
        a.hotkey_note = applied.note.clone();
        Ok(applied.note)
    })
    .ok_or("the app is not running")??;
    w.set_hotkey_note(note.into());
    w.set_status("".into());
    Ok(())
}

fn open_folder(dir: &std::path::Path) {
    let program = if cfg!(windows) { "explorer" } else { "xdg-open" };
    if let Err(e) = std::process::Command::new(program).arg(dir).spawn() {
        log::write(&format!("could not open {}: {e}", dir.display()));
    }
}

#[cfg(test)]
mod tests {
    use super::Command;

    #[test]
    fn commands_round_trip() {
        for c in [Command::Capture, Command::Settings, Command::OpenFolder, Command::Quit] {
            assert_eq!(Command::parse(c.as_str()), Some(c));
        }
        assert_eq!(Command::parse("rm -rf"), None);
    }
}
