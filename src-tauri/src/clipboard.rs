//! Clipboard writer: puts a captured image on the Windows clipboard as both
//! `CF_DIB` (for every classic app) and the registered `PNG` format (lossless).
//!
//! The DIB layout helper is pure so its byte order can be unit tested without
//! touching the real clipboard.

use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

use image::RgbaImage;
use windows::core::w;
use windows::Win32::Foundation::{GlobalFree, HANDLE};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

use crate::error::AppError;
use crate::imaging::encode_png;

/// `CF_DIB` clipboard format id.
pub const CF_DIB: u32 = 8;
/// Size in bytes of the `BITMAPINFOHEADER` that starts every DIB we write.
const DIB_HEADER_LEN: usize = 40;

/// Cached id of the registered `"PNG"` clipboard format (0 until first use).
static PNG_CLIPBOARD_FORMAT: AtomicU32 = AtomicU32::new(0);

/// Converts an RGBA image into a 32-bit bottom-up `CF_DIB` buffer.
///
/// Layout: a 40 byte `BITMAPINFOHEADER` (`biHeight` positive = bottom-up rows,
/// `biBitCount` 32, `biCompression` `BI_RGB`) followed by BGRA rows in which alpha
/// is preserved.
pub fn image_to_dib(img: &RgbaImage) -> Vec<u8> {
    let width = img.width();
    let height = img.height();
    let mut out = vec![0u8; DIB_HEADER_LEN + width as usize * height as usize * 4];

    // BITMAPINFOHEADER: size, width, +height (bottom-up), planes, bit count,
    // compression, image size; the remaining resolution/color fields stay zero.
    out[0..4].copy_from_slice(&(DIB_HEADER_LEN as u32).to_le_bytes());
    out[4..8].copy_from_slice(&(width as i32).to_le_bytes());
    out[8..12].copy_from_slice(&(height as i32).to_le_bytes());
    out[12..14].copy_from_slice(&1u16.to_le_bytes());
    out[14..16].copy_from_slice(&32u16.to_le_bytes());
    out[16..20].copy_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out[20..24].copy_from_slice(&(width * height * 4).to_le_bytes());

    // Pixel rows: DIBs are stored upside down and channels are B, G, R, A.
    let src = img.as_raw();
    let row_bytes = width as usize * 4;
    for y in 0..height {
        let src_row = (height - 1 - y) as usize * row_bytes;
        let dst_row = DIB_HEADER_LEN + y as usize * row_bytes;
        for x in 0..width as usize {
            let si = src_row + x * 4;
            let di = dst_row + x * 4;
            out[di] = src[si + 2];
            out[di + 1] = src[si + 1];
            out[di + 2] = src[si];
            out[di + 3] = src[si + 3];
        }
    }
    out
}

/// Closes the clipboard when it goes out of scope.
struct ClipboardGuard;

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// Registers (once) and returns the `"PNG"` clipboard format id; 0 when unavailable.
fn png_clipboard_format() -> u32 {
    let cached = PNG_CLIPBOARD_FORMAT.load(Ordering::Relaxed);
    if cached != 0 {
        return cached;
    }
    let id = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    PNG_CLIPBOARD_FORMAT.store(id, Ordering::Relaxed);
    id
}

/// Allocates moveable global memory, copies `data` into it and hands it to the
/// clipboard under `format`. On failure the memory is freed again.
fn set_clipboard_bytes(format: u32, data: &[u8]) -> Result<(), String> {
    unsafe {
        let global = GlobalAlloc(GMEM_MOVEABLE, data.len())
            .map_err(|error| format!("GlobalAlloc failed: {error}"))?;
        let target = GlobalLock(global);
        if target.is_null() {
            let _ = GlobalFree(Some(global));
            return Err("GlobalLock failed".into());
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), target as *mut u8, data.len());
        let _ = GlobalUnlock(global);

        // The clipboard takes ownership only when SetClipboardData succeeds.
        if let Err(error) = SetClipboardData(format, Some(HANDLE(global.0))) {
            let _ = GlobalFree(Some(global));
            return Err(format!("SetClipboardData(CF={format}) failed: {error}"));
        }
    }
    Ok(())
}

/// Copies `img` to the clipboard as `CF_DIB` and, when encoding succeeds, as PNG.
///
/// Opening the clipboard is retried five times with 20 ms pauses because other
/// clipboard viewers briefly lock it.
pub fn copy_image_to_clipboard(img: &RgbaImage) -> Result<(), AppError> {
    // Retry briefly: a clipboard viewer or the previous copy may still hold the lock.
    let mut opened = false;
    for _ in 0..5 {
        if unsafe { OpenClipboard(None) }.is_ok() {
            opened = true;
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    if !opened {
        return Err(AppError::ClipboardOpen(
            "panoyu başka bir işlem kullanıyor".into(),
        ));
    }
    let _guard = ClipboardGuard;

    unsafe { EmptyClipboard() }
        .map_err(|error| AppError::msg(format!("EmptyClipboard failed: {error}")))?;

    // CF_DIB is the required format; PNG is best-effort so apps that prefer
    // lossless PNG still receive the untouched pixels.
    set_clipboard_bytes(CF_DIB, &image_to_dib(img)).map_err(AppError::msg)?;
    let png_format = png_clipboard_format();
    if png_format != 0 {
        if let Ok(png) = encode_png(img) {
            let _ = set_clipboard_bytes(png_format, &png);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn dib_header_describes_a_32_bit_bottom_up_bitmap() {
        let img = RgbaImage::from_pixel(2, 1, Rgba([10, 20, 30, 40]));
        let dib = image_to_dib(&img);
        assert_eq!(dib.len(), 40 + 2 * 4);
        assert_eq!(u32::from_le_bytes(dib[0..4].try_into().unwrap()), 40);
        assert_eq!(i32::from_le_bytes(dib[4..8].try_into().unwrap()), 2);
        assert_eq!(i32::from_le_bytes(dib[8..12].try_into().unwrap()), 1);
        assert_eq!(u16::from_le_bytes(dib[12..14].try_into().unwrap()), 1);
        assert_eq!(u16::from_le_bytes(dib[14..16].try_into().unwrap()), 32);
        assert_eq!(u32::from_le_bytes(dib[16..20].try_into().unwrap()), 0);
        assert_eq!(u32::from_le_bytes(dib[20..24].try_into().unwrap()), 8);
    }

    #[test]
    fn dib_pixels_are_bgra_and_stored_bottom_up() {
        let mut img = RgbaImage::new(1, 2);
        img.put_pixel(0, 0, Rgba([1, 2, 3, 4])); // top row
        img.put_pixel(0, 1, Rgba([5, 6, 7, 8])); // bottom row
        let dib = image_to_dib(&img);
        // First stored row is the bottom row (5, 6, 7, 8) as B, G, R, A.
        assert_eq!(&dib[40..44], &[7, 6, 5, 8]);
        // Second stored row is the top row (1, 2, 3, 4).
        assert_eq!(&dib[44..48], &[3, 2, 1, 4]);
    }
}
