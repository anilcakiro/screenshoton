//! Filesystem locations used by the app: settings, save folder, history and temp.
//!
//! The defaults mirror the Go build: `%APPDATA%\ScreenshotOn\settings.json`,
//! `%LOCALAPPDATA%\ScreenshotOn\history`, and `<Pictures>\ScreenshotOn` for saved
//! captures (falling back to `Downloads` and then the temp folder).

use std::env;
use std::fs;
use std::path::PathBuf;

/// Returns `%APPDATA%` (roaming), falling back to `%USERPROFILE%\AppData\Roaming`.
pub fn roaming_appdata() -> Option<PathBuf> {
    if let Some(dir) = env::var_os("APPDATA") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join("AppData").join("Roaming"))
}

/// Returns `%LOCALAPPDATA%`, falling back to `%USERPROFILE%\AppData\Local`.
pub fn local_appdata() -> Option<PathBuf> {
    if let Some(dir) = env::var_os("LOCALAPPDATA") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join("AppData").join("Local"))
}

/// Path of `settings.json` inside the roaming app-data folder.
pub fn settings_path() -> Option<PathBuf> {
    roaming_appdata().map(|dir| dir.join("ScreenshotOn").join("settings.json"))
}

/// Resolves the folder screenshots are saved to.
///
/// A configured folder is used when it can be created; otherwise the default
/// `<Pictures>\ScreenshotOn` folder is tried, then `Downloads`, then the temp folder.
pub fn resolve_save_dir(configured: &str) -> String {
    let configured = configured.trim();
    if !configured.is_empty() {
        let candidate = PathBuf::from(configured);
        if fs::create_dir_all(&candidate).is_ok() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    default_save_dir()
}

/// Returns the default save folder, creating `Pictures\ScreenshotOn` when possible.
pub fn default_save_dir() -> String {
    if let Some(home) = env::var_os("USERPROFILE") {
        let pictures = PathBuf::from(&home).join("Pictures").join("ScreenshotOn");
        if fs::create_dir_all(&pictures).is_ok() {
            return pictures.to_string_lossy().into_owned();
        }
    }
    downloads_or_temp(env::var_os("USERPROFILE").as_deref())
}

/// Picks `Downloads` when it exists as a directory, otherwise the temp folder.
fn downloads_or_temp(home: Option<&std::ffi::OsStr>) -> String {
    if let Some(home) = home {
        let downloads = PathBuf::from(home).join("Downloads");
        if downloads.is_dir() {
            return downloads.to_string_lossy().into_owned();
        }
    }
    env::temp_dir().to_string_lossy().into_owned()
}

/// Returns `current_exe()` without the `\\?\` verbatim prefix, for registry and display.
pub fn clean_current_exe() -> Option<String> {
    let exe = env::current_exe().ok()?;
    let text = exe.to_string_lossy().into_owned();
    Some(text.strip_prefix(r"\\?\").unwrap_or(&text).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downloads_fallback_uses_existing_downloads_folder() {
        let home = env::temp_dir().join(format!("screenshoton-test-home-{}", std::process::id()));
        let downloads = home.join("Downloads");
        fs::create_dir_all(&downloads).unwrap();

        assert_eq!(
            downloads_or_temp(Some(home.as_os_str())),
            downloads.to_string_lossy()
        );

        // Without a Downloads folder the temp directory is used.
        assert_eq!(
            downloads_or_temp(Some(home.join("missing").as_os_str())),
            env::temp_dir().to_string_lossy()
        );
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn configured_save_dir_is_trimmed_and_created() {
        let dir = env::temp_dir().join(format!("screenshoton-test-save-{}", std::process::id()));
        let configured = format!("  {}  ", dir.display());
        let resolved = resolve_save_dir(&configured);
        assert_eq!(PathBuf::from(&resolved), dir);
        assert!(dir.is_dir());
        let _ = fs::remove_dir_all(&dir);
    }
}
