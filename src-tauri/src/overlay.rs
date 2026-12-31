//! Fullscreen capture overlay: trigger handling, window lifecycle and the
//! paint/show handshake with the React overlay page.
//!
//! The flow mirrors the original Wails service one-to-one so the UI keeps its
//! flicker-free behaviour:
//!
//! 1. [`trigger_capture`] grabs the primary monitor, stores the frame and
//!    creates or reconfigures the hidden `overlay` webview window (emitting
//!    `overlay:new-capture` when the window already exists).
//! 2. The overlay page loads the capture and emits `overlay:background-ready`
//!    (first show) and `overlay:painted` (every painted frame) back to Rust.
//! 3. [`on_painted`] swaps the window in with [`show_overlay_now`], which shows
//!    and focuses it, hides the taskbar and starts the topmost guard.
//! 4. [`close_overlay`] clears the Alt+Tab blocking flags, restores the taskbar,
//!    lets the page fade the overlay out (`overlay:closing`), then emits
//!    `overlay:closed` and hides the window.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

use crate::capture::{self, MonitorRect};
use crate::dismiss;
use crate::hotkey;
use crate::keyboard_hook;
use crate::state::AppState;

/// Label of the overlay webview window.
pub const OVERLAY_LABEL: &str = "overlay";
/// Emitted to the overlay page after the capture in memory has been replaced.
pub const EVENT_NEW_CAPTURE: &str = "overlay:new-capture";
/// Emitted to the overlay page as the window starts its closing fade-out.
pub const EVENT_CLOSING: &str = "overlay:closing";
/// Emitted to the overlay page shortly before the window is hidden again.
pub const EVENT_CLOSED: &str = "overlay:closed";
/// Sent by the overlay page when its first background image has loaded.
pub const BG_READY_EVENT: &str = "overlay:background-ready";
/// Sent by the overlay page every time a background frame has been painted.
pub const PAINTED_EVENT: &str = "overlay:painted";

/// Delay before the first show is forced when `overlay:background-ready` never arrives.
///
/// Debug builds are unoptimised and, when the overlay was not prewarmed, also
/// have to load the React page before painting, so they wait longer before
/// assuming the handshake is stuck.
#[cfg(debug_assertions)]
const FIRST_SHOW_FALLBACK_MS: u64 = 3_000;
/// Release delay before the first show is forced.
#[cfg(not(debug_assertions))]
const FIRST_SHOW_FALLBACK_MS: u64 = 900;
/// Delay before a cached-frame show is forced when `overlay:painted` never arrives.
#[cfg(debug_assertions)]
const FRESH_PAINT_TIMEOUT_MS: u64 = 2_500;
/// Release delay before a cached-frame show is forced.
#[cfg(not(debug_assertions))]
const FRESH_PAINT_TIMEOUT_MS: u64 = 250;
/// Delay before the taskbar is hidden again after a show.
const PAINT_SETTLE_MS: u64 = 300;
/// Delay before manually restoring foreground/focus after `show()`.
const FORCE_FOREGROUND_DELAY_MS: u64 = 60;
/// Interval of the topmost/taskbar guard while the overlay is visible.
const GUARD_INTERVAL_MS: u64 = 500;
/// Delay between emitting `overlay:closing` and `overlay:closed`.
///
/// The overlay page's closing animation runs for 130 ms; the extra margin
/// covers event delivery latency so the fade is never cut short before the
/// page resets its state and the window hides.
const CLOSE_ANIM_MS: u64 = 160;
/// Delay between emitting `overlay:closed` and hiding the window.
const CLOSE_HIDE_DELAY_MS: u64 = 30;

/// Spawns a background thread that captures the screen and shows the overlay.
///
/// Used by the global hotkey and keyboard hook; never blocks the caller.
pub fn spawn_trigger_capture(state: &Arc<AppState>) {
    let state = Arc::clone(state);
    let spawned = thread::Builder::new()
        .name("capture-trigger".into())
        .spawn(move || trigger_capture(&state));
    if let Err(error) = spawned {
        eprintln!("capture thread başlatılamadı: {error}");
    }
}

