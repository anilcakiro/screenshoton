//! Fullscreen capture of the primary monitor.
//!
//! The preferred backend is Windows Graphics Capture ([`crate::capture_wgc`]),
//! which reads the DWM-composited desktop and also captures GPU swap chains
//! and hardware-overlay video planes. When WGC is unavailable or fails, the
//! screen is copied with GDI `BitBlt(SRCCOPY | CAPTUREBLT)` (so layered windows
//! are included) into a top-down 32-bit DIB, converted from BGRA to opaque RGBA
//! and returned as an `RgbaImage`.

use image::RgbaImage;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    GetMonitorInfoW, MonitorFromPoint, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER,
    CAPTUREBLT, DIB_RGB_COLORS, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTOPRIMARY, SRCCOPY,
};

/// Physical pixel rectangle of a monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorRect {
    /// Left edge in virtual-screen physical pixels.
    pub x: i32,
    /// Top edge in virtual-screen physical pixels.
    pub y: i32,
    /// Width in physical pixels.
    pub width: i32,
    /// Height in physical pixels.
    pub height: i32,
}

/// Returns the physical bounds of the primary monitor.
///
/// The primary monitor's origin is `(0, 0)` in the virtual-screen coordinate
/// space; querying it keeps the same source of truth as the capture below.
pub fn primary_monitor_rect() -> Result<MonitorRect, String> {
    // SAFETY: all pointers refer to stack locals that outlive the Win32 calls.
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if monitor.0.is_null() {
            return Err("MonitorFromPoint failed".into());
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return Err("GetMonitorInfoW failed".into());
        }
        let rect = info.rcMonitor;
        Ok(MonitorRect {
            x: rect.left,
            y: rect.top,
            width: rect.right - rect.left,
            height: rect.bottom - rect.top,
        })
    }
}

/// Captures the primary monitor and returns its bounds together with RGBA pixels.
///
/// Tries Windows Graphics Capture first and falls back to GDI `BitBlt` when WGC
/// is unavailable, fails or returns a differently sized frame. Fails when the
/// monitor cannot be queried or both backends report an error.
pub fn capture_primary_monitor() -> Result<(MonitorRect, RgbaImage), String> {
    let rect = primary_monitor_rect()?;
    if rect.width <= 0 || rect.height <= 0 {
        return Err("primary monitor has an empty rectangle".into());
    }
    let expected = (rect.width as u32, rect.height as u32);

    // WGC is the accurate backend for hardware-overlay / GPU-composited apps.
    match crate::capture_wgc::capture_primary_monitor() {
        Ok(image) if image.dimensions() == expected => return Ok((rect, image)),
        Ok(image) => eprintln!(
            "WGC boyut uyuşmazlığı ({:?} != {expected:?}), GDI'ya düşülüyor",
            image.dimensions()
        ),
        Err(error) => eprintln!("WGC yakalama başarısız, GDI'ya düşülüyor: {error}"),
    }

    let image = capture_gdi(rect.width, rect.height)?;
    Ok((rect, image))
}

/// Copies a `width × height` screen rectangle starting at the desktop origin
/// through GDI `BitBlt` (fallback backend).
fn capture_gdi(width: i32, height: i32) -> Result<RgbaImage, String> {
    // SAFETY: every GDI handle created below is released on all exit paths and
    // buffers are sized from the validated width/height.
    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.0.is_null() {
            return Err("GetDC failed".into());
        }
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.0.is_null() {
            ReleaseDC(None, screen_dc);
            return Err("CreateCompatibleDC failed".into());
        }
        let bitmap = CreateCompatibleBitmap(screen_dc, width, height);
        if bitmap.0.is_null() {
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);
            return Err("CreateCompatibleBitmap failed".into());
        }

        // Selecting the bitmap lets GetDIBits read it back through mem_dc.
        let previous = SelectObject(mem_dc, HGDIOBJ(bitmap.0));
        let pixels = read_screen_pixels(screen_dc, mem_dc, bitmap, width, height);

        // Restore and free GDI objects regardless of the copy result.
        SelectObject(mem_dc, previous);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);

        let mut pixels = pixels?;
        // GDI hands back BGRA with an undefined alpha channel; the overlay expects
        // opaque RGBA.
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        RgbaImage::from_raw(width as u32, height as u32, pixels)
            .ok_or_else(|| "capture buffer size mismatch".into())
    }
}

/// Runs `BitBlt` + `GetDIBits` into a top-down BGRA buffer (still on the caller's GDI objects).
unsafe fn read_screen_pixels(
    screen_dc: windows::Win32::Graphics::Gdi::HDC,
    mem_dc: windows::Win32::Graphics::Gdi::HDC,
    bitmap: windows::Win32::Graphics::Gdi::HBITMAP,
    width: i32,
    height: i32,
) -> Result<Vec<u8>, String> {
    BitBlt(
        mem_dc,
        0,
        0,
        width,
        height,
        Some(screen_dc),
        0,
        0,
        SRCCOPY | CAPTUREBLT,
    )
    .map_err(|error| format!("BitBlt failed: {error}"))?;

    // A negative height asks GetDIBits for top-down rows, matching our buffer.
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: windows::Win32::Graphics::Gdi::BI_RGB.0,
            biSizeImage: (width as u32) * (height as u32) * 4,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    let scan_lines = GetDIBits(
        mem_dc,
        bitmap,
        0,
        height as u32,
        Some(pixels.as_mut_ptr().cast()),
        &mut info,
        DIB_RGB_COLORS,
    );
    if scan_lines != height {
        return Err(format!(
            "GetDIBits copied {scan_lines} of {height} scan lines"
        ));
    }
    Ok(pixels)
}
