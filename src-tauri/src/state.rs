//! Process-wide application state shared by Tauri commands, window code and
//! the Win32 callbacks (keyboard hook and hotkey thread).
//!
//! `AppState` is created once in `setup`, stored in Tauri's managed state as an
//! `Arc` and also published through [`global_state`] so static callbacks that
//! receive no user pointer can reach it.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use image::RgbaImage;
use tauri::AppHandle;

use crate::error::AppError;
use crate::imaging;
use crate::models::AppSettings;
use crate::updater::UpdaterState;

/// Locks a mutex, recovering the data if a previous holder panicked.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Latest full-screen capture shared by the overlay commands and region
/// extraction.
#[derive(Default)]
pub struct CaptureSlot {
    /// RGBA pixels of the most recent capture.
    pub image: Option<Arc<RgbaImage>>,
}

/// Overlay lifecycle flags. The transitions are ported one-to-one from the Go
/// service because they encode the paint/show handshake with the webview.
#[derive(Default)]
pub struct OverlayFlags {
    /// The overlay has been shown at least once (controls window reuse).
    pub ever_shown: AtomicBool,
    /// A new frame is expected to be painted soon.
    pub paint_pending: AtomicBool,
    /// The overlay has already been shown once before (subsequent show).
    pub been_shown: AtomicBool,
    /// Next paint event should hide the taskbar again.
    pub paint_hide_ok: AtomicBool,
    /// Show immediately on the next `overlay:painted` (cached background reuse).
    pub show_on_fresh_paint: AtomicBool,
    /// Capture session counter; timers check it to become no-ops when stale.
    pub session_seq: AtomicU64,
    /// Guard thread generation; bumping it stops the running guard.
    pub guard_seq: AtomicU64,
    /// Close sequence token; bumping it invalidates pending close timers.
    pub close_token: AtomicU64,
    /// True from the start of a close until it has hidden the window.
    pub closing: AtomicBool,
    /// True while the overlay is active and Alt+Tab blocking is in effect.
    pub alt_tab_active: AtomicBool,
    /// Physical Alt key state tracked by the keyboard hook.
    pub alt_physically_held: AtomicBool,
}

/// PrintScreen ownership, global hotkey and hook trigger bookkeeping.
///
/// The hotkey thread publishes the parsed combo here so the keyboard hook can
/// act as a fallback when `RegisterHotKey` is refused, and can stay silent when
/// the system already delivers `WM_HOTKEY` (avoiding a double trigger).
#[derive(Default)]
pub struct PrintScreenState {
    /// Windows' own PrintScreen handling is disabled and the hook swallows the key.
    pub owned: AtomicBool,
    /// The configured global hotkey is bare PrintScreen.
    pub hotkey: AtomicBool,
    /// `MOD_*` bitmask of the configured global hotkey.
    pub hotkey_mods: AtomicU32,
    /// Virtual-key code of the configured global hotkey; 0 when unset.
    pub hotkey_vk: AtomicU32,
    /// `RegisterHotKey` accepted the configured hotkey (system delivers `WM_HOTKEY`).
    pub hotkey_registered: AtomicBool,
    /// Bare PrintScreen is covered by `RegisterHotKey` (as hotkey or takeover key).
    pub print_screen_registered: AtomicBool,
    /// A PrintScreen key-down was swallowed by the hook; its key-up must follow.
    pub swallow_print_screen_up: AtomicBool,
    /// A fallback hotkey key-down was swallowed; its key-up and repeats follow.
    pub swallow_hotkey_up: AtomicBool,
    /// Unix-epoch milliseconds of the last hook-triggered capture (anti-repeat).
    pub last_fire_ms: AtomicU64,
}

/// Everything the backend needs at runtime.
pub struct AppState {
    /// Handle used to emit events, reach windows and schedule main-thread work.
    pub app: AppHandle,
    /// Persisted settings (use [`Self::settings`] for a copy).
    pub settings: Mutex<AppSettings>,
    /// Latest full-screen capture.
    pub capture: Mutex<CaptureSlot>,
    /// Overlay lifecycle flags.
    pub overlay: OverlayFlags,
    /// PrintScreen state.
    pub print_screen: PrintScreenState,
    /// Id of the global-hotkey thread while it is running.
    pub hotkey_thread_id: AtomicU32,
    /// Id of the keyboard-hook thread while it is running.
    pub hook_thread_id: AtomicU32,
    /// Pending release / staged updater state.
    pub updater: Mutex<UpdaterState>,
}

impl AppState {
    /// Creates the state with the given handle and already-loaded settings.
    pub fn new(app: AppHandle, settings: AppSettings) -> Self {
        Self {
            app,
            settings: Mutex::new(settings),
            capture: Mutex::new(CaptureSlot::default()),
            overlay: OverlayFlags::default(),
            print_screen: PrintScreenState::default(),
            hotkey_thread_id: AtomicU32::new(0),
            hook_thread_id: AtomicU32::new(0),
            updater: Mutex::new(UpdaterState::default()),
        }
    }

    /// Returns a copy of the current settings.
    pub fn settings(&self) -> AppSettings {
        lock(&self.settings).clone()
    }

    /// Replaces the stored capture with `image`.
    pub fn store_capture(&self, image: RgbaImage) {
        lock(&self.capture).image = Some(Arc::new(image));
    }

    /// Returns the latest capture as a raw RGBA frame for the overlay canvas.
    ///
    /// The frame layout is produced by [`imaging::encode_raw_frame`]; an empty
    /// buffer means nothing has been captured yet. Raw pixels skip PNG encoding
    /// and base64 on the overlay's hot path, keeping the capture-to-show latency
    /// low even in unoptimised debug builds.
    pub fn capture_raw_rgba(&self) -> Vec<u8> {
        let image = lock(&self.capture).image.clone();
        match image {
            Some(image) => imaging::encode_raw_frame(&image),
            None => Vec::new(),
        }
    }

    /// Crops a region out of the latest capture (clamped to the image bounds).
    pub fn crop_capture(&self, x: i64, y: i64, w: i64, h: i64) -> Result<RgbaImage, AppError> {
        let image = lock(&self.capture)
            .image
            .clone()
            .ok_or(AppError::NoCapture)?;
        imaging::crop_rgba(&image, x, y, w, h)
    }
}

/// Global state used by static Win32 callbacks that have no user-data pointer.
static GLOBAL_STATE: OnceLock<Arc<AppState>> = OnceLock::new();

/// Publishes the state for [`global_state`]. Later calls are ignored.
pub fn set_global_state(state: Arc<AppState>) {
    let _ = GLOBAL_STATE.set(state);
}

/// Returns the published state once `setup` has installed it.
pub fn global_state() -> Option<&'static Arc<AppState>> {
    GLOBAL_STATE.get()
}
