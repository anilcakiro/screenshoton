//! Global hotkey parsing and the dedicated hotkey message-loop thread.
//!
//! Every configured combo, including bare `PrintScreen`, is registered with
//! `RegisterHotKey` on a thread that owns a message queue: system hotkeys keep
//! firing while an elevated window or a fullscreen game has focus, where the
//! low-level keyboard hook receives nothing. When registration is refused
//! (for example because Windows Snipping Tool still owns PrintScreen) the hook
//! in `printscreen.rs` acts as the fallback. Hotkey changes are signalled with
//! a posted `WM_APP + 1` message.
//!
//! While PrintScreen ownership is enabled and PrintScreen is not itself the
//! configured hotkey, a second hotkey id registers bare PrintScreen as the
//! takeover key.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN,
};
use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, PostThreadMessageW, MSG, WM_HOTKEY};

use crate::overlay;
use crate::state::AppState;

/// Virtual key code of `VK_SNAPSHOT` (PrintScreen).
pub const VK_SNAPSHOT: u32 = 0x2C;

/// Id used for the configured global hotkey slot.
const HOTKEY_ID: i32 = 1;
/// Id used for the bare PrintScreen takeover while PrintScreen is not the hotkey.
const PRINT_SCREEN_TAKEOVER_ID: i32 = 2;

/// Message posted to the hotkey thread to make it re-read the configured combo.
const WM_APP_RELOAD_HOTKEY: u32 = 0x8000 + 1;

/// User32 `MOD_NOREPEAT` bit (suppresses auto-repeat from held keys).
const MOD_NOREPEAT_BITS: u32 = 0x4000;

/// A parsed hotkey: modifier bitmask plus virtual-key code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedHotkey {
    /// `MOD_*` bitmask (0x1 Alt, 0x2 Ctrl, 0x4 Shift, 0x8 Win).
    pub mods: u32,
    /// Windows virtual-key code.
    pub vk: u32,
}

/// Parses a combo such as `PrintScreen`, `Ctrl+Shift+S` or `Alt+F4`.
///
/// The last `+`-separated part is the key, earlier parts are modifiers. Errors
/// are the Turkish phrases used by the settings dialog: `bilinmeyen modifier: X`
/// and `bilinmeyen tuş: X`.
pub fn parse_hotkey(combo: &str) -> Result<ParsedHotkey, String> {
    let parts: Vec<&str> = combo.split('+').collect();
    let (modifier_parts, key_part) = parts.split_at(parts.len() - 1);
    let key_name = key_part[0].trim();

    let mut mods = 0u32;
    for raw in modifier_parts {
        match raw.trim().to_lowercase().as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL.0,
            "alt" => mods |= MOD_ALT.0,
            "shift" => mods |= MOD_SHIFT.0,
            "win" | "windows" | "super" | "meta" => mods |= MOD_WIN.0,
            _ => return Err(format!("bilinmeyen modifier: {raw}")),
        }
    }

    let vk =
        key_to_vk(&key_name.to_lowercase()).ok_or_else(|| format!("bilinmeyen tuş: {key_name}"))?;
    Ok(ParsedHotkey { mods, vk })
}

/// Maps a lower-case key name to its virtual-key code.
fn key_to_vk(name: &str) -> Option<u32> {
    // Named keys supported by the hotkey editor.
    let named: Option<u32> = match name {
        "escape" | "esc" => Some(0x1B),
        "enter" | "return" => Some(0x0D),
        "space" => Some(0x20),
        "tab" => Some(0x09),
        "backspace" => Some(0x08),
        "delete" | "del" => Some(0x2E),
        "insert" | "ins" => Some(0x2D),
        "home" => Some(0x24),
        "end" => Some(0x23),
        "pageup" | "pgup" => Some(0x21),
        "pagedown" | "pgdn" => Some(0x22),
        "up" => Some(0x26),
        "down" => Some(0x28),
        "left" => Some(0x25),
        "right" => Some(0x27),
        "printscreen" | "prtsc" | "snapshot" => Some(0x2C),
        "scrolllock" => Some(0x91),
        "pause" | "break" => Some(0x13),
        "capslock" => Some(0x14),
        "numlock" => Some(0x90),
        "apps" => Some(0x5D),
        "volumeup" => Some(0xAF),
        "volumedown" => Some(0xAE),
        "volumemute" => Some(0xAD),
        "medianext" | "medianexttrack" => Some(0xB0),
        "mediaprev" | "mediaprevioustrack" => Some(0xB1),
        "mediastop" => Some(0xB2),
        _ => None,
    };
    if named.is_some() {
        return named;
    }

    let bytes = name.as_bytes();
    // Single letters become their uppercase ASCII code (VK_A..VK_Z); digits map as-is.
    if bytes.len() == 1 {
        let c = bytes[0];
        if c.is_ascii_lowercase() {
            return Some((c - b'a' + b'A') as u32);
        }
        if c.is_ascii_digit() {
            return Some(c as u32);
        }
    }
    // F1..F9 and F10..F12 follow two consecutive VK ranges.
    if bytes.len() == 2 && bytes[0] == b'f' && (b'1'..=b'9').contains(&bytes[1]) {
        return Some(0x6F + (bytes[1] - b'0') as u32);
    }
    if bytes.len() == 3 && bytes[0] == b'f' && bytes[1] == b'1' && (b'0'..=b'2').contains(&bytes[2])
    {
        return Some(0x79 + (bytes[2] - b'0') as u32);
    }
    None
}

