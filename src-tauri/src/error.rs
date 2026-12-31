//! Backend error type shared by commands, services and Windows helpers.
//!
//! Every Tauri command that can fail returns [`AppError`]. It serializes as a plain
//! string (the same shape Wails used for rejected calls), so the React UI reads
//! `err.message` without special casing.

use serde::ser::{Serialize, Serializer};

/// Error returned by backend commands.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    /// Free-form message, usually mirroring an OS or library error.
    #[error("{0}")]
    Message(String),
    /// A history path that is outside the history folder or not a PNG file.
    #[error("geçersiz yol")]
    InvalidPath,
    /// A crop was requested before any screenshot was captured.
    #[error("no capture in memory")]
    NoCapture,
    /// A crop resolved to an empty rectangle.
    #[error("empty region")]
    EmptyRegion,
    /// The hotkey text could not be parsed; the inner text names the bad token.
    #[error("geçersiz kısayol: {0}")]
    InvalidHotkey(String),
    /// Settings could not be persisted to disk.
    #[error("ayarlar kaydedilemedi: {0}")]
    SettingsSave(String),
    /// The clipboard could not be opened because another process is using it.
    #[error("OpenClipboard failed: {0}")]
    ClipboardOpen(String),
    /// File-system failure.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// JSON (de)serialization failure.
    #[error("{0}")]
    Json(#[from] serde_json::Error),
}

impl AppError {
    /// Builds a [`AppError::Message`] from anything string-like.
    pub fn msg(message: impl Into<String>) -> Self {
        Self::Message(message.into())
    }
}

impl Serialize for AppError {
    /// Serializes the error as its display text so `invoke` rejections are strings.
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}
