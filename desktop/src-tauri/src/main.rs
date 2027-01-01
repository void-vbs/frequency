// No console window behind the app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
#[cfg_attr(windows, path = "cable/windows.rs")]
#[cfg_attr(target_os = "linux", path = "cable/linux.rs")]
mod cable;
mod settings;
mod sound;
#[cfg_attr(windows, path = "system/windows.rs")]
#[cfg_attr(target_os = "linux", path = "system/linux.rs")]
mod system;
mod tray;
mod window;

use app::{App, AppState, Failure, Pairing};
use std::sync::Arc;
use tauri::{Manager, State, WindowEvent};

/// Given at sign-in, to start in the tray.
const HIDDEN: &str = "--hidden";

type Shared<'a> = State<'a, Arc<App>>;

#[tauri::command]
fn get_state(app: Shared) -> AppState {
    app.state()
}

#[tauri::command(async)]
fn update_settings(app: Shared, patch: serde_json::Value) -> Result<AppState, Failure> {
    app.update_settings(&patch)?;
    Ok(app.state())
}

#[tauri::command]
fn start_pairing(app: Shared) -> Result<Pairing, Failure> {
    app.start_pairing()
}

#[tauri::command]
fn cancel_pairing(app: Shared) {
    app.cancel_pairing();
}

#[tauri::command(async)]
fn set_muted(app: Shared, muted: bool) -> Result<(), Failure> {
    app.set_muted(muted)
}

#[tauri::command(async)]
fn disconnect(app: Shared) {
    app.disconnect();
}

#[tauri::command(async)]
fn forget_phone(app: Shared, id: &str) -> Result<(), Failure> {
    app.forget_phone(id)
}

#[tauri::command(async)]
fn refresh_devices(app: Shared) -> AppState {
    app.refresh_devices();
    app.state()
}

#[tauri::command(async)]
fn install_cable(app: Shared) -> Result<(), Failure> {
    app.install_cable()
}

#[tauri::command(async)]
fn rename_cable_mic(app: Shared, original: bool) -> Result<AppState, Failure> {
    app.rename_cable_mic(original)?;
    Ok(app.state())
}

#[tauri::command(async)]
fn open_firewall(app: Shared) -> Result<AppState, Failure> {
    app.open_firewall()?;
    Ok(app.state())
}

#[tauri::command(async)]
fn start_recording(app: Shared) -> Result<(), Failure> {
    app.start_recording()
}

#[tauri::command(async)]
fn stop_recording(app: Shared) -> Result<String, Failure> {
    app.stop_recording()
}

#[tauri::command(async)]
fn read_recording(app: Shared) -> Result<tauri::ipc::Response, Failure> {
    app.read_recording().map(tauri::ipc::Response::new)
}

#[tauri::command(async)]
fn open_recordings(app: Shared) -> Result<(), Failure> {
    app.open_recordings()
}

#[tauri::command(async)]
fn open_url(url: &str) -> Result<(), Failure> {
    if !app::may_open(url) {
        return Err("url_not_allowed");
    }
    if system::open(url) { Ok(()) } else { Err("open_failed") }
}

fn main() {
    #[cfg(windows)]
    // For the installer and the button in Settings, as administrator.
    if let Some(task) = cable::Task::from_arguments(std::env::args()) {
        std::process::exit(cable::run(task) as i32);
    }
    system::prepare();
    let result = tauri::Builder::default()
        // First, so that a second copy ends before it touches anything.
        .plugin(tauri_plugin_single_instance::init(|handle, _, _| window::show(handle)))
        .plugin(tauri_plugin_autostart::Builder::new().args([HIDDEN]).build())
        .invoke_handler(tauri::generate_handler![
            get_state,
            update_settings,
            start_pairing,
            cancel_pairing,
            set_muted,
            disconnect,
            forget_phone,
            refresh_devices,
            install_cable,
            rename_cable_mic,
            open_firewall,
            start_recording,
            stop_recording,
            read_recording,
            open_recordings,
            open_url,
        ])
        .setup(|tauri| {
            let handle = tauri.handle();
            let app = App::new(handle.clone())?;
            handle.manage(app.clone());
            tray::create(handle, &app)?;
            app.run();
            if !std::env::args().any(|a| a == HIDDEN) {
                window::show(handle);
            } else {
                tray::show_window_without_tray(handle);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.state::<Arc<App>>();
                api.prevent_close();
                if app.close_to_tray() && tray::exists() {
                    let _ = window.hide();
                } else {
                    app.quit();
                }
            }
        })
        .run(tauri::generate_context!());
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