/// Registers `combo` as the global hotkey on the calling (hotkey) thread.
///
/// The parsed combo is published to the shared state first so the keyboard
/// hook fallback can match it when `RegisterHotKey` is refused. Registration
/// failures are logged and not fatal: the hook still handles the key.
fn apply_hotkey(state: &AppState, combo: &str) {
    let hotkey = match parse_hotkey(combo) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("hotkey parse hatası ({combo:?}): {error}");
            return;
        }
    };

    let only_print_screen = is_bare_print_screen(hotkey);
    state
        .print_screen
        .hotkey
        .store(only_print_screen, Ordering::SeqCst);
    state
        .print_screen
        .hotkey_mods
        .store(hotkey.mods, Ordering::SeqCst);
    state
        .print_screen
        .hotkey_vk
        .store(hotkey.vk, Ordering::SeqCst);
    state
        .print_screen
        .hotkey_registered
        .store(false, Ordering::SeqCst);
    state
        .print_screen
        .print_screen_registered
        .store(false, Ordering::SeqCst);

    // SAFETY: UnregisterHotKey with a null hwnd only touches this thread's registrations.
    unsafe {
        let _ = UnregisterHotKey(None, HOTKEY_ID);
        let _ = UnregisterHotKey(None, PRINT_SCREEN_TAKEOVER_ID);
    }

    // SAFETY: RegisterHotKey associates the id with the calling thread's queue.
    let primary = unsafe {
        RegisterHotKey(
            None,
            HOTKEY_ID,
            HOT_KEY_MODIFIERS(hotkey.mods | MOD_NOREPEAT_BITS),
            hotkey.vk,
        )
    };
    let primary_registered = primary.is_ok();
    match primary {
        Ok(()) => {
            state
                .print_screen
                .hotkey_registered
                .store(true, Ordering::SeqCst);
            eprintln!("global hotkey: {combo} kayıtlı (RegisterHotKey, id={HOTKEY_ID})");
        }
        Err(error) => eprintln!(
            "global hotkey: {combo} RegisterHotKey başarısız ({error}), klavye kancasıyla dinleniyor"
        ),
    }

    if only_print_screen {
        // The primary registration already covers bare PrintScreen.
        state
            .print_screen
            .print_screen_registered
            .store(primary_registered, Ordering::SeqCst);
        return;
    }

    // While PrintScreen ownership is on, register bare PrintScreen separately so
    // the takeover also works over elevated windows where the hook is blind.
    if state.print_screen.owned.load(Ordering::SeqCst) {
        // SAFETY: same hotkey thread, second distinct hotkey id.
        match unsafe {
            RegisterHotKey(
                None,
                PRINT_SCREEN_TAKEOVER_ID,
                HOT_KEY_MODIFIERS(MOD_NOREPEAT_BITS),
                VK_SNAPSHOT,
            )
        } {
            Ok(()) => {
                state
                    .print_screen
                    .print_screen_registered
                    .store(true, Ordering::SeqCst);
                eprintln!(
                    "PrintScreen devralma kaydı: RegisterHotKey (id={PRINT_SCREEN_TAKEOVER_ID})"
                );
            }
            Err(error) => eprintln!(
                "PrintScreen RegisterHotKey başarısız ({error}), klavye kancasıyla dinleniyor"
            ),
        }
    }
}

/// Starts the dedicated hotkey thread: it registers the current combo and waits
/// for `WM_HOTKEY` / reload messages until the process exits.
pub fn start_hotkey_thread(state: Arc<AppState>) {
    let spawn_result = thread::Builder::new()
        .name("global-hotkey".into())
        .spawn(move || run_hotkey_loop(state));
    if let Err(error) = spawn_result {
        eprintln!("global hotkey thread başlatılamadı: {error}");
    }
}

