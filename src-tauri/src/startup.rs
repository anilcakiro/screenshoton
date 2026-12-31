//! Windows autostart registration in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
//!
//! Enabling writes `ScreenshotOn` = `"<exe>" --tray` so a boot start lands in the
//! tray; disabling removes it. The legacy value names (`ScreenShotOn` from the
//! first release and `screenshoton` written by Wails' autostart manager) are
//! always cleaned up so only one entry exists.

use crate::paths;
use crate::registry::RegKey;
use windows::Win32::System::Registry::{KEY_QUERY_VALUE, KEY_SET_VALUE};

/// Registry key holding per-user startup commands.
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Value name written by this version.
const RUN_VALUE: &str = "ScreenshotOn";
/// Older value names that must not coexist with [`RUN_VALUE`].
const LEGACY_VALUES: [&str; 2] = ["ScreenShotOn", "screenshoton"];

/// Applies the "start with Windows" setting. Failures are logged, not fatal.
pub fn apply_startup(enabled: bool) {
    if let Err(error) = apply_startup_inner(enabled) {
        eprintln!("autostart ayarı uygulanamadı: {error}");
    }
}

/// Writes or removes the Run entry, removing legacy names on the way.
fn apply_startup_inner(enabled: bool) -> Result<(), String> {
    let key = RegKey::create(RUN_KEY, KEY_SET_VALUE | KEY_QUERY_VALUE)?;
    for legacy in LEGACY_VALUES {
        let _ = key.delete_value(legacy);
    }
    if enabled {
        let exe = paths::clean_current_exe()
            .ok_or_else(|| "çalıştırılabilir dosya yolu alınamadı".to_string())?;
        let command = format!("\"{exe}\" --tray");
        key.set_string(RUN_VALUE, &command)?;
    } else {
        let _ = key.delete_value(RUN_VALUE);
    }
    Ok(())
}
