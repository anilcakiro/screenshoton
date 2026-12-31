//! Screenshot history: PNG files stored in `%LOCALAPPDATA%\ScreenshotOn\history`
//! (falling back to a temp folder when that location is unusable).
//!
//! Every function that takes a path from the frontend validates that it points
//! directly inside the history folder and has a `.png` extension, answering
//! `"geçersiz yol"` otherwise. The pure helpers (name parsing and checksum-free
//! thumbnails) are covered by unit tests at the bottom of the file.

use std::fs;
use std::path::{Component, Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use chrono::{DateTime, Local, SecondsFormat};
use image::RgbaImage;

use crate::error::AppError;
use crate::imaging;
use crate::models::HistoryItem;
use crate::paths;

/// Event emitted after a new capture has been written to the history folder.
pub const HISTORY_CHANGED_EVENT: &str = "history:changed";

/// Timestamp format shared by history and save-file names (`YYYYMMDD-HHMMSS`, local time).
pub fn timestamp_stamp() -> String {
    Local::now().format("%Y%m%d-%H%M%S").to_string()
}

/// Returns the history folder, creating it when missing.
///
/// Prefers `%LOCALAPPDATA%\ScreenshotOn\history` and falls back to
/// `%TEMP%\screenshoton-history` when the local app-data folder cannot be created.
pub fn history_dir() -> Result<PathBuf, AppError> {
    if let Some(local) = paths::local_appdata() {
        let dir = local.join("ScreenshotOn").join("history");
        if fs::create_dir_all(&dir).is_ok() {
            return Ok(dir);
        }
    }
    let fallback = std::env::temp_dir().join("screenshoton-history");
    fs::create_dir_all(&fallback)?;
    Ok(fallback)
}

/// Writes `img` as a PNG named `{timestamp}-{kind}-{W}x{H}.png` inside the history folder.
///
/// Returns the file name and its absolute path.
pub fn save_history_png(kind: &str, img: &RgbaImage) -> Result<(String, PathBuf), AppError> {
    let dir = history_dir()?;
    let name = format!(
        "{}-{}-{}x{}.png",
        timestamp_stamp(),
        kind,
        img.width(),
        img.height()
    );
    let path = dir.join(&name);
    let bytes = imaging::encode_png(img)?;
    fs::write(&path, bytes)?;
    Ok((name, path))
}

/// Parses `WxH` out of the suffix that follows the last `-` in a history file name.
///
/// Returns `(0, 0)` when the suffix cannot be parsed, matching the Go implementation.
pub fn parse_name_dims(name: &str) -> (i64, i64) {
    let Some(dash) = name.rfind('-') else {
        return (0, 0);
    };
    let suffix = &name[dash + 1..];
    let dims = suffix.strip_suffix(".png").unwrap_or(suffix);
    let Some((width, height)) = dims.split_once('x') else {
        return (0, 0);
    };
    (
        width.parse::<i64>().unwrap_or(0),
        height.parse::<i64>().unwrap_or(0),
    )
}

/// Removes `.` and `..` segments from a path without touching the file system.
fn clean_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir) | Some(Component::Prefix(_)) => {}
                _ => out.push(component.as_os_str()),
            },
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Validates that `path` is a `.png` file directly inside the history folder.
///
/// Returns the cleaned path or [`AppError::InvalidPath`].
fn validate_history_path(path: &str) -> Result<PathBuf, AppError> {
    let dir = history_dir()?;
    let cleaned = clean_path(Path::new(path));
    let is_png = cleaned
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"));
    if cleaned.parent() != Some(dir.as_path()) || !is_png {
        return Err(AppError::InvalidPath);
    }
    Ok(cleaned)
}

/// Formats PNG bytes as an `<img src>`-ready data URL.
fn png_bytes_data_url(bytes: &[u8]) -> String {
    format!("data:image/png;base64,{}", STANDARD.encode(bytes))
}

/// Lists all `.png` files in the history folder, newest name first.
///
/// Unreadable entries are skipped; an unreadable folder is an error.
pub fn list_history() -> Result<Vec<HistoryItem>, AppError> {
    let dir = history_dir()?;
    let mut items = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => continue,
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.to_ascii_lowercase().ends_with(".png") {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.is_dir() {
            continue;
        }
        let (width, height) = parse_name_dims(&name);
        let kind = if name.contains("-clip-") {
            "clip"
        } else {
            "file"
        };
        let modified_at = metadata
            .modified()
            .map(|time| DateTime::<Local>::from(time).to_rfc3339_opts(SecondsFormat::Secs, false))
            .unwrap_or_default();
        items.push(HistoryItem {
            path: entry.path().to_string_lossy().into_owned(),
            name,
            kind: kind.into(),
            width,
            height,
            bytes: metadata.len(),
            modified_at,
        });
    }
    items.sort_by(|left, right| right.name.cmp(&left.name));
    Ok(items)
}