/// Spawns a background thread that closes the overlay (safe from the hook callback).
pub fn spawn_close_overlay(state: &Arc<AppState>) {
    let state = Arc::clone(state);
    let spawned = thread::Builder::new()
        .name("overlay-close".into())
        .spawn(move || close_overlay(&state));
    if let Err(error) = spawned {
        eprintln!("overlay kapatma thread'i başlatılamadı: {error}");
    }
}

/// Reads the primary monitor's scale factor, defaulting to `1.0` on failure.
fn primary_scale(app: &AppHandle) -> f64 {
    app.primary_monitor()
        .ok()
        .flatten()
        .map(|monitor| monitor.scale_factor())
        .filter(|scale| scale.is_finite() && *scale > 0.0)
        .unwrap_or(1.0)
}

/// Returns the overlay window when it exists.
fn overlay_window(state: &AppState) -> Option<WebviewWindow> {
    state.app.get_webview_window(OVERLAY_LABEL)
}

/// Moves/resizes the overlay onto `bounds` and keeps it topmost.
fn configure_overlay_window(window: &WebviewWindow, bounds: MonitorRect) {
    let _ = window.set_position(PhysicalPosition::new(bounds.x, bounds.y));
    let _ = window.set_size(PhysicalSize::new(
        bounds.width.max(1) as u32,
        bounds.height.max(1) as u32,
    ));
    let _ = window.set_always_on_top(true);
}

/// Builds the hidden, transparent, frameless, always-on-top overlay window.
///
/// Must be called on the main thread. The initial logical size is the monitor's
/// physical size divided by its scale factor; the caller re-applies the exact
/// physical bounds right after creation.
fn build_overlay_window(
    app: &AppHandle,
    bounds: MonitorRect,
    scale: f64,
) -> tauri::Result<WebviewWindow> {
    let logical_width = (bounds.width as f64 / scale + 0.5).floor().max(1.0);
    let logical_height = (bounds.height as f64 / scale + 0.5).floor().max(1.0);
    let window = WebviewWindowBuilder::new(
        app,
        OVERLAY_LABEL,
        WebviewUrl::App("index.html#/overlay".into()),
    )
    .title("Overlay")
    .inner_size(logical_width, logical_height)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .shadow(false)
    .visible(false)
    .resizable(false)
    .focused(false)
    .disable_drag_drop_handler()
    .build()?;
    // No stray light DWM border along the screen edge while capturing.
    crate::window_style::remove_dwm_border(&window);
    Ok(window)
}

/// Creates the overlay window or repositions an existing one over `bounds`.
///
/// An existing window receives `overlay:new-capture` so its React page reloads
/// the fresh frame; a newly created window emits nothing because it loads the
/// capture itself on mount. Window creation is dispatched to the main thread
/// and awaited so callers observe the same synchronous behaviour as Wails.
fn ensure_overlay_window(state: &Arc<AppState>, bounds: MonitorRect, scale: f64) {
    if let Some(window) = overlay_window(state) {
        configure_overlay_window(&window, bounds);
        let _ = state.app.emit(EVENT_NEW_CAPTURE, ());
        return;
    }

    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let app = state.app.clone();
    let app_for_main = app.clone();
    let dispatched = app.run_on_main_thread(move || {
        // Re-check on the main thread: another trigger may have created the window
        // while this closure was queued.
        if let Some(window) = app_for_main.get_webview_window(OVERLAY_LABEL) {
            configure_overlay_window(&window, bounds);
            let _ = app_for_main.emit(EVENT_NEW_CAPTURE, ());
        } else {
            match build_overlay_window(&app_for_main, bounds, scale) {
                Ok(window) => configure_overlay_window(&window, bounds),
                Err(error) => eprintln!("overlay penceresi oluşturulamadı: {error}"),
            }
        }
        let _ = done_tx.send(());
    });
    if let Err(error) = dispatched {
        eprintln!("overlay oluşturma ana iş parçacığına iletilemedi: {error}");
        return;
    }
    // `send_user_message` runs inline on the main thread, so this only really
    // waits when the caller is the hotkey/hook/timer thread.
    let _ = done_rx.recv_timeout(Duration::from_secs(2));
}

