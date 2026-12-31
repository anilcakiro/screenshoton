//! Low-level keyboard hook (`WH_KEYBOARD_LL`) running on its own message-loop thread.
//!
//! It does two jobs while the overlay is around:
//! 1. Watch PrintScreen and the configured hotkey as a fallback for
//!    `RegisterHotKey` (`printscreen.rs`).
//! 2. While the overlay is active, swallow Escape (closing the overlay), Alt,
//!    the Windows keys and Alt+Tab, so the gamebar/alt-tab UI cannot appear on
//!    top of the overlay.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx,
    KBDLLHOOKSTRUCT, LLKHF_UP, MSG, WH_KEYBOARD_LL, WM_QUIT,
};

use crate::overlay;
use crate::printscreen::handle_key_event;
use crate::state::{global_state, AppState};

/// `HC_ACTION`: the hook code that carries a key event.
const HC_ACTION: i32 = 0;
/// Virtual key code of Tab.
const VK_TAB: u32 = 0x09;
/// Virtual key code of Escape.
const VK_ESCAPE: u32 = 0x1B;
/// Virtual key code of Alt (either side).
const VK_MENU: u32 = 0x12;
/// Virtual key code of the left Windows key.
const VK_LWIN: u32 = 0x5B;
/// Virtual key code of the right Windows key.
const VK_RWIN: u32 = 0x5C;

/// Starts the hook thread. The thread installs the hook, pumps messages and
/// removes the hook when it receives `WM_QUIT`.
pub fn start(state: Arc<AppState>) {
    let spawn_result = thread::Builder::new()
        .name("keyboard-hook".into())
        .spawn(move || run_hook_loop(state));
    if let Err(error) = spawn_result {
        eprintln!("AltTab blok hook thread başlatılamadı: {error}");
    }
}

/// Installs the hook on the calling thread and pumps its message queue.
fn run_hook_loop(state: Arc<AppState>) {
    // SAFETY: the hook procedure is a valid static function, and the thread id
    // is published only after the queue exists (the thread has already called
    // Win32 APIs that create one implicitly when GetMessageW runs).
    unsafe {
        let thread_id = GetCurrentThreadId();
        state.hook_thread_id.store(thread_id, Ordering::SeqCst);

        let hook = match SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_proc), None, 0) {
            Ok(hook) => hook,
            Err(error) => {
                eprintln!("AltTab blok hook kurulamadı: {error}");
                state.hook_thread_id.store(0, Ordering::SeqCst);
                return;
            }
        };
        eprintln!("AltTab blok hook kuruldu (tid={thread_id})");

        // Low-level hooks are dispatched through the installing thread's queue.
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {}

        let _ = UnhookWindowsHookEx(hook);
        state.hook_thread_id.store(0, Ordering::SeqCst);
        eprintln!("AltTab blok hook kaldırıldı");
    }
}

/// The low-level hook callback. Runs on the hook thread for every keyboard event.
unsafe extern "system" fn keyboard_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION {
        if let Some(state) = global_state() {
            let event = &*(lparam.0 as *const KBDLLHOOKSTRUCT);

            // PrintScreen and the configured hotkey are checked first so they
            // also work while the overlay is active (trigger_capture ignores
            // them when it is already visible).
            if handle_key_event(state, event) {
                return LRESULT(1);
            }

            if state.overlay.alt_tab_active.load(Ordering::SeqCst) {
                let is_key_up = (event.flags.0 & LLKHF_UP.0) != 0;

                // Escape closes the overlay even when the webview has not received
                // keyboard focus yet; swallowing it also stops it leaking to apps.
                if event.vkCode == VK_ESCAPE && !is_key_up {
                    overlay::spawn_close_overlay(state);
                    return LRESULT(1);
                }

                // Alt is always swallowed while the overlay is active; its physical
                // state is tracked separately because injected/held Alt can stick.
                if event.vkCode == VK_MENU {
                    state
                        .overlay
                        .alt_physically_held
                        .store(!is_key_up, Ordering::SeqCst);
                    return LRESULT(1);
                }

                // Windows keys would open Start / the shell; never let them through.
                if event.vkCode == VK_LWIN || event.vkCode == VK_RWIN {
                    return LRESULT(1);
                }

                // Tab and Escape are swallowed only while a physical Alt is held
                // (Alt+Tab and Alt+Esc).
                if (event.vkCode == VK_TAB || event.vkCode == VK_ESCAPE)
                    && state.overlay.alt_physically_held.load(Ordering::SeqCst)
                {
                    return LRESULT(1);
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// Stops the hook by resetting the overlay flags and posting `WM_QUIT` to the
/// hook thread.
pub fn stop(state: &AppState) {
    state.overlay.alt_tab_active.store(false, Ordering::SeqCst);
    state
        .overlay
        .alt_physically_held
        .store(false, Ordering::SeqCst);
    let thread_id = state.hook_thread_id.swap(0, Ordering::SeqCst);
    if thread_id != 0 {
        // SAFETY: posting WM_QUIT makes GetMessageW return 0 on the hook thread.
        unsafe {
            let _ = PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}
