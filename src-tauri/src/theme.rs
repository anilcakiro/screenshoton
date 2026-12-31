//! Windows app theme detection and change notifications.
//!
//! Windows stores the light/dark preference for apps as the DWORD
//! `AppsUseLightTheme` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize`
//! (0 = dark). A background thread blocks on `RegNotifyChangeKeyValue` and emits
//! `app:themeChanged` with `{"theme": "dark" | "light"}` on every change.

use serde_json::json;
use tauri::{AppHandle, Emitter};
use windows::Win32::System::Registry::{KEY_NOTIFY, KEY_QUERY_VALUE};

use crate::registry::RegKey;

/// Registry key that holds the per-user app theme preference.
const PERSONALIZE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
/// Value name: 0 means dark, anything else light.
const APPS_USE_LIGHT_THEME: &str = "AppsUseLightTheme";

/// Event emitted to the frontend when the system theme changes.
pub const THEME_CHANGED_EVENT: &str = "app:themeChanged";

/// Reads the current Windows app theme.
///
/// Returns `"dark"` when `AppsUseLightTheme` is exactly 0 and `"light"` when the
/// value is missing, different or the key cannot be read.
pub fn system_theme() -> &'static str {
    let is_dark = RegKey::open(PERSONALIZE_KEY, KEY_QUERY_VALUE)
        .ok()
        .and_then(|key| key.query_dword(APPS_USE_LIGHT_THEME))
        .map(|value| value == 0)
        .unwrap_or(false);
    if is_dark {
        "dark"
    } else {
        "light"
    }
}

/// Spawns the daemon thread that emits [`THEME_CHANGED_EVENT`] on preference changes.
///
/// The thread owns its registry handle (created inside the thread) and lives
/// until the process exits.
pub fn spawn_theme_watcher(app: AppHandle) {
    let spawn_result = std::thread::Builder::new()
        .name("theme-watcher".into())
        .spawn(move || {
            let Ok(key) = RegKey::open(PERSONALIZE_KEY, KEY_NOTIFY | KEY_QUERY_VALUE) else {
                eprintln!("tema izleyicisi kayıt defteri anahtarını açamadı");
                return;
            };
            loop {
                // Blocks until any value under Personalize changes.
                if key.notify_last_set_change().is_err() {
                    return;
                }
                let theme = system_theme();
                let _ = app.emit(THEME_CHANGED_EVENT, json!({ "theme": theme }));
            }
        });
    if let Err(error) = spawn_result {
        eprintln!("tema izleyicisi başlatılamadı: {error}");
    }
}
