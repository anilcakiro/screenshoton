//! System tray icon and main-window show/hide coordination.
//!
//! The tray icon is only visible while the dashboard is hidden: hiding the main
//! window shows the tray, showing the main window hides it again (matching the
//! Wails `WindowHide` / `WindowShow` hooks). A left click on the tray icon
//! toggles the dashboard.

use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

/// Label of the main dashboard window (must match `tauri.conf.json` and `capabilities/default.json`).
pub const MAIN_WINDOW_LABEL: &str = "main";
/// Id of the tray icon registered with Tauri.
pub const TRAY_ID: &str = "tray";

/// Creates the tray icon (initially hidden) with its left-click toggle handler.
pub fn create_tray(app: &AppHandle) -> tauri::Result<()> {
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("ScreenshotOn")
        .show_menu_on_left_click(false)
        .show_menu_on_right_click(false)
        .on_tray_icon_event(|tray, event| {
            // Act on release so a press-and-drag off the icon does not toggle.
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    let tray = builder.build(app)?;
    let _ = tray.set_visible(false);
    Ok(())
}

/// Shows or hides the tray icon when the tray exists.
pub fn set_tray_visible(app: &AppHandle, visible: bool) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_visible(visible);
    }
}

/// Shows and focuses the main window and hides the tray icon.
pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.show();
        let _ = window.set_focus();
    }
    set_tray_visible(app, false);
}

/// Hides the main window and shows the tray icon so the app keeps running.
pub fn hide_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.hide();
    }
    set_tray_visible(app, true);
}

/// Toggles the main window, as done by a left click on the tray icon.
pub fn toggle_main_window(app: &AppHandle) {
    let visible = app
        .get_webview_window(MAIN_WINDOW_LABEL)
        .is_some_and(|window| window.is_visible().unwrap_or(false));
    if visible {
        hide_main_window(app);
    } else {
        show_main_window(app);
    }
}