/// Captures the primary monitor and prepares/shows the overlay for it.
///
/// Ignored while the overlay is already visible. Otherwise it invalidates any
/// pending close-hide, dismisses Start/Search flyouts, captures the screen,
/// stores the frame and brings the overlay up (immediately on fresh paint when
/// the window has been shown before, or on `background-ready` on first show).
pub fn trigger_capture(state: &Arc<AppState>) {
    // A visible overlay means a capture session is already in progress.
    if overlay_window(state).is_some_and(|window| window.is_visible().unwrap_or(false)) {
        return;
    }

    // Invalidate pending close timers: a new session is starting right now.
    state.overlay.close_token.fetch_add(1, Ordering::SeqCst);
    state.overlay.closing.store(false, Ordering::SeqCst);
    state
        .overlay
        .show_on_fresh_paint
        .store(false, Ordering::SeqCst);
    dismiss::dismiss_shell_surfaces();
    let seq = state.overlay.session_seq.fetch_add(1, Ordering::SeqCst) + 1;

    // Grab the screen after the shell flyouts were dismissed.
    let started = std::time::Instant::now();
    let (bounds, image) = match capture::capture_primary_monitor() {
        Ok(captured) => captured,
        Err(error) => {
            eprintln!("Capture Failed: {error}");
            return;
        }
    };
    state.store_capture(image);

    // A previously shown (and now hidden) overlay is still mounted with the old
    // frame; show it as soon as the new frame has painted instead of waiting for
    // a fresh `background-ready`.
    let reuse = state.overlay.ever_shown.load(Ordering::SeqCst);
    if reuse {
        state
            .overlay
            .show_on_fresh_paint
            .store(true, Ordering::SeqCst);
        let timeout_state = Arc::clone(state);
        let _ = thread::Builder::new()
            .name("overlay-fresh-paint-timeout".into())
            .spawn(move || {
                thread::sleep(Duration::from_millis(FRESH_PAINT_TIMEOUT_MS));
                if timeout_state.overlay.session_seq.load(Ordering::SeqCst) != seq {
                    return;
                }
                if timeout_state
                    .overlay
                    .show_on_fresh_paint
                    .swap(false, Ordering::SeqCst)
                    && timeout_state.overlay.ever_shown.load(Ordering::SeqCst)
                {
                    eprintln!("fresh-paint timeout: painted gelmedi, mevcut kareyle gösteriliyor");
                    show_overlay_now(&timeout_state, seq);
                }
            });
    }

    let scale = primary_scale(&state.app);
    ensure_overlay_window(state, bounds, scale);
    if overlay_window(state).is_none() {
        return;
    }

    // First show waits for the webview to report `background-ready`; if that
    // never arrives, force the window after the fallback delay.
    if !reuse {
        let fallback_state = Arc::clone(state);
        let _ = thread::Builder::new()
            .name("overlay-first-show-fallback".into())
            .spawn(move || {
                thread::sleep(Duration::from_millis(FIRST_SHOW_FALLBACK_MS));
                if fallback_state.overlay.session_seq.load(Ordering::SeqCst) != seq {
                    return;
                }
                if fallback_state
                    .overlay
                    .ever_shown
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
                {
                    eprintln!(
                        "first-show fallback timeout: background-ready gelmedi, zorla gösteriliyor"
                    );
                    show_overlay_now(&fallback_state, seq);
                }
            });
    }

    eprintln!(
        "overlay capture in {:?} (bounds {:?}, scale {:.2})",
        started.elapsed(),
        bounds,
        scale
    );
}

