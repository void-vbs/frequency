//! The main window, and whether it floats on desktops that place windows side by
//! side. Those float a window that can only have one size, as they do with
//! dialogs, and they decide it when the window appears.

use crate::app::App;
use std::sync::Arc;
use tauri::{AppHandle, LogicalSize, Manager, WebviewWindow};

/// The size it floats with, which shows a whole screen of the app.
const FLOATING: LogicalSize<f64> = LogicalSize::new(960.0, 680.0);
/// What bars and borders may take from the screen.
const BARS: f64 = 70.0;
/// As in tauri.conf.json.
const SMALLEST: LogicalSize<f64> = LogicalSize::new(420.0, 520.0);

pub fn show(handle: &AppHandle) {
    let Some(window) = handle.get_webview_window("main") else { return };
    let floats = handle.try_state::<Arc<App>>().and_then(|app| app.floating_window());
    if let Some(floats) = floats
        && !window.is_visible().unwrap_or(false)
    {
        set_floating(&window, floats);
    }
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
}

/// Makes the desktop decide again, by taking the window away and back.
pub fn show_again(handle: &AppHandle) {
    let Some(window) = handle.get_webview_window("main") else { return };
    if window.is_visible().unwrap_or(false) {
        let _ = window.hide();
        show(handle);
    }
}

fn set_floating(window: &WebviewWindow, floats: bool) {
    let size = floats.then(|| floating_size(window));
    let _ = window.set_min_size(Some(size.unwrap_or(SMALLEST)));
    let _ = window.set_max_size(size);
    if let Some(size) = size {
        let _ = window.set_size(size);
    }
}

/// It may appear on any screen, so it has to fit in the smallest one.
fn floating_size(window: &WebviewWindow) -> LogicalSize<f64> {
    let screens = window.available_monitors().unwrap_or_default();
    screens.iter().fold(FLOATING, |size, screen| {
        let area = screen.size().to_logical::<f64>(screen.scale_factor());
        fit(size, area)
    })
}

fn fit(size: LogicalSize<f64>, screen: LogicalSize<f64>) -> LogicalSize<f64> {
    LogicalSize::new(
        size.width.min(screen.width - BARS).max(SMALLEST.width),
        size.height.min(screen.height - BARS).max(SMALLEST.height),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_fits_in_small_screens() {
        let on = |width, height| fit(FLOATING, LogicalSize::new(width, height));
        assert_eq!(on(1920.0, 1080.0), FLOATING);
        assert_eq!(on(1366.0, 768.0), FLOATING);
        assert_eq!(on(1280.0, 720.0), LogicalSize::new(960.0, 650.0));
        assert_eq!(on(300.0, 300.0), SMALLEST);
    }

    #[test]
    fn the_smallest_size_is_the_one_of_the_configuration() {
        let configuration: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let window = &configuration["app"]["windows"][0];
        assert_eq!(window["minWidth"], SMALLEST.width as u64);
        assert_eq!(window["minHeight"], SMALLEST.height as u64);
    }
}
