//! The icon next to the clock.

use crate::app::{App, AppState};
use std::sync::{Arc, Mutex};
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

struct Tray {
    icon: TrayIcon,
    open: MenuItem<Wry>,
    mute: CheckMenuItem<Wry>,
    quit: MenuItem<Wry>,
    /// Picture and language shown now.
    shown: Mutex<Option<(Look, bool)>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Waiting,
    Connected,
    Muted,
}

impl Look {
    fn picture(self) -> tauri::Result<Image<'static>> {
        Image::from_bytes(match self {
            Self::Waiting => include_bytes!("../icons/tray-waiting.png"),
            Self::Connected => include_bytes!("../icons/tray-connected.png"),
            Self::Muted => include_bytes!("../icons/tray-muted.png"),
        })
    }
}

/// Somewhere to find Frequency once its window is closed.
pub fn exists() -> bool {
    #[cfg(target_os = "linux")]
    return crate::system::has_tray();
    #[cfg(not(target_os = "linux"))]
    true
}

/// Started to stay in the tray, but this desktop may have none.
pub fn show_window_without_tray(handle: &AppHandle) {
    #[cfg(target_os = "linux")]
    {
        let handle = handle.clone();
        std::thread::spawn(move || {
            // At sign-in the panel may take longer than we do.
            for _ in 0..20 {
                if exists() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            show_window(&handle);
        });
    }
    #[cfg(not(target_os = "linux"))]
    let _ = handle;
}

pub fn create(handle: &AppHandle, app: &Arc<App>) -> tauri::Result<()> {
    #[cfg(target_os = "linux")]
    if !crate::system::has_tray_library() {
        return Ok(());
    }
    // The words are set by the first `update`.
    let open = MenuItem::with_id(handle, "open", "Frequency", true, None::<&str>)?;
    let mute = CheckMenuItem::with_id(handle, "mute", "Mute", true, false, None::<&str>)?;
    let quit = MenuItem::with_id(handle, "quit", "Quit", true, None::<&str>)?;
    let line = PredefinedMenuItem::separator(handle)?;
    let menu = Menu::with_items(handle, &[&open, &mute, &line, &quit])?;
    let app = app.clone();
    let icon = TrayIconBuilder::with_id("main")
        .icon(Look::Waiting.picture()?)
        .tooltip("Frequency")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |handle, event| match event.id().as_ref() {
            "open" => show_window(handle),
            "mute" => {
                let _ = app.set_muted(!app.state().muted);
            }
            "quit" => app.quit(),
            _ => {}
        })
        .on_tray_icon_event(|icon, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_window(icon.app_handle());
            }
        })
        .build(handle)?;
    handle.manage(Tray { icon, open, mute, quit, shown: Mutex::new(None) });
    Ok(())
}

pub fn show_window(handle: &AppHandle) {
    if let Some(window) = handle.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

pub fn update(handle: &AppHandle, state: &AppState, spanish: bool) {
    let Some(tray) = handle.try_state::<Tray>() else { return };
    // The system ticks the item by itself when clicked, so always correct it.
    let _ = tray.mute.set_checked(state.muted);
    let look = match (state.connected(), state.muted) {
        (_, true) => Look::Muted,
        (true, false) => Look::Connected,
        (false, false) => Look::Waiting,
    };
    // Not held below: those calls wait for the main thread, which may be here too.
    let before = tray.shown.lock().unwrap_or_else(|e| e.into_inner()).replace((look, spanish));
    if before == Some((look, spanish)) {
        return;
    }
    if let Ok(picture) = look.picture() {
        let _ = tray.icon.set_icon(Some(picture));
    }
    let words = if spanish {
        ["Abrir Frequency", "Silenciar", "Salir", "esperando al teléfono", "conectado", "silenciado"]
    } else {
        ["Open Frequency", "Mute", "Quit", "waiting for the phone", "connected", "muted"]
    };
    let _ = tray.open.set_text(words[0]);
    let _ = tray.mute.set_text(words[1]);
    let _ = tray.quit.set_text(words[2]);
    let _ = tray.icon.set_tooltip(Some(format!("Frequency: {}", words[3 + look as usize])));
}