/// Shows and focuses the overlay for session `seq`, hides the taskbar and
/// starts the topmost guard.
pub fn show_overlay_now(state: &Arc<AppState>, seq: u64) {
    let Some(window) = overlay_window(state) else {
        return;
    };

    state.overlay.alt_tab_active.store(true, Ordering::SeqCst);
    state.overlay.closing.store(false, Ordering::SeqCst);
    let _ = window.show();
    let _ = window.set_focus();
    // Re-insert the overlay at the top of the topmost band right away so it
    // covers apps that are topmost or fullscreen themselves.
    if let Ok(hwnd) = window.hwnd() {
        dismiss::keep_overlay_on_top(hwnd);
    }
    state.overlay.ever_shown.store(true, Ordering::SeqCst);
    dismiss::set_taskbar_visible(false);
    start_overlay_guard(state);

    // Show/Focus can be blocked by the Windows foreground lock, in which case
    // keyboard input never reaches the overlay. Retry shortly afterwards with
    // AttachThreadInput on the UI thread and focus the webview again.
    if let Ok(hwnd) = window.hwnd() {
        let raw_hwnd = dismiss::hwnd_to_raw(hwnd);
        let state = Arc::clone(state);
        let window = window.clone();
        let _ = thread::Builder::new()
            .name("overlay-force-foreground".into())
            .spawn(move || {
                thread::sleep(Duration::from_millis(FORCE_FOREGROUND_DELAY_MS));
                if overlay_window(&state).is_none() || !window.is_visible().unwrap_or(false) {
                    return;
                }
                let _ = state.app.run_on_main_thread(move || {
                    dismiss::force_foreground(dismiss::hwnd_from_raw(raw_hwnd));
                });
                let _ = window.set_focus();
            });
    }

    state.overlay.paint_pending.store(true, Ordering::SeqCst);
    let subsequent = state.overlay.been_shown.swap(true, Ordering::SeqCst);
    let settle_state = Arc::clone(state);
    let _ = thread::Builder::new()
        .name("overlay-paint-settle".into())
        .spawn(move || {
            thread::sleep(Duration::from_millis(PAINT_SETTLE_MS));
            if settle_state.overlay.session_seq.load(Ordering::SeqCst) != seq {
                return;
            }
            // If the webview has not reported a paint yet, the 300 ms timer
            // takes over hiding the taskbar; otherwise `on_painted` does it.
            if settle_state
                .overlay
                .paint_pending
                .compare_exchange(true, false, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
                && overlay_window(&settle_state)
                    .is_some_and(|window| window.is_visible().unwrap_or(false))
            {
                dismiss::set_taskbar_visible(false);
            }
        });
    if subsequent {
        // Only a window that has already been on screen once will fire the
        // "subsequent" `overlay:painted` we rely on below.
        state.overlay.paint_hide_ok.store(true, Ordering::SeqCst);
    }
}

/// Keeps the visible overlay above the topmost band and re-hides the taskbar
/// until [`stop_overlay_guard`] bumps the guard generation.
fn start_overlay_guard(state: &Arc<AppState>) {
    let seq = state.overlay.guard_seq.fetch_add(1, Ordering::SeqCst) + 1;
    let state = Arc::clone(state);
    let _ = thread::Builder::new()
        .name("overlay-guard".into())
        .spawn(move || loop {
            thread::sleep(Duration::from_millis(GUARD_INTERVAL_MS));
            if state.overlay.guard_seq.load(Ordering::SeqCst) != seq {
                return;
            }
            let Some(window) = overlay_window(&state) else {
                continue;
            };
            if !window.is_visible().unwrap_or(false) {
                continue;
            }
            dismiss::set_taskbar_visible(false);
            if let Ok(hwnd) = window.hwnd() {
                let raw_hwnd = dismiss::hwnd_to_raw(hwnd);
                let _ = state.app.run_on_main_thread(move || {
                    dismiss::keep_overlay_on_top(dismiss::hwnd_from_raw(raw_hwnd));
                });
            }
        });
}

/// Stops the topmost/taskbar guard by invalidating its generation.
fn stop_overlay_guard(state: &AppState) {
    state.overlay.guard_seq.fetch_add(1, Ordering::SeqCst);
}

/// Handles `overlay:background-ready` from the overlay page.
///
/// The first ready signal triggers the very first show; later ones are ignored.
pub fn on_background_ready(state: &Arc<AppState>) {
    if state
        .overlay
        .ever_shown
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        eprintln!("overlay:background-ready → ilk gösterim");
        show_overlay_now(state, state.overlay.session_seq.load(Ordering::SeqCst));
    }
}

