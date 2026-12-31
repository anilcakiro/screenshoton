//! Loading, normalizing and saving application settings.
//!
//! `settings.json` lives in `%APPDATA%\ScreenshotOn` and is written atomically
//! (temp file + rename). Saving validates the hotkey first, writes to disk
//! before publishing side effects, and reverts the in-memory copy on I/O failure,
//! matching the observable behaviour of the Go service.

use std::fs;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use serde_json::json;
use tauri::Emitter;

use crate::error::AppError;
use crate::hotkey::{parse_hotkey, request_hotkey_update};
use crate::models::{
    AppSettings, DEFAULT_AFTER_SELECT, DEFAULT_HOTKEY, DEFAULT_OVERLAY_CANCEL,
    DEFAULT_OVERLAY_COPY, DEFAULT_OVERLAY_RESELECT, DEFAULT_OVERLAY_SAVE,
};
use crate::paths;
use crate::printscreen::apply_print_screen_ownership;
use crate::startup::apply_startup;
use crate::state::{lock, AppState};

/// Event emitted after settings were saved so every window can refresh its copy.
pub const SETTINGS_CHANGED_EVENT: &str = "app:settings-changed";

/// Fills empty or invalid fields with their defaults and trims `saveDir`.
pub fn normalize(mut settings: AppSettings) -> AppSettings {
    if !matches!(settings.theme.as_str(), "light" | "dark" | "system") {
        settings.theme = "system".into();
    }
    if settings.hotkey.is_empty() {
        settings.hotkey = DEFAULT_HOTKEY.into();
    }
    if settings.overlay_copy.is_empty() {
        settings.overlay_copy = DEFAULT_OVERLAY_COPY.into();
    }
    if settings.overlay_save.is_empty() {
        settings.overlay_save = DEFAULT_OVERLAY_SAVE.into();
    }
    if settings.overlay_cancel.is_empty() {
        settings.overlay_cancel = DEFAULT_OVERLAY_CANCEL.into();
    }
    if settings.overlay_reselect.is_empty() {
        settings.overlay_reselect = DEFAULT_OVERLAY_RESELECT.into();
    }
    if !matches!(settings.after_select.as_str(), "manual" | "copy" | "save") {
        settings.after_select = DEFAULT_AFTER_SELECT.into();
    }
    settings.save_dir = settings.save_dir.trim().to_string();
    settings
}

/// Reads and normalizes `settings.json`, falling back to defaults when unreadable.
pub fn load_settings() -> AppSettings {
    let Some(path) = paths::settings_path() else {
        return AppSettings::default();
    };
    let Ok(text) = fs::read_to_string(&path) else {
        return AppSettings::default();
    };
    // Missing fields keep the defaults thanks to `#[serde(default)]`; malformed
    // JSON also falls back to defaults.
    match serde_json::from_str::<AppSettings>(&text) {
        Ok(parsed) => normalize(parsed),
        Err(_) => normalize(AppSettings::default()),
    }
}

/// Writes settings atomically: pretty JSON to `settings.json.tmp`, then rename.
fn save_to_disk(settings: &AppSettings) -> Result<(), String> {
    let path = paths::settings_path().ok_or_else(|| "ayarlar klasörü bulunamadı".to_string())?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let data = serde_json::to_string_pretty(settings).map_err(|error| error.to_string())?;
    let tmp = path.with_file_name("settings.json.tmp");
    fs::write(&tmp, data.as_bytes()).map_err(|error| error.to_string())?;
    // std::fs::rename maps to MoveFileEx(REPLACE_EXISTING) on Windows.
    fs::rename(&tmp, &path).map_err(|error| error.to_string())
}

