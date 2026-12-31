//! Build script: exposes the app version from `tauri.conf.json` to the crate.
//!
//! `tauri.conf.json` is the single source of truth for the application version
//! (used by the Tauri bundle and window metadata). Reading it here and passing
//! the value through `SCREENSHOTON_VERSION` keeps `updater::APP_VERSION` in
//! sync, so a release only needs the version bumped in one file.

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    // Read the version string from tauri.conf.json next to this crate.
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let config_path = manifest_dir.join("tauri.conf.json");
    println!("cargo:rerun-if-changed={}", config_path.display());

    let text = fs::read_to_string(&config_path).expect("read tauri.conf.json");
    let config: serde_json::Value =
        serde_json::from_str(&text).expect("parse tauri.conf.json as JSON");
    let version = config
        .get("version")
        .and_then(|value| value.as_str())
        .expect("tauri.conf.json must contain a string `version`");
    println!("cargo:rustc-env=SCREENSHOTON_VERSION={version}");

    tauri_build::build()
}
