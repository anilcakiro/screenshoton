//! Tauri command handlers exposed to the React frontend (`frontend/src/lib/backend.ts`).
//!
//! Commands that touch the disk, clipboard, network or image encoding are marked
//! `#[tauri::command(async)]`, which runs them on Tauri's blocking thread pool
//! instead of the UI thread. Fallible commands reject with [`AppError`], which
//! serializes to a plain string message.
//!
//! Handlers reach the shared state through [`state::global_state`] so they need
//! no borrowed `State` arguments and stay compatible with the blocking pool.

use std::sync::Arc;

use tauri::command;

use crate::capture_ops;
use crate::error::AppError;
use crate::history;
use crate::imaging;
use crate::models::{AppSettings, HistoryItem, UpdateInfo};
use crate::overlay;
use crate::paths;
use crate::settings as settings_service;
use crate::state::{self, AppState};
use crate::theme;
use crate::tray;
use crate::updater;
use crate::window_drag;

/// Returns the shared application state installed during `setup`.
fn app_state() -> Result<Arc<AppState>, AppError> {
    state::global_state()
        .cloned()
        .ok_or_else(|| AppError::msg("uygulama durumu hazır değil"))
}

// --- settings & theme -------------------------------------------------------

/// Returns the current settings.
#[command]
pub fn get_settings() -> AppSettings {
    app_state()
        .map(|state| state.settings())
        .unwrap_or_default()
}

/// Normalizes, validates, persists and applies new settings.
#[command(async)]
pub fn save_settings(settings: AppSettings) -> Result<(), AppError> {
    let state = app_state()?;
    settings_service::save_settings(&state, settings)
}

/// Returns the current Windows app theme (`"dark"` or `"light"`).
#[command(async)]
pub fn get_theme() -> String {
    theme::system_theme().to_string()
}

/// Resolves the folder screenshots are saved into (configured or default).
#[command(async)]
pub fn get_save_dir() -> String {
    let configured = app_state()
        .map(|state| state.settings().save_dir)
        .unwrap_or_default();
    paths::resolve_save_dir(&configured)
}

/// Opens the native folder picker and returns the chosen folder, or `null` when cancelled.
#[command(async)]
pub fn pick_save_dir() -> Result<Option<String>, AppError> {
    let current = get_save_dir();
    let picked = rfd::FileDialog::new()
        .set_title("Kayıt klasörünü seç")
        .set_directory(&current)
        .pick_folder();
    Ok(picked.map(|path| path.to_string_lossy().into_owned()))
}

// --- window ----------------------------------------------------------------

/// Hides the main window and shows the tray icon.
#[command]
pub fn hide_main_window() {
    if let Ok(state) = app_state() {
        tray::hide_main_window(&state.app);
    }
}

/// Quits the application; cleanup runs in the `RunEvent::Exit` handler.
#[command]
pub fn quit_app() {
    if let Ok(state) = app_state() {
        state.app.exit(0);
    }
}

/// Drags the calling window (dashboard or editor) with eased, animated motion.
///
/// Resolves once the window has glided to rest after the mouse button is
/// released, so the frontend can keep its "lifted" style for the whole drag.
#[command(async)]
pub fn begin_window_drag(window: tauri::WebviewWindow) -> Result<(), String> {
    window_drag::begin_window_drag(&window)
}

// --- capture & clipboard ---------------------------------------------------

/// Returns the latest capture as a raw RGBA frame (see [`imaging::encode_raw_frame`]).
///
/// Responds with binary IPC (an `ArrayBuffer` in the overlay page) instead of a
/// JSON PNG data URL so the overlay can paint the frame without waiting for
/// Rust-side PNG encoding. An empty response means nothing has been captured yet.
#[command(async)]
pub fn get_last_capture_raw() -> tauri::ipc::Response {
    let bytes = app_state()
        .map(|state| state.capture_raw_rgba())
        .unwrap_or_default();
    tauri::ipc::Response::new(bytes)
}

/// Crops `(x, y, w, h)` out of the latest capture, copies it to the clipboard
/// and applies the history / auto-save settings.
#[command(async)]
pub fn extract_region(x: i64, y: i64, w: i64, h: i64) -> Result<(), AppError> {
    let state = app_state()?;
    let image = state.crop_capture(x, y, w, h)?;
    capture_ops::finish_copy(&state, &image)
}

/// Crops `(x, y, w, h)` out of the latest capture, saves it as a lossless PNG
/// in the save folder and returns the written path.
#[command(async)]
pub fn extract_region_to_file(x: i64, y: i64, w: i64, h: i64) -> Result<String, AppError> {
    let state = app_state()?;
    let image = state.crop_capture(x, y, w, h)?;
    capture_ops::finish_save(&state, &image)
}

/// Copies an annotated PNG (data URL or raw base64) to the clipboard and
/// applies the history / auto-save settings.
#[command(async)]
pub fn copy_annotated_png(data: String) -> Result<(), AppError> {
    let state = app_state()?;
    let image = imaging::decode_png_data_url(&data)?;
    capture_ops::finish_copy(&state, &image)
}

/// Saves an annotated PNG (data URL or raw base64) into the save folder and
/// returns the written path.
#[command(async)]
pub fn save_annotated_png(data: String) -> Result<String, AppError> {
    let state = app_state()?;
    let image = imaging::decode_png_data_url(&data)?;
    capture_ops::finish_save(&state, &image)
}

/// Closes the overlay: restores the taskbar, emits `overlay:closed`, hides the window.
#[command]
pub fn close_overlay() {
    if let Ok(state) = app_state() {
        overlay::close_overlay(&state);
    }
}

// --- history ---------------------------------------------------------------

/// Lists history PNGs, newest file name first.
#[command(async)]
pub fn list_history() -> Result<Vec<HistoryItem>, AppError> {
    history::list_history()
}

/// Returns a thumbnail (or the original when small enough) data URL for a history PNG.
#[command(async)]
pub fn read_history_thumb(path: String) -> Result<String, AppError> {
    history::read_history_thumb(&path)
}

/// Returns a full-resolution data URL for a history PNG.
#[command(async)]
pub fn read_history_image(path: String) -> Result<String, AppError> {
    history::read_history_image(&path)
}

/// Copies a history PNG back to the clipboard.
#[command(async)]
pub fn re_copy_history_image(path: String) -> Result<(), AppError> {
    history::re_copy_history_image(&path)
}

/// Deletes a history PNG.
#[command(async)]
pub fn delete_history_image(path: String) -> Result<(), AppError> {
    history::delete_history_image(&path)
}

// --- updates ---------------------------------------------------------------

/// Returns the application version string.
#[command]
pub fn get_version() -> String {
    updater::APP_VERSION.to_string()
}

/// Checks GitHub Releases for a newer build. Never rejects: failures are
/// reported in [`UpdateInfo::error`].
#[command(async)]
pub fn check_for_update() -> UpdateInfo {
    match app_state() {
        Ok(state) => updater::check_for_update(&state),
        Err(error) => UpdateInfo {
            current: updater::APP_VERSION.into(),
            error: error.to_string(),
            ..Default::default()
        },
    }
}

/// Downloads and verifies the update found by `check_for_update`.
#[command(async)]
pub fn download_update() -> Result<(), AppError> {
    let state = app_state()?;
    updater::download_update(&state)
}

/// Starts the detached update helper and exits the app.
#[command(async)]
pub fn install_update() -> Result<(), AppError> {
    let state = app_state()?;
    updater::install_update(&state)
}