/// Validates, persists and applies new settings.
///
/// Order of operations: normalize -> validate hotkey -> update memory ->
/// write disk (revert on error) -> apply PrintScreen ownership -> emit
/// `app:settings-changed` -> re-register the hotkey when it changed -> apply
/// autostart -> prewarm the overlay (after 2 s) when it was just enabled.
pub fn save_settings(state: &Arc<AppState>, next: AppSettings) -> Result<(), AppError> {
    let next = normalize(next);
    parse_hotkey(&next.hotkey).map_err(AppError::InvalidHotkey)?;

    // Publish the new settings in memory first so emitters see them; keep the
    // previous copy for rollback if the disk write fails.
    let previous = {
        let mut guard = lock(&state.settings);
        std::mem::replace(&mut *guard, next.clone())
    };
    if let Err(error) = save_to_disk(&next) {
        *lock(&state.settings) = previous;
        return Err(AppError::SettingsSave(error));
    }

    // Side effects only run after the file is safely on disk.
    apply_print_screen_ownership(state, next.block_system_print_screen);
    let _ = state
        .app
        .emit(SETTINGS_CHANGED_EVENT, json!({ "settings": next }));
    // PrintScreen ownership also affects how the hotkey/PrintScreen is registered.
    if previous.hotkey != next.hotkey
        || previous.block_system_print_screen != next.block_system_print_screen
    {
        request_hotkey_update(state);
    }
    apply_startup(next.start_with_windows);
    if !previous.prewarm_overlay && next.prewarm_overlay {
        let state = Arc::clone(state);
        let _ = thread::Builder::new()
            .name("prewarm-delayed".into())
            .spawn(move || {
                thread::sleep(Duration::from_secs(2));
                crate::overlay::maybe_prewarm_overlay(&state);
            });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_fills_empty_fields() {
        let normalized = normalize(AppSettings {
            auto_save_png: true,
            theme: "neon".into(),
            hotkey: String::new(),
            overlay_copy: String::new(),
            overlay_save: String::new(),
            overlay_cancel: String::new(),
            overlay_reselect: String::new(),
            after_select: "explode".into(),
            save_dir: "  C:\\Shots  ".into(),
            show_copied_history: false,
            start_with_windows: true,
            prewarm_overlay: true,
            block_system_print_screen: false,
        });
        assert_eq!(normalized.theme, "system");
        assert_eq!(normalized.hotkey, "PrintScreen");
        assert_eq!(normalized.overlay_copy, "Ctrl+C");
        assert_eq!(normalized.overlay_save, "Ctrl+S");
        assert_eq!(normalized.overlay_cancel, "Escape");
        assert_eq!(normalized.overlay_reselect, "Ctrl+R");
        assert_eq!(normalized.after_select, "manual");
        assert_eq!(normalized.save_dir, r"C:\Shots");
        // Unrelated fields are preserved.
        assert!(normalized.auto_save_png);
        assert!(normalized.start_with_windows);
        assert!(normalized.prewarm_overlay);
        assert!(!normalized.show_copied_history);
        assert!(!normalized.block_system_print_screen);
    }

    #[test]
    fn normalize_keeps_valid_values() {
        let settings = AppSettings {
            theme: "dark".into(),
            after_select: "copy".into(),
            save_dir: "D:\\Shots".into(),
            ..AppSettings::default()
        };
        assert_eq!(normalize(settings.clone()), settings);
    }

    #[test]
    fn deserialization_fills_missing_fields_from_defaults() {
        let parsed: AppSettings =
            serde_json::from_str(r#"{"theme":"dark","saveDir":"X"}"#).unwrap();
        assert_eq!(parsed.theme, "dark");
        assert_eq!(parsed.save_dir, "X");
        assert_eq!(parsed.hotkey, "PrintScreen");
        assert!(parsed.show_copied_history);
        assert!(parsed.block_system_print_screen);
        assert!(!parsed.prewarm_overlay);
    }

    #[test]
    fn serialization_uses_camel_case_keys() {
        let value = serde_json::to_value(AppSettings::default()).unwrap();
        let object = value.as_object().unwrap();
        for key in [
            "autoSavePNG",
            "theme",
            "hotkey",
            "overlayCopy",
            "overlaySave",
            "overlayCancel",
            "overlayReselect",
            "afterSelect",
            "saveDir",
            "showCopiedHistory",
            "startWithWindows",
            "prewarmOverlay",
            "blockSystemPrintScreen",
        ] {
            assert!(object.contains_key(key), "missing {key}");
        }
        assert_eq!(object.len(), 13);
    }
}