/// Message loop body of the hotkey thread.
fn run_hotkey_loop(state: Arc<AppState>) {
    // SAFETY: Win32 calls only use stack locals and handles owned by this thread.
    unsafe {
        let thread_id = GetCurrentThreadId();
        state.hotkey_thread_id.store(thread_id, Ordering::SeqCst);

        let combo = state.settings().hotkey;
        apply_hotkey(&state, &combo);

        let mut message: MSG = std::mem::zeroed();
        loop {
            let result = GetMessageW(&mut message, None, 0, 0);
            if result.0 <= 0 {
                break;
            }
            if message.message == WM_APP_RELOAD_HOTKEY {
                // Read the latest value instead of a queued one so rapid saves coalesce.
                let combo = state.settings().hotkey;
                apply_hotkey(&state, &combo);
            } else if message.message == WM_HOTKEY
                && (message.wParam.0 == HOTKEY_ID as usize
                    || message.wParam.0 == PRINT_SCREEN_TAKEOVER_ID as usize)
            {
                overlay::spawn_trigger_capture(&state);
            }
        }
        state.hotkey_thread_id.store(0, Ordering::SeqCst);
    }
}

/// Asks the hotkey thread to re-register the combo currently stored in settings.
pub fn request_hotkey_update(state: &AppState) {
    let thread_id = state.hotkey_thread_id.load(Ordering::SeqCst);
    if thread_id == 0 {
        return;
    }
    // SAFETY: PostThreadMessageW only posts to the id captured when the thread started.
    unsafe {
        let _ = PostThreadMessageW(thread_id, WM_APP_RELOAD_HOTKEY, WPARAM(0), LPARAM(0));
    }
}

/// Stops the hotkey thread by posting `WM_QUIT` to its message queue.
pub fn stop_hotkey_thread(state: &AppState) {
    let thread_id = state.hotkey_thread_id.swap(0, Ordering::SeqCst);
    if thread_id != 0 {
        // SAFETY: posting WM_QUIT makes GetMessageW return 0 on that thread.
        unsafe {
            let _ = PostThreadMessageW(
                thread_id,
                windows::Win32::UI::WindowsAndMessaging::WM_QUIT,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

/// Returns whether `hotkey` needs the low-level keyboard hook instead of `RegisterHotKey`.
pub fn is_bare_print_screen(hotkey: ParsedHotkey) -> bool {
    hotkey.vk == VK_SNAPSHOT && hotkey.mods == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_print_screen_default() {
        let parsed = parse_hotkey("PrintScreen").unwrap();
        assert_eq!(parsed, ParsedHotkey { mods: 0, vk: 0x2C });
        assert!(is_bare_print_screen(parsed));
    }

    #[test]
    fn parses_modifiers_in_any_order_and_case() {
        let parsed = parse_hotkey(" shift + CTRL + s ").unwrap();
        assert_eq!(parsed.mods, MOD_CONTROL.0 | MOD_SHIFT.0);
        assert_eq!(parsed.vk, b'S' as u32);

        let win_alt = parse_hotkey("Win+Alt+9").unwrap();
        assert_eq!(win_alt.mods, MOD_WIN.0 | MOD_ALT.0);
        assert_eq!(win_alt.vk, b'9' as u32);

        assert_eq!(parse_hotkey("Super+F12").unwrap().vk, 0x7B);
        assert_eq!(parse_hotkey("Control+F1").unwrap().vk, 0x70);
        assert_eq!(parse_hotkey("Alt+PgDn").unwrap().vk, 0x22);
        assert!(parse_hotkey("Ctrl+Print").is_err());
    }

    #[test]
    fn modifier_only_print_screen_is_not_bare() {
        let parsed = parse_hotkey("Ctrl+PrintScreen").unwrap();
        assert_eq!(parsed.mods, MOD_CONTROL.0);
        assert_eq!(parsed.vk, 0x2C);
        assert!(!is_bare_print_screen(parsed));
    }

    #[test]
    fn reports_turkish_errors_for_unknown_parts() {
        assert_eq!(
            parse_hotkey("Hyper+K").unwrap_err(),
            "bilinmeyen modifier: Hyper"
        );
        assert_eq!(
            parse_hotkey("Ctrl+Bogus").unwrap_err(),
            "bilinmeyen tuş: Bogus"
        );
        assert_eq!(parse_hotkey("").unwrap_err(), "bilinmeyen tuş: ");
        assert_eq!(parse_hotkey("Ctrl+F13").unwrap_err(), "bilinmeyen tuş: F13");
    }
}
