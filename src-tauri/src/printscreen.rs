//! PrintScreen ownership and the low-level keyboard-hook matching logic.
//!
//! When `block_system_print_screen` is enabled the app writes
//! `HKCU\Control Panel\Keyboard\PrintScreenKeyForSnippingEnabled = 0`, broadcasts
//! `WM_SETTINGCHANGE`, and bare PrintScreen triggers a capture. When disabled
//! the registry value is restored to 1 and PrintScreen passes through to Windows
//! unless it is the configured hotkey.
//!
//! `RegisterHotKey` is tried for every configured hotkey (and for the
//! PrintScreen takeover) because system hotkeys also fire while an elevated
//! window or a fullscreen game has focus, where low-level hooks receive
//! nothing. The hook in [`handle_key_event`] remains the fallback when
//! registration is refused, and swallows the keys it handles.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use windows::Win32::System::Registry::{KEY_QUERY_VALUE, KEY_SET_VALUE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN,
};
use windows::Win32::UI::WindowsAndMessaging::{KBDLLHOOKSTRUCT, LLKHF_UP};

use crate::dismiss::broadcast_setting_change;
use crate::hotkey::VK_SNAPSHOT;
use crate::overlay;
use crate::registry::RegKey;
use crate::state::AppState;

/// Registry subkey that stores the Snipping Tool PrintScreen preference.
const SNIPPING_REG_KEY: &str = r"Control Panel\Keyboard";
/// Value name inside [`SNIPPING_REG_KEY`].
const SNIPPING_REG_VALUE: &str = "PrintScreenKeyForSnippingEnabled";
/// Minimum time between hook-triggered captures while PrintScreen auto-repeats.
const PRINT_SCREEN_COOLDOWN_MS: u64 = 400;

/// Virtual key code of Ctrl (covers both side-specific keys).
const VK_CONTROL: i32 = 0x11;
/// Virtual key code of Alt (covers both side-specific keys).
const VK_MENU: i32 = 0x12;
/// Virtual key code of Shift (covers both side-specific keys).
const VK_SHIFT: i32 = 0x10;
/// Virtual key code of the left Windows key.
const VK_LWIN: i32 = 0x5B;
/// Virtual key code of the right Windows key.
const VK_RWIN: i32 = 0x5C;

/// Applies the PrintScreen setting to the registry and to the hook's ownership flag.
pub fn apply_print_screen_ownership(state: &AppState, enabled: bool) {
    if let Err(error) = set_snipping_print_screen_enabled(!enabled) {
        eprintln!("PrintScreen kayıt defteri ayarı uygulanamadı: {error}");
    }
    state.print_screen.owned.store(enabled, Ordering::SeqCst);
    if enabled {
        eprintln!("PrintScreen tuşu devralındı (Windows Ekran Alıntısı kısayolu kapatıldı)");
    } else {
        eprintln!("PrintScreen tuşu devri bırakıldı (Windows Ekran Alıntısı kısayolu açık)");
    }
}

/// Writes `PrintScreenKeyForSnippingEnabled` (1 = Windows handles the key) and notifies apps.
fn set_snipping_print_screen_enabled(enabled: bool) -> Result<(), String> {
    let key = RegKey::create(SNIPPING_REG_KEY, KEY_SET_VALUE | KEY_QUERY_VALUE)?;
    key.set_dword(SNIPPING_REG_VALUE, u32::from(enabled))?;
    broadcast_setting_change(SNIPPING_REG_KEY);
    Ok(())
}

/// Which modifier keys are currently held down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ModifierState {
    /// Ctrl is down.
    ctrl: bool,
    /// Alt is down.
    alt: bool,
    /// Shift is down.
    shift: bool,
    /// Either Windows key is down.
    win: bool,
}

impl ModifierState {
    /// Reads the physical modifier state (`GetAsyncKeyState` high bit).
    fn read() -> Self {
        Self {
            ctrl: is_key_down(VK_CONTROL),
            alt: is_key_down(VK_MENU),
            shift: is_key_down(VK_SHIFT),
            win: is_key_down(VK_LWIN) || is_key_down(VK_RWIN),
        }
    }

    /// Returns whether the held modifiers match `required` exactly.
    fn matches(&self, required: u32) -> bool {
        self.ctrl == (required & MOD_CONTROL.0 != 0)
            && self.alt == (required & MOD_ALT.0 != 0)
            && self.shift == (required & MOD_SHIFT.0 != 0)
            && self.win == (required & MOD_WIN.0 != 0)
    }
}

/// Returns whether a virtual key is currently held down.
fn is_key_down(vk: i32) -> bool {
    // SAFETY: GetAsyncKeyState only reads keyboard state for the given vk.
    (unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000) != 0
}

