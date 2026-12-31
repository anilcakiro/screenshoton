//! Tauri backend adapter: the single place the React UI talks to Rust.
//!
//! Every command is wrapped so failures always arrive as `Error` instances
//! (the UI reads `err.message`), and events keep the `{ data }` shape the
//! original components already expect.

import { invoke } from "@tauri-apps/api/core";
import { emit, listen, type UnlistenFn } from "@tauri-apps/api/event";

/** Persistent application settings, mirrored by `settings.rs` on the Rust side. */
export interface AppSettings {
    autoSavePNG: boolean;
    theme: "system" | "light" | "dark";
    hotkey: string;
    overlayCopy: string;
    overlaySave: string;
    overlayCancel: string;
    overlayReselect: string;
    afterSelect: "manual" | "copy" | "save";
    saveDir: string;
    showCopiedHistory: boolean;
    startWithWindows: boolean;
    prewarmOverlay: boolean;
    blockSystemPrintScreen: boolean;
}

/** One PNG saved in the screenshot history. */
export interface HistoryItem {
    name: string;
    path: string;
    kind: "clip" | "file";
    width: number;
    height: number;
    bytes: number;
    modifiedAt: string;
}

/** Result of checking GitHub Releases for a newer build. */
export interface UpdateInfo {
    current: string;
    latest: string;
    updateAvailable: boolean;
    releaseUrl: string;
    notes?: string;
    error?: string;
}

/** Payload shape passed to event handlers, matching Wails' `event.data`. */
export interface BackendEvent<T> {
    data: T;
}

/** Invokes a Tauri command and normalizes rejections into `Error` objects. */
async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
    try {
        return await invoke<T>(command, args);
    } catch (error) {
        throw error instanceof Error ? error : new Error(String(error));
    }
}

// --- settings & theme -------------------------------------------------------

export const getSettings = () => call<AppSettings>("get_settings");
export const saveSettings = (settings: AppSettings) => call<void>("save_settings", { settings });
export const getTheme = () => call<"light" | "dark">("get_theme");
export const getSaveDir = () => call<string>("get_save_dir");
export const pickSaveDir = () => call<string | null>("pick_save_dir");

// --- window ----------------------------------------------------------------

export const hideWindow = () => call<void>("hide_main_window");
export const quitApp = () => call<void>("quit_app");
/** Starts an eased window drag; resolves once the window settles after release. */
export const beginWindowDrag = () => call<void>("begin_window_drag");

// --- capture & clipboard ---------------------------------------------------

/**
 * Latest capture as a binary RGBA frame: 8-byte little-endian width/height
 * header followed by `width * height * 4` RGBA bytes, or empty when nothing
 * has been captured yet. Raw bytes arrive as an `ArrayBuffer` (no JSON/base64).
 */
export const getLastCaptureRaw = () => call<ArrayBuffer>("get_last_capture_raw");
export const extractRegion = (x: number, y: number, w: number, h: number) =>
    call<void>("extract_region", { x, y, w, h });
export const extractRegionToFile = (x: number, y: number, w: number, h: number) =>
    call<string>("extract_region_to_file", { x, y, w, h });
export const copyAnnotatedPNG = (data: string) => call<void>("copy_annotated_png", { data });
export const saveAnnotatedPNG = (data: string) => call<string>("save_annotated_png", { data });
export const closeOverlay = () => call<void>("close_overlay");

// --- history ---------------------------------------------------------------

export const listHistory = () => call<HistoryItem[]>("list_history");
export const readHistoryThumb = (path: string) => call<string>("read_history_thumb", { path });
export const readHistoryImage = (path: string) => call<string>("read_history_image", { path });
export const reCopyHistoryImage = (path: string) => call<void>("re_copy_history_image", { path });
export const deleteHistoryImage = (path: string) => call<void>("delete_history_image", { path });

// --- updates ---------------------------------------------------------------

export const getVersion = () => call<string>("get_version");
export const checkForUpdate = () => call<UpdateInfo>("check_for_update");
export const downloadUpdate = () => call<void>("download_update");
export const installUpdate = () => call<void>("install_update");

// --- events ----------------------------------------------------------------

/**
 * Subscribes to a backend event and returns a synchronous unsubscribe function.
 *
 * Tauri's `listen` resolves asynchronously, so late subscriptions are disposed
 * immediately if the caller unsubscribed first.
 */
export function onEvent<T>(event: string, handler: (event: BackendEvent<T>) => void): () => void {
    let disposed = false;
    let unlisten: UnlistenFn | undefined;

    void listen<T>(event, (payload) => {
        if (!disposed) handler({ data: payload.payload });
    })
        .then((fn) => {
            if (disposed) fn();
            else unlisten = fn;
        })
        .catch((error) => console.error(`Failed to listen to ${event}:`, error));

    return () => {
        disposed = true;
        unlisten?.();
        unlisten = undefined;
    };
}

/** Emits an event to the Rust side. */
export function emitEvent<T>(event: string, data?: T): void {
    void emit(event, data);
}