/// Handles `overlay:painted` from the overlay page.
///
/// Either shows a cached-frame overlay immediately, or completes the
/// "subsequent paint" handshake by hiding the taskbar once more.
pub fn on_painted(state: &Arc<AppState>) {
    if state
        .overlay
        .show_on_fresh_paint
        .swap(false, Ordering::SeqCst)
    {
        eprintln!("overlay:painted → taze kareyle gösterim");
        show_overlay_now(state, state.overlay.session_seq.load(Ordering::SeqCst));
        return;
    }
    if state.overlay.paint_hide_ok.load(Ordering::SeqCst)
        && state.overlay.paint_hide_ok.swap(false, Ordering::SeqCst)
        && state.overlay.paint_pending.swap(false, Ordering::SeqCst)
        && overlay_window(state).is_some_and(|window| window.is_visible().unwrap_or(false))
    {
        dismiss::set_taskbar_visible(false);
    }
}

/// Closes the overlay: restores the taskbar, clears Alt+Tab blocking flags,
/// starts the page's fade-out (`overlay:closing`), emits `overlay:closed` once
/// the animation had time to finish and hides the window 30 ms later.
///
/// Repeated close requests while a close is already running are ignored. Both
/// timers verify the close token and session sequence so a new capture started
/// in between cancels the pending hide.
pub fn close_overlay(state: &Arc<AppState>) {
    if overlay_window(state).is_none() || state.overlay.closing.swap(true, Ordering::SeqCst) {
        return;
    }

    stop_overlay_guard(state);
    state.overlay.alt_tab_active.store(false, Ordering::SeqCst);
    state
        .overlay
        .alt_physically_held
        .store(false, Ordering::SeqCst);
    dismiss::set_taskbar_visible(true);
    let _ = state.app.emit(EVENT_CLOSING, ());

    let token = state.overlay.close_token.fetch_add(1, Ordering::SeqCst) + 1;
    let seq = state.overlay.session_seq.load(Ordering::SeqCst);
    let state = Arc::clone(state);
    let _ = thread::Builder::new()
        .name("overlay-close-hide".into())
        .spawn(move || {
            let still_current = || {
                state.overlay.close_token.load(Ordering::SeqCst) == token
                    && state.overlay.session_seq.load(Ordering::SeqCst) == seq
            };
            // Let the page's closing fade-out play before resetting its state.
            thread::sleep(Duration::from_millis(CLOSE_ANIM_MS));
            if !still_current() {
                return;
            }
            let _ = state.app.emit(EVENT_CLOSED, ());
            thread::sleep(Duration::from_millis(CLOSE_HIDE_DELAY_MS));
            if !still_current() {
                return;
            }
            if let Some(window) = overlay_window(&state) {
                let _ = window.hide();
            }
            // A close that lost the race is already handled by the new session;
            // only release the guard when this close actually hid the window.
            state.overlay.closing.store(false, Ordering::SeqCst);
        });
}

/// Creates the hidden overlay ahead of time when `prewarmOverlay` is enabled
/// and no overlay window exists yet.
pub fn maybe_prewarm_overlay(state: &Arc<AppState>) {
    if overlay_window(state).is_some() || !state.settings().prewarm_overlay {
        return;
    }
    let bounds = match capture::primary_monitor_rect() {
        Ok(bounds) => bounds,
        Err(error) => {
            eprintln!("overlay prewarm: {error}");
            return;
        }
    };
    let scale = primary_scale(&state.app);
    ensure_overlay_window(state, bounds, scale);
    eprintln!("overlay prewarmed (hidden)");
}

/// Restores the taskbar and stops the overlay guard, global hotkey and keyboard hook.
///
/// Called once on `RunEvent::Exit`.
pub fn shutdown(state: &AppState) {
    stop_overlay_guard(state);
    dismiss::set_taskbar_visible(true);
    keyboard_hook::stop(state);
    hotkey::stop_hotkey_thread(state);
}