/// Returns whether the physically held modifiers match `required` exactly.
fn modifiers_match(required: u32) -> bool {
    ModifierState::read().matches(required)
}

/// Processes one low-level keyboard event; returns true when the hook must
/// swallow it.
///
/// Handles the configured global hotkey and the PrintScreen takeover. A combo
/// that `RegisterHotKey` accepted is left to the system so it fires exactly
/// once; otherwise the hook fires [`overlay::spawn_trigger_capture`] itself,
/// with a cooldown against auto-repeat.
pub fn handle_key_event(state: &Arc<AppState>, event: &KBDLLHOOKSTRUCT) -> bool {
    let vk = event.vkCode;
    let is_key_up = (event.flags.0 & LLKHF_UP.0) != 0;
    let owned = state.print_screen.owned.load(Ordering::SeqCst);
    let hotkey_vk = state.print_screen.hotkey_vk.load(Ordering::SeqCst);
    let hotkey_mods = state.print_screen.hotkey_mods.load(Ordering::SeqCst);
    let hotkey_registered = state.print_screen.hotkey_registered.load(Ordering::SeqCst);
    let print_screen_registered = state
        .print_screen
        .print_screen_registered
        .load(Ordering::SeqCst);

    if vk == VK_SNAPSHOT {
        // Only swallow the key-up that belongs to a key-down we swallowed.
        if is_key_up {
            return state
                .print_screen
                .swallow_print_screen_up
                .swap(false, Ordering::SeqCst);
        }

        let no_modifiers = modifiers_match(0);
        let matches_hotkey = hotkey_vk == VK_SNAPSHOT && modifiers_match(hotkey_mods);
        let covered_by_hotkey = matches_hotkey && hotkey_registered;
        let covered_by_takeover = owned && no_modifiers && print_screen_registered;
        if covered_by_hotkey || covered_by_takeover {
            // The system hotkey (WM_HOTKEY) handles this press.
            return false;
        }

        let bare_takeover = owned && no_modifiers;
        if !matches_hotkey && !bare_takeover {
            return false;
        }
        let swallow = owned || !hotkey_registered;
        if swallow
            && state
                .print_screen
                .swallow_print_screen_up
                .load(Ordering::SeqCst)
        {
            // Auto-repeat of a press that is already being handled.
            return true;
        }
        fire_with_cooldown(state);
        if swallow {
            state
                .print_screen
                .swallow_print_screen_up
                .store(true, Ordering::SeqCst);
        }
        return swallow;
    }

    // Non-PrintScreen keys only matter when they are the configured hotkey.
    if hotkey_vk == 0 || hotkey_vk != vk {
        return false;
    }
    if hotkey_registered {
        // RegisterHotKey owns the combo; do not fire twice or swallow it.
        return false;
    }
    if is_key_up {
        return state
            .print_screen
            .swallow_hotkey_up
            .swap(false, Ordering::SeqCst);
    }
    if !modifiers_match(hotkey_mods) {
        return false;
    }
    if state.print_screen.swallow_hotkey_up.load(Ordering::SeqCst) {
        // Auto-repeat of a press that was already handled.
        return true;
    }
    fire_with_cooldown(state);
    state
        .print_screen
        .swallow_hotkey_up
        .store(true, Ordering::SeqCst);
    true
}

/// Triggers a capture unless the hook fired within the cooldown window.
fn fire_with_cooldown(state: &Arc<AppState>) {
    let now_ms = current_time_ms();
    let last_ms = state.print_screen.last_fire_ms.load(Ordering::Relaxed);
    if now_ms.saturating_sub(last_ms) >= PRINT_SCREEN_COOLDOWN_MS {
        state
            .print_screen
            .last_fire_ms
            .store(now_ms, Ordering::Relaxed);
        overlay::spawn_trigger_capture(state);
    }
}

/// Milliseconds since the Unix epoch; good enough for the auto-repeat cooldown.
fn current_time_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifier_matching_requires_exact_combo() {
        let ctrl_shift = ModifierState {
            ctrl: true,
            alt: false,
            shift: true,
            win: false,
        };
        assert!(ctrl_shift.matches(MOD_CONTROL.0 | MOD_SHIFT.0));
        assert!(!ctrl_shift.matches(MOD_CONTROL.0));
        assert!(!ctrl_shift.matches(0));

        let none = ModifierState {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
        };
        assert!(none.matches(0));
        assert!(!none.matches(MOD_ALT.0));

        let win = ModifierState {
            ctrl: false,
            alt: false,
            shift: false,
            win: true,
        };
        assert!(win.matches(MOD_WIN.0));
        assert!(!win.matches(MOD_ALT.0 | MOD_WIN.0));
    }
}
