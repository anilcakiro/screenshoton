//! Windows shell helpers used around the overlay: dismissing Start/Search flyouts,
//! forcing the overlay into the foreground, keeping it topmost and hiding the
//! taskbar while a capture is in progress.

use windows::core::w;
use windows::core::PWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    keybd_event, SetFocus, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, FindWindowW, GetForegroundWindow, GetWindowThreadProcessId,
    SetForegroundWindow, SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE,
};

/// Shell hosts that own the Start menu, taskbar search and notification/quick-settings flyouts.
const SHELL_SURFACE_PROCESSES: [&str; 3] = [
    "startmenuexperiencehost.exe",
    "searchhost.exe",
    "shellexperiencehost.exe",
];

/// Virtual key code of Escape.
const VK_ESCAPE: u8 = 0x1B;

/// Shows or hides the main taskbar window (`Shell_TrayWnd`).
///
/// Showing uses `SW_SHOWNOACTIVATE` so closing the overlay does not steal focus
/// from the window the user returns to.
pub fn set_taskbar_visible(visible: bool) {
    // SAFETY: FindWindowW only reads the static class name.
    unsafe {
        if let Ok(hwnd) = FindWindowW(w!("Shell_TrayWnd"), None) {
            if !hwnd.0.is_null() {
                let _ = ShowWindow(hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
        }
    }
}

/// Returns the lower-case full image path of the process owning the foreground window.
///
/// Empty when there is no foreground window or the process cannot be queried.
fn foreground_process_name() -> String {
    // SAFETY: handles are closed before returning; the buffer is valid for the call.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return String::new();
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return String::new();
        }
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buffer = [0u16; 512];
        let mut size = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        );
        let _ = windows::Win32::Foundation::CloseHandle(process);
        if result.is_err() {
            return String::new();
        }
        String::from_utf16_lossy(&buffer[..size as usize]).to_lowercase()
    }
}

/// Whether `name` (a lower-case image path) belongs to a Windows shell surface.
pub fn is_shell_surface_process(name: &str) -> bool {
    SHELL_SURFACE_PROCESSES
        .iter()
        .any(|process| name == *process || name.ends_with(&format!("\\{process}")))
}

/// Sends Escape with `keybd_event`, but only when a shell flyout owns the foreground.
///
/// This dismisses Start/Search/quick settings so the overlay can sit on the
/// topmost band; otherwise it is a harmless no-op.
pub fn dismiss_shell_surfaces() {
    if !is_shell_surface_process(&foreground_process_name()) {
        return;
    }
    // SAFETY: keybd_event has no pointer arguments.
    unsafe {
        keybd_event(VK_ESCAPE, 0, KEYBD_EVENT_FLAGS(0), 0);
        keybd_event(VK_ESCAPE, 0, KEYEVENTF_KEYUP, 0);
    }
}

/// Brings `hwnd` to the foreground even when Windows' foreground lock would block it.
///
/// First pushes the window to the top of the topmost band (so it shows above
/// topmost/fullscreen apps), then attaches our input queue to the current
/// foreground thread and retries foreground/focus, and as a last resort sends
/// a synthetic Alt tap, which makes this process the source of the last input
/// event and lifts the foreground lock. Call from the UI thread (the thread
/// that created the window).
pub fn force_foreground(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    // SAFETY: all calls take plain handles; AttachThreadInput is always paired
    // and the Alt tap is completed with its key-up.
    unsafe {
        keep_overlay_on_top(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = BringWindowToTop(hwnd);
        let _ = SetFocus(Some(hwnd));
        if GetForegroundWindow() == hwnd {
            return;
        }

        // Attach to the foreground thread's input queue and retry while attached.
        let foreground = GetForegroundWindow();
        let foreground_thread = if foreground.0.is_null() {
            0
        } else {
            GetWindowThreadProcessId(foreground, None)
        };
        let current_thread = GetCurrentThreadId();
        let attached = foreground_thread != 0
            && foreground_thread != current_thread
            && AttachThreadInput(current_thread, foreground_thread, true).as_bool();
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        let _ = SetForegroundWindow(hwnd);
        let _ = BringWindowToTop(hwnd);
        let _ = SetFocus(Some(hwnd));
        if attached {
            let _ = AttachThreadInput(current_thread, foreground_thread, false);
        }
        if GetForegroundWindow() == hwnd {
            return;
        }

        // Last resort: an Alt tap unlocks SetForegroundWindow for this process.
        // While the overlay is active the hook swallows both Alt events.
        keybd_event(VK_MENU.0 as u8, 0, KEYBD_EVENT_FLAGS(0), 0);
        let _ = SetForegroundWindow(hwnd);
        keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
        let _ = BringWindowToTop(hwnd);
        let _ = SetFocus(Some(hwnd));
    }
}

/// Converts an `HWND` into a raw pointer value that can cross thread boundaries.
///
/// `HWND` is not `Send`, so closures handed to `run_on_main_thread` carry the
/// value as `isize` and rebuild it with [`hwnd_from_raw`] on the main thread.
pub fn hwnd_to_raw(hwnd: HWND) -> isize {
    hwnd.0 as isize
}

/// Rebuilds an `HWND` produced by [`hwnd_to_raw`].
pub fn hwnd_from_raw(raw: isize) -> HWND {
    HWND(raw as *mut std::ffi::c_void)
}

/// Pushes `hwnd` to the top of the topmost band without moving, resizing or activating it.
pub fn keep_overlay_on_top(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    // SAFETY: SetWindowPos only reorders the given window.
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// Forces the win32 `SendNotifyMessageW` broadcast used by callers that change
/// system settings. Kept here so `printscreen.rs` does not import messaging types.
pub fn broadcast_setting_change(subkey: &str) {
    let wide: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` stays alive for the synchronous broadcast call.
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SendNotifyMessageW(
            windows::Win32::UI::WindowsAndMessaging::HWND_BROADCAST,
            windows::Win32::UI::WindowsAndMessaging::WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(wide.as_ptr() as isize),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_surface_matching_uses_full_path_or_exact_name() {
        assert!(is_shell_surface_process("searchhost.exe"));
        assert!(is_shell_surface_process(
            "c:\\windows\\systemapps\\microsoft.windows.search_cw5n1h2txyewy\\searchhost.exe"
        ));
        assert!(is_shell_surface_process(
            "c:\\windows\\systemapps\\microsoft.windows.startmenuexperiencehost_cw5n1h2txyewy\\startmenuexperiencehost.exe"
        ));
        assert!(!is_shell_surface_process("c:\\windows\\notsearchhost.exe"));
        assert!(!is_shell_surface_process("c:\\windows\\explorer.exe"));
        assert!(!is_shell_surface_process(""));
    }
}
