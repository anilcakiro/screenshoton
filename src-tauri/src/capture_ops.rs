//! Copy and save pipelines shared by the crop commands and the annotated-PNG
//! commands sent from the overlay editor.
//!
//! Copying puts the pixels on the clipboard, optionally records a `clip`
//! history entry (and emits `history:changed`) and optionally writes an extra
//! PNG into the save folder. Saving always writes a PNG to the save folder,
//! records a `file` history entry and returns the written path.

use std::fs;
use std::path::Path;

use image::RgbaImage;
use tauri::Emitter;

use crate::clipboard;
use crate::error::AppError;
use crate::history::{self, HISTORY_CHANGED_EVENT};
use crate::imaging;
use crate::paths;
use crate::state::AppState;

/// Writes `image` as a lossless PNG into `dir` and returns the full file path.
///
/// The file name is `screenshoton-kirpma-{W}x{H}-{YYYYMMDD-HHMMSS}.png` in local time.
pub fn write_lossless_png(image: &RgbaImage, dir: &str) -> Result<String, AppError> {
    let name = format!(
        "screenshoton-kirpma-{}x{}-{}.png",
        image.width(),
        image.height(),
        history::timestamp_stamp()
    );
    let path = Path::new(dir).join(&name);
    let bytes = imaging::encode_png(image)?;
    fs::write(&path, bytes)
        .map_err(|error| AppError::msg(format!("dosya oluşturulamadı: {error}")))?;
    Ok(path.to_string_lossy().into_owned())
}

/// Copies `image` to the clipboard, then runs the configured after-copy side effects.
///
/// Clipboard failures are returned to the caller; history and auto-save failures
/// are only logged so a successful copy is never reported as failed.
pub fn finish_copy(state: &AppState, image: &RgbaImage) -> Result<(), AppError> {
    clipboard::copy_image_to_clipboard(image)?;

    let settings = state.settings();
    if settings.show_copied_history {
        match history::save_history_png("clip", image) {
            Ok(_) => {
                let _ = state.app.emit(HISTORY_CHANGED_EVENT, ());
            }
            Err(error) => eprintln!("history clip kaydedilemedi: {error}"),
        }
    }
    if settings.auto_save_png {
        let dir = paths::resolve_save_dir(&settings.save_dir);
        match write_lossless_png(image, &dir) {
            Ok(path) => eprintln!("otomatik PNG kaydedildi: {path}"),
            Err(error) => eprintln!("otomatik PNG kaydı başarısız: {error}"),
        }
    }
    eprintln!(
        "Region copied to clipboard: {}x{}",
        image.width(),
        image.height()
    );
    Ok(())
}

/// Saves `image` into the save folder, records it as a `file` history entry and
/// returns the written path.
///
/// The PNG write is the only hard requirement; a history failure is logged and
/// the path is still returned.
pub fn finish_save(state: &AppState, image: &RgbaImage) -> Result<String, AppError> {
    let settings = state.settings();
    let dir = paths::resolve_save_dir(&settings.save_dir);
    let path = write_lossless_png(image, &dir)?;

    match history::save_history_png("file", image) {
        Ok(_) => {
            let _ = state.app.emit(HISTORY_CHANGED_EVENT, ());
        }
        Err(error) => eprintln!("history file kaydedilemedi: {error}"),
    }
    eprintln!("Region saved lossless: {path}");
    Ok(path)
}
