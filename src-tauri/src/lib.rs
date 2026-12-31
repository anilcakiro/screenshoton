//! Application entry point: wires the Tauri builder, Windows background
//! services, the update helper branch and the debug-mode Vite helper.
//!
//! `run` is called from `main.rs`. It first checks for `--apply-update` (the
//! self-updater helper mode) and only then starts the dev server, the
//! single-instance plugin and the Tauri application.

mod capture;
mod capture_ops;
mod capture_wgc;
mod clipboard;
mod commands;
#[cfg(debug_assertions)]
mod dev_server;
mod dismiss;
mod error;
mod history;
mod hotkey;
mod imaging;
mod keyboard_hook;
mod models;
mod overlay;
mod paths;
mod printscreen;
mod registry;
mod settings;
mod startup;
mod state;
mod theme;
mod tray;
mod updater;
mod window_drag;
mod window_style;

use std::sync::Arc;
use std::thread;
use std::time::Duration;

use tauri::{Listener, Manager};

use crate::state::AppState;

/// Starts the application (or the update helper when `--apply-update` is passed).
///
/// In debug builds a missing Vite dev server is started automatically so the
/// app can be launched straight from Cargo or the Ruststudio debugger.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Update helper mode must run before single-instance and the dev server.
    if std::env::args().any(|arg| arg == updater::APPLY_UPDATE_FLAG) {
        updater::run_apply_update_helper();
        return;
    }

    #[cfg(debug_assertions)]
    let mut dev_server = dev_server::DevServer::ensure()
        .unwrap_or_else(|error| panic!("failed to start frontend dev server: {error}"));

    // `--tray` starts hidden with only the tray icon visible (used by autostart).
    let start_hidden = std::env::args().skip(1).any(|arg| arg == "--tray");

    let builder = tauri::Builder::default()
        // The single-instance plugin must be registered first so a second launch
        // is rejected before any other plugin initialises.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // A second launch simply brings the dashboard back.
            tray::show_main_window(app);
        }))
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::save_settings,
            commands::get_theme,
            commands::get_save_dir,
            commands::pick_save_dir,
            commands::hide_main_window,
            commands::quit_app,
            commands::begin_window_drag,
            commands::get_last_capture_raw,
            commands::extract_region,
            commands::extract_region_to_file,
            commands::copy_annotated_png,
            commands::save_annotated_png,
            commands::close_overlay,
            commands::list_history,
            commands::read_history_thumb,
            commands::read_history_image,
            commands::re_copy_history_image,
            commands::delete_history_image,
            commands::get_version,
            commands::check_for_update,
            commands::download_update,
            commands::install_update,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();

            // Windows 11 draws its own light border around frameless windows;
            // the dashboard paints its rounded border in CSS instead.
            if let Some(window) = app.get_webview_window("main") {
                window_style::remove_dwm_border(&window);
            }

            // Load persisted settings and create the shared state.
            let loaded = settings::load_settings();
            let state = Arc::new(AppState::new(handle.clone(), loaded.clone()));
            state::set_global_state(Arc::clone(&state));
            app.manage(Arc::clone(&state));

            // Apply side effects of the persisted settings: autostart entry and
            // PrintScreen ownership (so capture works right after launch).
            startup::apply_startup(loaded.start_with_windows);
            printscreen::apply_print_screen_ownership(&state, loaded.block_system_print_screen);

            // Tray icon; the dashboard is shown unless `--tray` was passed.
            if let Err(error) = tray::create_tray(&handle) {
                eprintln!("sistem tepsisi oluşturulamadı: {error}");
            }
            if start_hidden {
                tray::set_tray_visible(&handle, true);
            } else {
                tray::show_main_window(&handle);
            }

            // Overlay handshake events are emitted by the overlay page (JS `emit`
            // targets every listener), so they are registered with `listen_any`.
            let background_state = Arc::clone(&state);
            handle.listen_any(overlay::BG_READY_EVENT, move |_event| {
                overlay::on_background_ready(&background_state);
            });
            let painted_state = Arc::clone(&state);
            handle.listen_any(overlay::PAINTED_EVENT, move |_event| {
                overlay::on_painted(&painted_state);
            });

            // Background services: theme changes, global hotkey, keyboard hook.
            theme::spawn_theme_watcher(handle.clone());
            hotkey::start_hotkey_thread(Arc::clone(&state));
            keyboard_hook::start(Arc::clone(&state));
            // Warm the Windows Graphics Capture session in the background so
            // the first screenshot does not pay WGC startup cost.
            capture_wgc::prewarm();

            // Prewarm the hidden overlay once startup has settled.
            let prewarm_state = Arc::clone(&state);
            if let Err(error) =
                thread::Builder::new()
                    .name("prewarm-startup".into())
                    .spawn(move || {
                        thread::sleep(Duration::from_secs(10));
                        overlay::maybe_prewarm_overlay(&prewarm_state);
                    })
            {
                eprintln!("prewarm thread başlatılamadı: {error}");
            }

            Ok(())
        });

    let app = builder
        .build(tauri::generate_context!())
        .expect("error while building the app");

    app.run(move |_app_handle, event| {
        if let tauri::RunEvent::Exit = event {
            // Restore the taskbar and stop the hook/hotkey threads.
            if let Some(state) = state::global_state() {
                overlay::shutdown(state);
            }
            #[cfg(debug_assertions)]
            if let Some(server) = dev_server.as_mut() {
                server.stop();
            }
        }
    });
}
