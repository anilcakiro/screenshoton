//! Plain data types shared between the Rust backend and the React frontend.
//!
//! Field names are serialized in camelCase to match `frontend/src/lib/backend.ts`.

use serde::{Deserialize, Serialize};

/// Default capture hotkey.
pub const DEFAULT_HOTKEY: &str = "PrintScreen";
/// Default in-overlay copy shortcut.
pub const DEFAULT_OVERLAY_COPY: &str = "Ctrl+C";
/// Default in-overlay save shortcut.
pub const DEFAULT_OVERLAY_SAVE: &str = "Ctrl+S";
/// Default in-overlay cancel shortcut.
pub const DEFAULT_OVERLAY_CANCEL: &str = "Escape";
/// Default in-overlay reselect shortcut.
pub const DEFAULT_OVERLAY_RESELECT: &str = "Ctrl+R";
/// Default post-selection behaviour.
pub const DEFAULT_AFTER_SELECT: &str = "manual";

/// Persistent application settings (`settings.json` and the `get_settings` command).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppSettings {
    /// Write an extra lossless PNG of every copied region.
    #[serde(rename = "autoSavePNG")]
    pub auto_save_png: bool,
    /// UI theme: `system`, `light` or `dark`.
    pub theme: String,
    /// Global capture hotkey.
    pub hotkey: String,
    /// Shortcut inside the overlay that copies the selection.
    pub overlay_copy: String,
    /// Shortcut inside the overlay that saves the selection.
    pub overlay_save: String,
    /// Shortcut inside the overlay that cancels capture.
    pub overlay_cancel: String,
    /// Shortcut inside the overlay that clears the current selection.
    pub overlay_reselect: String,
    /// What happens right after a selection: `manual`, `copy` or `save`.
    pub after_select: String,
    /// User chosen output folder; empty means the default Pictures folder.
    pub save_dir: String,
    /// Keep copied regions in the history panel.
    pub show_copied_history: bool,
    /// Register the app to start hidden in the tray with Windows.
    pub start_with_windows: bool,
    /// Create the hidden overlay window ahead of time.
    pub prewarm_overlay: bool,
    /// Take over the PrintScreen key from Windows Snipping Tool.
    pub block_system_print_screen: bool,
}

impl Default for AppSettings {
    /// Mirrors the defaults of the original Go `loadSettings` prefill.
    fn default() -> Self {
        Self {
            auto_save_png: false,
            theme: "system".into(),
            hotkey: DEFAULT_HOTKEY.into(),
            overlay_copy: DEFAULT_OVERLAY_COPY.into(),
            overlay_save: DEFAULT_OVERLAY_SAVE.into(),
            overlay_cancel: DEFAULT_OVERLAY_CANCEL.into(),
            overlay_reselect: DEFAULT_OVERLAY_RESELECT.into(),
            after_select: DEFAULT_AFTER_SELECT.into(),
            save_dir: String::new(),
            show_copied_history: true,
            start_with_windows: false,
            prewarm_overlay: false,
            block_system_print_screen: true,
        }
    }
}

/// One PNG stored in the history folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryItem {
    /// File name inside the history folder.
    pub name: String,
    /// Absolute path of the PNG file.
    pub path: String,
    /// `clip` for copied captures, `file` for saved ones.
    pub kind: String,
    /// Pixel width parsed from the file name, or 0 when it cannot be parsed.
    pub width: i64,
    /// Pixel height parsed from the file name, or 0 when it cannot be parsed.
    pub height: i64,
    /// File size in bytes.
    pub bytes: u64,
    /// Modification time formatted as RFC 3339 in local time.
    pub modified_at: String,
}

/// Result of checking GitHub Releases for a newer build.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    /// Version of the running build.
    pub current: String,
    /// Newer release version without the leading `v`; empty when up to date.
    pub latest: String,
    /// Whether `latest` is newer than `current`.
    pub update_available: bool,
    /// GitHub release page, or the releases list as fallback.
    pub release_url: String,
    /// Release notes (release body); omitted when empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    /// Human readable failure reason; omitted when the check succeeded.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
}