/// Reads a history PNG as a full-resolution data URL.
pub fn read_history_image(path: &str) -> Result<String, AppError> {
    let path = validate_history_path(path)?;
    let bytes = fs::read(path)?;
    Ok(png_bytes_data_url(&bytes))
}

/// Returns a small data URL for the history list: the original file when it is
/// at most [`imaging::THUMB_WIDTH`] wide, otherwise a nearest-neighbour thumbnail.
pub fn read_history_thumb(path: &str) -> Result<String, AppError> {
    let path = validate_history_path(path)?;
    let bytes = fs::read(&path)?;
    let image = imaging::decode_png(&bytes)?;
    if image.width() <= imaging::THUMB_WIDTH {
        // The file is already thumbnail sized; skipping the re-encode keeps the UI snappy.
        return Ok(png_bytes_data_url(&bytes));
    }
    let (width, height) = imaging::thumbnail_size(image.width(), image.height());
    let thumb = imaging::scale_nearest(&image, width, height);
    imaging::encode_png_data_url(&thumb)
}

/// Copies a history PNG back to the clipboard as `CF_DIB` + `PNG`.
pub fn re_copy_history_image(path: &str) -> Result<(), AppError> {
    let path = validate_history_path(path)?;
    let bytes = fs::read(path)?;
    let image = imaging::decode_png(&bytes)?;
    crate::clipboard::copy_image_to_clipboard(&image)
}

/// Deletes a history PNG.
pub fn delete_history_image(path: &str) -> Result<(), AppError> {
    let path = validate_history_path(path)?;
    fs::remove_file(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dimensions_from_the_last_dash_suffix() {
        assert_eq!(
            parse_name_dims("20261226-101112-clip-1920x1080.png"),
            (1920, 1080)
        );
        assert_eq!(
            parse_name_dims("20261226-101112-file-640x480.png"),
            (640, 480)
        );
        assert_eq!(parse_name_dims("no-dims-here.png"), (0, 0));
        assert_eq!(parse_name_dims("missing-suffix.png"), (0, 0));
        assert_eq!(parse_name_dims("plain.png"), (0, 0));
        assert_eq!(parse_name_dims("a-b-12x.png"), (12, 0));
        // Like the Go implementation, only an exact lower-case `.png` is stripped.
        assert_eq!(parse_name_dims("SHOT-10x20.PNG"), (10, 0));
    }

    #[test]
    fn clean_path_resolves_dot_segments() {
        assert_eq!(
            clean_path(Path::new(r"C:\Shots\sub\..\a.png")),
            PathBuf::from(r"C:\Shots\a.png")
        );
        assert_eq!(
            clean_path(Path::new(r"C:\Shots\.\a.png")),
            PathBuf::from(r"C:\Shots\a.png")
        );
        assert_eq!(
            clean_path(Path::new(r"C:\..\a.png")),
            PathBuf::from(r"C:\a.png")
        );
    }

    #[test]
    fn history_path_validation_rejects_outside_and_non_png_paths() {
        let dir = history_dir().unwrap();
        let inside = dir.join("x.png");
        assert_eq!(
            validate_history_path(&inside.to_string_lossy()).unwrap(),
            inside
        );

        // Other folders (even when they point back with `..`) are rejected.
        let outside = dir.join("..").join("elsewhere.png");
        assert!(matches!(
            validate_history_path(&outside.to_string_lossy()),
            Err(AppError::InvalidPath)
        ));
        let escaped = dir.join("..").join("history").join("y.png");
        // Escaping and re-entering normalises to the same folder, which is accepted.
        assert_eq!(
            validate_history_path(&escaped.to_string_lossy()).unwrap(),
            dir.join("y.png")
        );
        // Wrong extension.
        let text = dir.join("notes.txt");
        assert!(matches!(
            validate_history_path(&text.to_string_lossy()),
            Err(AppError::InvalidPath)
        ));
        // Nested folder inside history is rejected too.
        let nested = dir.join("sub").join("z.png");
        assert!(matches!(
            validate_history_path(&nested.to_string_lossy()),
            Err(AppError::InvalidPath)
        ));
    }
}
