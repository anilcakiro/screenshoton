//! Smooth, animated dragging for the frameless dashboard/editor window.
//!
//! The native Windows caption move loop snaps the window rigidly to the
//! cursor. Instead, [`begin_window_drag`] drives the move itself: it samples
//! the global cursor at ~125 Hz and eases the window toward the cursor with
//! exponential smoothing, then glides to rest after the mouse button is
//! released. Because the UI thread is not blocked in a modal move loop, the
//! webview keeps painting, so the frontend's lift effect stays smooth too.

use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use tauri::WebviewWindow;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
};

/// Time constant of the exponential follow curve, in seconds.
const FOLLOW_TAU_SECS: f64 = 0.042;
/// Delay between cursor samples (one step per 8 ms, ≈125 Hz).
const SAMPLE_INTERVAL: Duration = Duration::from_millis(8);
/// Longest time spent gliding to rest after the mouse button is released.
const SETTLE_MAX: Duration = Duration::from_millis(180);
/// Distance (px) below which the window counts as being at rest.
const REST_EPSILON: f64 = 0.25;

/// Monotonic id of the active drag; bumping it cancels any earlier worker.
static DRAG_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Starts (or restarts) a smooth drag of `window` and blocks until it settles.
///
/// The grab offset between the cursor and the window origin is captured when
/// this is called, so the window does not jump on the first frame. Returns an
/// error when the native handle, position or cursor cannot be read; releasing
/// the mouse button ends the glide normally and is not an error.
pub fn begin_window_drag(window: &WebviewWindow) -> Result<(), String> {
    let hwnd = window
        .hwnd()
        .map_err(|error| format!("pencere tutamacı alınamadı: {error}"))?;
    let start = window
        .outer_position()
        .map_err(|error| format!("pencere konumu okunamadı: {error}"))?;
    let mut cursor = POINT::default();
    // SAFETY: GetCursorPos only writes into the provided POINT.
    unsafe { GetCursorPos(&mut cursor) }
        .map_err(|error| format!("imleç konumu okunamadı: {error}"))?;

    // Cursor-to-origin offset at grab time; the window keeps this offset from
    // the cursor while easing toward it.
    let grab_dx = f64::from(cursor.x - start.x);
    let grab_dy = f64::from(cursor.y - start.y);
    let generation = DRAG_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;

    let mut x = f64::from(start.x);
    let mut y = f64::from(start.y);
    let mut target_x = x;
    let mut target_y = y;
    let mut last_applied = (start.x, start.y);
    let mut released_at: Option<Instant> = None;
    let mut last_tick = Instant::now();

    loop {
        // A newer drag took over while this one was sleeping.
        if DRAG_GENERATION.load(Ordering::SeqCst) != generation {
            return Ok(());
        }
        thread::sleep(SAMPLE_INTERVAL);

        let now = Instant::now();
        let dt = (now - last_tick).as_secs_f64().max(0.001);
        last_tick = now;

        let held = button_held();
        if held && released_at.is_none() {
            // While the button is down the cursor steers the target position.
            let mut point = POINT::default();
            // SAFETY: GetCursorPos only writes into the provided POINT.
            if unsafe { GetCursorPos(&mut point) }.is_ok() {
                target_x = f64::from(point.x) - grab_dx;
                target_y = f64::from(point.y) - grab_dy;
            }
        } else if released_at.is_none() {
            // Keep the last target and glide into it.
            released_at = Some(now);
        }

        // Frame-rate independent exponential smoothing toward the target.
        let alpha = 1.0 - (-dt / FOLLOW_TAU_SECS).exp();
        x += (target_x - x) * alpha;
        y += (target_y - y) * alpha;

        let remaining = ((target_x - x).powi(2) + (target_y - y).powi(2)).sqrt();
        let settle_done = released_at.is_some_and(|released| {
            remaining <= REST_EPSILON || now.duration_since(released) >= SETTLE_MAX
        });
        if settle_done {
            // Finish exactly on the target so the drop is never off by a pixel.
            apply_position(hwnd, target_x, target_y, &mut last_applied);
            return Ok(());
        }
        apply_position(hwnd, x, y, &mut last_applied);
    }
}

/// Returns `true` while the primary mouse button is physically down.
fn button_held() -> bool {
    // SAFETY: GetAsyncKeyState takes no pointers and always succeeds.
    (unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } as u16 & 0x8000) != 0
}

/// Moves `hwnd` to the rounded `(x, y)` unless that is the last applied spot.
fn apply_position(hwnd: HWND, x: f64, y: f64, last_applied: &mut (i32, i32)) {
    let next = (x.round() as i32, y.round() as i32);
    if next == *last_applied || hwnd.0.is_null() {
        return;
    }
    *last_applied = next;
    // SAFETY: `hwnd` is the live window being dragged; the flags keep size,
    // z-order and focus untouched.
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            None,
            next.0,
            next.1,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
}
