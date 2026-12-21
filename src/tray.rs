//! The tray icon and its menu. Windows: tray-icon (Shell_NotifyIcon). Linux: ksni, a D-Bus
//! StatusNotifierItem (GNOME shows it with the AppIndicator extension, which Ubuntu and DGX OS
//! enable by default). No GTK either way.

use crate::{Command, post};

pub struct Tray {
    #[cfg(windows)]
    _icon: tray_icon::TrayIcon,
    #[cfg(target_os = "linux")]
    _handle: ksni::blocking::Handle<LinuxTray>,
}

const ITEMS: [(&str, Command); 4] = [
    ("Capture", Command::Capture),
    ("Open save folder", Command::OpenFolder),
    ("Settings…", Command::Settings),
    ("Quit Lightshot", Command::Quit),
];

#[cfg(windows)]
pub fn create(tooltip: &str) -> Result<Tray, String> {
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let menu = Menu::new();
    let mut ids = Vec::new();
    for (i, (label, command)) in ITEMS.iter().enumerate() {
        if i == ITEMS.len() - 1 {
            menu.append(&PredefinedMenuItem::separator()).map_err(|e| e.to_string())?;
        }
        let item = MenuItem::new(*label, true, None);
        ids.push((item.id().clone(), *command));
        menu.append(&item).map_err(|e| e.to_string())?;
    }
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
        if let Some((_, command)) = ids.iter().find(|(id, _)| *id == event.id) {
            post(*command);
        }
    })));
    TrayIconEvent::set_event_handler(Some(|event: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            post(Command::Capture);
        }
    }));
    let icon = Icon::from_rgba(crate::icon::rgba(32), 32, 32).map_err(|e| e.to_string())?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip(tooltip)
        .with_icon(icon)
        .build()
        .map_err(|e| e.to_string())?;
    Ok(Tray { _icon: tray })
}

#[cfg(target_os = "linux")]
pub struct LinuxTray {
    tooltip: String,
}

#[cfg(target_os = "linux")]
impl ksni::Tray for LinuxTray {
    fn id(&self) -> String {
        "lightshot".into()
    }

    fn title(&self) -> String {
        "Lightshot".into()
    }

    fn icon_name(&self) -> String {
        // Installed by the .deb; the pixmap below covers a run from the build folder.
        "lightshot".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        [22u32, 32, 48]
            .iter()
            .map(|&size| {
                // StatusNotifierItem wants ARGB32 in network byte order.
                let data = crate::icon::rgba(size)
                    .as_chunks::<4>().0.iter()
                    .flat_map(|p| [p[3], p[0], p[1], p[2]])
                    .collect();
                ksni::Icon { width: size as i32, height: size as i32, data }
            })
            .collect()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip { title: self.tooltip.clone(), ..Default::default() }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        post(Command::Capture);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{MenuItem, StandardItem};
        let mut items = Vec::new();
        for (i, (label, command)) in ITEMS.iter().enumerate() {
            if i == ITEMS.len() - 1 {
                items.push(MenuItem::Separator);
            }
            let command = *command;
            items.push(
                StandardItem {
                    label: (*label).into(),
                    activate: Box::new(move |_: &mut Self| post(command)),
                    ..Default::default()
                }
                .into(),
            );
        }
        items
    }
}

#[cfg(target_os = "linux")]
pub fn create(tooltip: &str) -> Result<Tray, String> {
    use ksni::blocking::TrayMethods;
    // Started at login, LightShot can come up before GNOME Shell's AppIndicator extension
    // provides the StatusNotifierWatcher. Keep the tray service running and register once
    // the watcher appears (or comes back after a shell restart) instead of giving up.
    let handle = LinuxTray { tooltip: tooltip.into() }
        .assume_sni_available(true)
        .spawn()
        .map_err(|e| format!("tray icon unavailable (no StatusNotifier host?): {e}"))?;
    Ok(Tray { _handle: handle })
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn create(_tooltip: &str) -> Result<Tray, String> {
    Err("no tray icon on this system".into())
}
