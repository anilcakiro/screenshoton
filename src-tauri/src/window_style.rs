//! Windows window-chrome adjustments for the frameless Tauri windows.
//!
//! Windows 11 paints a 1 px accent-coloured border around top-level windows
//! (following the window's rounded outline) even when the window is
//! undecorated and transparent. The dashboard already draws its own rounded
//! border in CSS, so the DWM line shows up as a stray light frame around the
//! app; [`remove_dwm_border`] turns that border off.

use std::ffi::c_void;
use std::mem::size_of;

use tauri::WebviewWindow;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE};

/// Removes the DWM-drawn 1 px border from `window`.
///
/// Safe to call on every app window. On Windows versions that do not know
/// `DWMWA_BORDER_COLOR` (before Windows 11) the call fails and is ignored,
/// because those versions do not draw that border; a missing native handle is
/// ignored as well.
pub fn remove_dwm_border(window: &WebviewWindow) {
    let Ok(hwnd) = window.hwnd() else {
        return;
    };
    let color = DWMWA_COLOR_NONE;
    // SAFETY: `hwnd` belongs to the live window and `color` is a valid DWORD,
    // which is the exact size `DWMWA_BORDER_COLOR` reads.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &color as *const u32 as *const c_void,
            size_of::<u32>() as u32,
        );
    }
}
