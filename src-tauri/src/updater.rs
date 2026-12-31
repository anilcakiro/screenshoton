//! Self-updater: checks GitHub Releases, verifies the signed `SHA256SUMS`
//! manifest and the update executable, then restarts through a detached helper
//! that swaps the binaries.
//!
//! The trust root is the Ed25519 public key in [`UPDATE_PUBLIC_KEY_HEX`]. An
//! update is only offered when the release carries the update executable, a
//! `SHA256SUMS` manifest and a detached `SHA256SUMS.sig` signature over the
//! exact manifest bytes. Verification fails closed: missing sidecars, a bad
//! signature, a missing manifest entry or a SHA-256 mismatch abort the update
//! and delete the downloaded file. The same check runs again in
//! [`install_update`] and inside the detached helper before any swap, so a
//! tampered staging folder or a spoofed helper environment cannot install a
//! binary that the release key did not sign.
//!
//! The app runs the helper by relaunching its own executable with
//! [`APPLY_UPDATE_FLAG`] and the `SCREENSHOTON_UPDATE_SOURCE`, `..._TARGET` and
//! `..._PID` environment variables. [`crate::run`] checks for this flag before
//! anything else starts, so the helper never opens a window or a dev server.
//!
//! Release contract: the latest GitHub release must carry
//! `ScreenshotOn-Update-windows-amd64.exe` (or an `.exe` with `Update-windows`
//! in its name), `SHA256SUMS` and `SHA256SUMS.sig`. Sign the manifest with
//! `cargo run --example sign_release`; see that file for the release steps.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use ed25519_dalek::{Signature, VerifyingKey};
use reqwest::blocking::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tauri::Emitter;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_ACCESS_RIGHTS};

use crate::error::AppError;
use crate::models::UpdateInfo;
use crate::state::{lock, AppState};

/// Version reported by `get_version` and compared against GitHub releases.
///
/// Filled in by `build.rs` from `version` in `tauri.conf.json`, the single
/// source of truth for the release version (the crate version stays `0.1.0`
/// as required by the Ruststudio template).
pub const APP_VERSION: &str = env!("SCREENSHOTON_VERSION");
/// GitHub repository (`owner/name`) that publishes the releases.
pub const UPDATE_REPO: &str = "anilcakiro/screenshoton";
/// Latest-release API endpoint.
const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/anilcakiro/screenshoton/releases/latest";
/// Preferred update asset name.
const UPDATE_ASSET_NAME: &str = "ScreenshotOn-Update-windows-amd64.exe";
/// Checksum manifest asset name.
const CHECKSUM_ASSET_NAME: &str = "SHA256SUMS";
/// Detached Ed25519 signature asset name over the exact manifest bytes.
const SIGNATURE_ASSET_NAME: &str = "SHA256SUMS.sig";
/// Ed25519 public key (hex) that signs every release manifest.
///
/// The matching private key lives outside the repository and is only used by
/// `examples/sign_release.rs`. Losing or replacing it means installed copies
/// will reject releases signed with any other key.
pub const UPDATE_PUBLIC_KEY_HEX: &str =
    "31de78160c7f4d4e853cc4ea6f5a0c683d6e6f938ffcd66f6d03207c053d9fec";
/// Sub-folder of the system temp directory used for staged downloads.
const STAGING_DIR_NAME: &str = "screenshoton-update";
/// Largest accepted sidecar download (manifest or signature), in bytes.
const SIDECAR_LIMIT: u64 = 1024 * 1024;
/// Event carrying download progress as an integer percentage (`0..=100`).
pub const PROGRESS_EVENT: &str = "update:progress";
/// Command-line flag that puts the process into update-helper mode.
pub const APPLY_UPDATE_FLAG: &str = "--apply-update";
/// Environment variable: downloaded update executable.
pub const ENV_SOURCE: &str = "SCREENSHOTON_UPDATE_SOURCE";
/// Environment variable: executable to replace.
pub const ENV_TARGET: &str = "SCREENSHOTON_UPDATE_TARGET";
/// Environment variable: PID of the parent process that must exit first.
pub const ENV_PID: &str = "SCREENSHOTON_UPDATE_PID";

/// Windows `DETACHED_PROCESS` creation flag.
const DETACHED_PROCESS: u32 = 0x0000_0008;
/// Windows `CREATE_NO_WINDOW` creation flag.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Windows `CREATE_NEW_PROCESS_GROUP` creation flag.
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
/// Windows `CREATE_BREAKAWAY_FROM_JOB` creation flag.
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
/// `SYNCHRONIZE` access right used when waiting for the parent process.
const SYNCHRONIZE_ACCESS: u32 = 0x0010_0000;
/// How long the helper waits for the parent process to exit.
const PARENT_WAIT_MS: u32 = 30_000;

/// A release returned by the GitHub "latest release" endpoint.
#[derive(Debug, Deserialize)]
struct GithubRelease {
    /// Tag name, e.g. `v1.0.5`.
    tag_name: String,
    /// Release page URL.
    #[serde(default)]
    html_url: String,
    /// Release notes; `null` when left empty on GitHub.
    #[serde(default)]
    body: Option<String>,
    /// Attached release assets.
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

/// One asset attached to a GitHub release.
#[derive(Debug, Clone, Deserialize)]
struct GithubAsset {
    /// File name shown on the release page.
    name: String,
    /// Direct download URL.
    browser_download_url: String,
}

/// Release details remembered from `check_for_update` for `download_update`.
#[derive(Debug, Clone)]
pub struct PendingRelease {
    /// Chosen update asset's name (used to find its checksum line).
    pub asset_name: Option<String>,
    /// Chosen update asset's download URL.
    pub asset_url: Option<String>,
    /// `SHA256SUMS` manifest download URL.
    pub checksum_url: Option<String>,
    /// `SHA256SUMS.sig` detached signature download URL.
    pub signature_url: Option<String>,
}

/// Updater bookkeeping stored in [`AppState`].
#[derive(Default)]
pub struct UpdaterState {
    /// Release found by the last successful `check_for_update`.
    pub pending: Option<PendingRelease>,
    /// Downloaded and verified update executable ready for `install_update`.
    pub staged_path: Option<PathBuf>,
    /// Lower-case hex SHA-256 from the signed manifest for the staged file.
    pub staged_sha256: Option<String>,
}

/// Result of checking for updates; never fails, errors are reported in [`UpdateInfo::error`].
///
/// A newer release is only reported as available when it ships the update
/// executable, `SHA256SUMS` and `SHA256SUMS.sig`; an incomplete (or unsigned)
/// release is reported as an error instead of being offered for download.
pub fn check_for_update(state: &AppState) -> UpdateInfo {
    let mut info = UpdateInfo {
        current: APP_VERSION.into(),
        ..Default::default()
    };

    let result = fetch_latest_release().and_then(|release| {
        let latest = release
            .tag_name
            .trim()
            .trim_start_matches(['v', 'V'])
            .to_string();
        if !is_newer_version(&latest, APP_VERSION) {
            return Ok(None);
        }

        // Fail closed: every asset needed to verify and install the update
        // must be present. Missing sidecars are never treated as "skip
        // verification".
        let asset = select_update_asset(&release.assets).ok_or_else(|| {
            format!("{latest} sürümünde güncelleme dosyası bulunamadı ({UPDATE_ASSET_NAME})")
        })?;
        let checksum = find_asset(&release.assets, CHECKSUM_ASSET_NAME).ok_or_else(|| {
            format!("{latest} sürümünde {CHECKSUM_ASSET_NAME} yok; güncelleme doğrulanamaz")
        })?;
        let signature = find_asset(&release.assets, SIGNATURE_ASSET_NAME).ok_or_else(|| {
            format!("{latest} sürümünde {SIGNATURE_ASSET_NAME} yok; güncelleme doğrulanamaz")
        })?;
        for candidate in [asset, checksum, signature] {
            if !candidate.browser_download_url.starts_with("https://") {
                return Err(format!(
                    "{} için güvenli olmayan indirme adresi",
                    candidate.name
                ));
            }
        }

        let release_url = if release.html_url.is_empty() {
            format!("https://github.com/{UPDATE_REPO}/releases")
        } else {
            release.html_url.clone()
        };
        let notes = release.body.unwrap_or_default();
        let pending = PendingRelease {
            asset_name: Some(asset.name.clone()),
            asset_url: Some(asset.browser_download_url.clone()),
            checksum_url: Some(checksum.browser_download_url.clone()),
            signature_url: Some(signature.browser_download_url.clone()),
        };
        Ok(Some((latest, release_url, notes, pending)))
    });

    match result {
        Ok(Some((latest, release_url, notes, pending))) => {
            info.latest = latest;
            info.update_available = true;
            info.release_url = release_url;
            info.notes = notes;
            let mut updater = lock(&state.updater);
            updater.pending = Some(pending);
            updater.staged_path = None;
            updater.staged_sha256 = None;
        }
        Ok(None) => {
            // Up to date: mirror the Wails updater returning a nil release.
            let mut updater = lock(&state.updater);
            updater.pending = None;
            updater.staged_path = None;
            updater.staged_sha256 = None;
        }
        Err(error) => {
            info.error = error;
            let mut updater = lock(&state.updater);
            updater.pending = None;
            updater.staged_path = None;
            updater.staged_sha256 = None;
        }
    }
    info
}

/// Downloads the update found by [`check_for_update`], authenticates the signed
/// `SHA256SUMS` manifest, verifies the executable against it while streaming
/// the download (progress is reported through [`PROGRESS_EVENT`]) and stages
/// the verified executable for [`install_update`].
///
/// Fails closed: a missing manifest or signature, an invalid signature, a
/// missing manifest entry or a SHA-256 mismatch aborts the update and deletes
/// the downloaded file.
pub fn download_update(state: &AppState) -> Result<(), AppError> {
    let pending = {
        let mut updater = lock(&state.updater);
        // A new download invalidates anything staged by an earlier attempt.
        updater.staged_path = None;
        updater.staged_sha256 = None;
        updater.pending.clone()
    };
    let Some(pending) = pending else {
        return Err(AppError::msg("güncelleme bulunamadı"));
    };
    let (Some(asset_name), Some(asset_url), Some(checksum_url), Some(signature_url)) = (
        pending.asset_name,
        pending.asset_url,
        pending.checksum_url,
        pending.signature_url,
    ) else {
        return Err(AppError::msg(
            "güncelleme doğrulanamıyor: SHA256SUMS veya SHA256SUMS.sig eksik",
        ));
    };
    let file_name = Path::new(&asset_name)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| AppError::msg("geçersiz güncelleme dosyası adı"))?
        .to_string();

    // Start from an empty staging folder so no file left behind by an earlier
    // attempt can take part in the install.
    let dir = staging_dir();
    if dir.exists() {
        fs::remove_dir_all(&dir)
            .map_err(|error| AppError::msg(format!("güncelleme klasörü temizlenemedi: {error}")))?;
    }
    fs::create_dir_all(&dir)
        .map_err(|error| AppError::msg(format!("güncelleme klasörü oluşturulamadı: {error}")))?;
    let destination = dir.join(&file_name);

    let client = http_client().map_err(AppError::msg)?;

    // 1. Fetch the manifest and its detached signature, and authenticate the
    // manifest with the pinned key before trusting any digest in it.
    let manifest = fetch_bytes(&client, &checksum_url, SIDECAR_LIMIT).map_err(AppError::msg)?;
    let signature = fetch_bytes(&client, &signature_url, SIDECAR_LIMIT).map_err(AppError::msg)?;
    verify_manifest_signature(&manifest, &signature, UPDATE_PUBLIC_KEY_HEX)
        .map_err(|error| AppError::msg(format!("güncelleme imzası doğrulanamadı: {error}")))?;
    let manifest_text = std::str::from_utf8(&manifest)
        .map_err(|_| AppError::msg("SHA256SUMS geçerli UTF-8 değil"))?;
    let expected = parse_checksum(manifest_text, &file_name)
        .map_err(AppError::msg)?
        .ok_or_else(|| {
            AppError::msg(format!(
                "SHA256SUMS içinde {file_name} için kayıt yok; güncelleme iptal edildi"
            ))
        })?;

    // Keep the authenticated manifest and signature beside the staged binary:
    // `install_update` and the detached helper read them back to verify the
    // executable again right before the swap.
    fs::write(dir.join(CHECKSUM_ASSET_NAME), &manifest)
        .map_err(|error| AppError::msg(format!("{CHECKSUM_ASSET_NAME} yazılamadı: {error}")))?;
    fs::write(dir.join(SIGNATURE_ASSET_NAME), &signature)
        .map_err(|error| AppError::msg(format!("{SIGNATURE_ASSET_NAME} yazılamadı: {error}")))?;

    // 2. Stream the executable to disk while hashing it, so the hashed bytes
    // are exactly the bytes that were written.
    let actual =
        download_to_file(state, &client, &asset_url, &destination).map_err(AppError::msg)?;
    if !digests_match(&actual, &expected) {
        let _ = fs::remove_file(&destination);
        return Err(AppError::msg(format!(
            "güncelleme doğrulanamadı: SHA256 uyuşmuyor (beklenen {expected}, hesaplanan {actual})"
        )));
    }

    let mut updater = lock(&state.updater);
    updater.staged_path = Some(destination);
    updater.staged_sha256 = Some(expected);
    Ok(())
}

/// Starts the detached update helper and exits the application.
///
/// Re-verifies the staged executable against the signed manifest (and the
/// digest recorded during `download_update`) before spawning the helper. Fails
/// when no verified update has been staged or the helper cannot be spawned.
pub fn install_update(state: &AppState) -> Result<(), AppError> {
    let (staged, expected) = {
        let updater = lock(&state.updater);
        (updater.staged_path.clone(), updater.staged_sha256.clone())
    };
    let Some(staged) = staged else {
        return Err(AppError::msg("güncelleme indirilmedi"));
    };
    let Some(expected) = expected else {
        return Err(AppError::msg("güncelleme doğrulanmadı"));
    };
    if !staged.is_file() {
        return Err(AppError::msg("güncelleme dosyası bulunamadı"));
    }

    // The staging folder is an ordinary temp directory: make sure the binary
    // is still the one the signed manifest described before handing it to the
    // helper. On any mismatch the file is removed and the app stays as it is.
    let verified = verify_staged_package(&staged, UPDATE_PUBLIC_KEY_HEX).map_err(|error| {
        let _ = fs::remove_file(&staged);
        AppError::msg(format!("güncelleme doğrulanamadı: {error}"))
    })?;
    if !digests_match(&verified, &expected) {
        let _ = fs::remove_file(&staged);
        return Err(AppError::msg(
            "güncelleme doğrulanamadı: dosya indirilen sürümle eşleşmiyor",
        ));
    }

    let current = std::env::current_exe()?;
    let mut command = Command::new(&current);
    command
        .arg(APPLY_UPDATE_FLAG)
        .env(ENV_SOURCE, &staged)
        .env(ENV_TARGET, &current)
        .env(ENV_PID, std::process::id().to_string());
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(
            DETACHED_PROCESS
                | CREATE_NO_WINDOW
                | CREATE_NEW_PROCESS_GROUP
                | CREATE_BREAKAWAY_FROM_JOB,
        );
    }

    // `CREATE_BREAKAWAY_FROM_JOB` is rejected when the app runs inside a job
    // that forbids breakaway; retry without it so updates still work there.
    let spawn_result = command.spawn().or_else(|first_error| {
        let mut fallback = Command::new(&current);
        fallback
            .arg(APPLY_UPDATE_FLAG)
            .env(ENV_SOURCE, &staged)
            .env(ENV_TARGET, &current)
            .env(ENV_PID, std::process::id().to_string());
        {
            use std::os::windows::process::CommandExt;
            fallback.creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
        }
        fallback.spawn().map_err(|_| first_error)
    });
    spawn_result
        .map_err(|error| AppError::msg(format!("güncelleme yardımcısı başlatılamadı: {error}")))?;

    state.app.exit(0);
    Ok(())
}

/// Entry point for helper mode (`--apply-update`): verifies the staged package,
/// swaps the binaries and relaunches the app, then returns so `main` can exit
/// normally.
///
/// The verification does not trust the caller's environment for anything but
/// file locations: the pinned key and the manifest beside the source file must
/// prove that the binary was signed for release. Exits the process with code 1
/// when the environment is incomplete, verification fails or the swap fails.
pub fn run_apply_update_helper() {
    let source = std::env::var_os(ENV_SOURCE).map(PathBuf::from);
    let target = std::env::var_os(ENV_TARGET).map(PathBuf::from);
    let pid = std::env::var(ENV_PID)
        .ok()
        .and_then(|value| value.parse::<u32>().ok());

    let (Some(source), Some(target), Some(pid)) = (source, target, pid) else {
        eprintln!("güncelleme yardımcısı: SCREENSHOTON_UPDATE_* ortam değişkenleri eksik");
        std::process::exit(1);
    };

    // Refuse to touch the installed app unless the staged file matches the
    // signed manifest stored beside it by `download_update`.
    if let Err(error) = verify_staged_package(&source, UPDATE_PUBLIC_KEY_HEX) {
        eprintln!("güncelleme doğrulanamadı, kurulum iptal edildi: {error}");
        std::process::exit(1);
    }

    if let Err(error) = apply_update(&source, &target, pid) {
        eprintln!("güncelleme uygulanamadı: {error}");
        std::process::exit(1);
    }
}

/// Waits for `pid` to exit, swaps `source` into `target` and relaunches `target`.
///
/// `target` is first renamed to `<target>.old` so the swap can be rolled back if
/// moving the new binary fails.
fn apply_update(source: &Path, target: &Path, parent_pid: u32) -> Result<(), String> {
    wait_for_process(parent_pid, PARENT_WAIT_MS);
    let backup = backup_path(target);

    // A leftover `.old` from an earlier update was the previous helper's own
    // image; it is free to delete now.
    let _ = retry(|| match fs::remove_file(&backup) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    });

    // Windows allows renaming a running executable, which is what lets the
    // helper replace the app it was spawned from.
    retry(|| match fs::rename(target, &backup) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    })
    .map_err(|error| format!("eski sürüm yedeklenemedi: {error}"))?;

    // Move the new binary in; fall back to copy + remove across volumes.
    let installed = retry(|| fs::rename(source, target)).or_else(|_| {
        fs::copy(source, target)
            .map(|_| ())
            .and_then(|_| fs::remove_file(source))
    });
    if let Err(error) = installed {
        // Put the old binary back so the user is not left without the app.
        let _ = fs::remove_file(target);
        let _ = retry(|| fs::rename(&backup, target));
        return Err(format!("yeni sürüm yerleştirilemedi: {error}"));
    }

    // Best effort: the backup is this helper's own image until it exits, so the
    // delete usually fails here and succeeds at the start of the next update.
    let _ = fs::remove_file(&backup);
    let _ = fs::remove_file(source);
    // Drop the authenticated manifest and signature along with the staged file.
    if let Some(dir) = source.parent() {
        let _ = fs::remove_file(dir.join(CHECKSUM_ASSET_NAME));
        let _ = fs::remove_file(dir.join(SIGNATURE_ASSET_NAME));
    }

    // Start the updated app (normal, visible launch) before the helper exits.
    let mut command = Command::new(target);
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    command
        .spawn()
        .map_err(|error| format!("güncellenmiş uygulama başlatılamadı: {error}"))?;
    Ok(())
}

/// Appends `.old` to the target path (`app.exe` → `app.exe.old`).
fn backup_path(target: &Path) -> PathBuf {
    let mut name = target.as_os_str().to_os_string();
    name.push(".old");
    PathBuf::from(name)
}

/// Waits up to `timeout_ms` for `pid` to exit, ignoring lookup failures.
fn wait_for_process(pid: u32, timeout_ms: u32) {
    // SAFETY: the handle returned by OpenProcess is closed before returning.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_ACCESS_RIGHTS(SYNCHRONIZE_ACCESS), false, pid) else {
            return;
        };
        let _ = WaitForSingleObject(process, timeout_ms);
        let _ = CloseHandle(process);
    }
}

/// Retries a file operation a few times because Windows can keep a handle open
/// for a moment after the parent process exits.
fn retry<F>(mut operation: F) -> std::io::Result<()>
where
    F: FnMut() -> std::io::Result<()>,
{
    const ATTEMPTS: u32 = 15;
    let mut last_error = None;
    for attempt in 0..ATTEMPTS {
        match operation() {
            Ok(()) => return Ok(()),
            Err(error) => {
                last_error = Some(error);
                if attempt + 1 < ATTEMPTS {
                    thread::sleep(Duration::from_millis(200));
                }
            }
        }
    }
    Err(last_error.unwrap_or_else(|| std::io::Error::other("işlem başarısız")))
}

/// Builds the blocking HTTP client used for GitHub API and asset requests.
fn http_client() -> Result<Client, String> {
    Client::builder()
        .user_agent("ScreenshotOn")
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|error| format!("HTTP istemcisi oluşturulamadı: {error}"))
}

/// Fetches and parses the latest GitHub release.
fn fetch_latest_release() -> Result<GithubRelease, String> {
    let client = http_client()?;
    let response = client
        .get(LATEST_RELEASE_URL)
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(30))
        .send()
        .map_err(|error| format!("güncelleme kontrol edilemedi: {error}"))?
        .error_for_status()
        .map_err(|error| format!("güncelleme kontrol edilemedi: {error}"))?;
    response
        .json::<GithubRelease>()
        .map_err(|error| format!("güncelleme yanıtı okunamadı: {error}"))
}

/// Picks the update executable: the canonical asset name first, then any
/// `*Update-windows*.exe` fallback.
fn select_update_asset(assets: &[GithubAsset]) -> Option<&GithubAsset> {
    assets
        .iter()
        .find(|asset| asset.name == UPDATE_ASSET_NAME)
        .or_else(|| {
            assets
                .iter()
                .find(|asset| asset.name.contains("Update-windows") && asset.name.ends_with(".exe"))
        })
}

/// Finds a release asset by its exact file name.
fn find_asset<'a>(assets: &'a [GithubAsset], name: &str) -> Option<&'a GithubAsset> {
    assets.iter().find(|asset| asset.name == name)
}

/// Folder where the update executable and its signed manifest are staged.
fn staging_dir() -> PathBuf {
    std::env::temp_dir().join(STAGING_DIR_NAME)
}

/// Downloads a small sidecar (manifest or signature), refusing bodies larger
/// than `limit` bytes so a hostile server cannot exhaust memory.
fn fetch_bytes(client: &Client, url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let response = client
        .get(url)
        .timeout(Duration::from_secs(30))
        .send()
        .map_err(|error| format!("güncelleme dosyası indirilemedi: {error}"))?
        .error_for_status()
        .map_err(|error| format!("güncelleme dosyası indirilemedi: {error}"))?;
    let mut body = Vec::new();
    response
        .take(limit + 1)
        .read_to_end(&mut body)
        .map_err(|error| format!("güncelleme dosyası okunamadı: {error}"))?;
    if body.len() as u64 > limit {
        return Err("güncelleme dosyası beklenenden büyük".into());
    }
    Ok(body)
}

/// Streams `url` into `destination` while hashing the bytes as they are
/// written, emitting integer progress percentages when the server reports a
/// content length.
///
/// Returns the lower-case hex SHA-256 of the written file. A failed download
/// removes the partially written file.
fn download_to_file(
    state: &AppState,
    client: &Client,
    url: &str,
    destination: &Path,
) -> Result<String, String> {
    let result = download_to_file_inner(state, client, url, destination);
    if result.is_err() {
        let _ = fs::remove_file(destination);
    }
    result
}

/// Inner download loop for [`download_to_file`].
fn download_to_file_inner(
    state: &AppState,
    client: &Client,
    url: &str,
    destination: &Path,
) -> Result<String, String> {
    let mut response = client
        .get(url)
        .send()
        .map_err(|error| format!("güncelleme indirilemedi: {error}"))?
        .error_for_status()
        .map_err(|error| format!("güncelleme indirilemedi: {error}"))?;
    let total = response.content_length().filter(|total| *total > 0);
    let mut file = fs::File::create(destination)
        .map_err(|error| format!("güncelleme dosyası oluşturulamadı: {error}"))?;
    let mut hasher = Sha256::new();

    let mut buffer = [0u8; 64 * 1024];
    let mut written: u64 = 0;
    let mut last_percent: i32 = -1;
    loop {
        let read = response
            .read(&mut buffer)
            .map_err(|error| format!("güncelleme indirilemedi: {error}"))?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])
            .map_err(|error| format!("güncelleme diske yazılamadı: {error}"))?;
        // Hash the same bytes that were just written to disk.
        hasher.update(&buffer[..read]);
        written += read as u64;

        // Only emit when the percentage actually changes, like the Wails watcher.
        if let Some(total) = total {
            let percent = ((written.saturating_mul(100)) / total).min(100) as i32;
            if percent != last_percent {
                last_percent = percent;
                let _ = state.app.emit(PROGRESS_EVENT, percent);
            }
        }
    }
    file.flush()
        .map_err(|error| format!("güncelleme diske yazılamadı: {error}"))?;
    Ok(hex::encode(hasher.finalize()))
}

/// Verifies a detached Ed25519 signature over the exact `manifest` bytes.
///
/// `signature` may be the hex text written by `examples/sign_release.rs` (with
/// optional surrounding whitespace) or the raw 64 signature bytes.
/// `public_key_hex` is the pinned 32-byte key in hex.
fn verify_manifest_signature(
    manifest: &[u8],
    signature: &[u8],
    public_key_hex: &str,
) -> Result<(), String> {
    let key_bytes: [u8; 32] = hex::decode(public_key_hex.trim())
        .map_err(|error| format!("sabit açık anahtar geçersiz: {error}"))?
        .try_into()
        .map_err(|_| "sabit açık anahtar 32 bayt olmalı".to_string())?;
    let verifying_key = VerifyingKey::from_bytes(&key_bytes)
        .map_err(|error| format!("sabit açık anahtar okunamadı: {error}"))?;

    // Hex text is the release format; raw 64-byte signatures are accepted too.
    let signature_bytes: [u8; 64] = match hex::decode(trim_ascii(signature)) {
        Ok(decoded) if decoded.len() == 64 => decoded
            .try_into()
            .map_err(|_| "imza 64 bayt olmalı".to_string())?,
        _ if signature.len() == 64 => signature
            .try_into()
            .map_err(|_| "imza 64 bayt olmalı".to_string())?,
        _ => {
            return Err(format!(
                "{SIGNATURE_ASSET_NAME} geçersiz (64 baytlık Ed25519 imzası bekleniyor)"
            ))
        }
    };
    let signature = Signature::from_bytes(&signature_bytes);
    verifying_key
        .verify_strict(manifest, &signature)
        .map_err(|_| "SHA256SUMS imzası bu uygulamanın anahtarıyla eşleşmiyor".to_string())
}

/// Verifies the staged executable against the signed manifest beside it.
///
/// Reads `SHA256SUMS` and `SHA256SUMS.sig` from the executable's own folder,
/// checks the signature with `public_key_hex`, finds the entry for the
/// executable and compares it with a fresh streaming SHA-256 of the file.
/// Returns the authenticated digest on success; every failure is an `Err`.
fn verify_staged_package(source: &Path, public_key_hex: &str) -> Result<String, String> {
    let file_name = source
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "güncelleme dosya adı geçersiz".to_string())?;
    let dir = source
        .parent()
        .ok_or_else(|| "güncelleme klasörü bulunamadı".to_string())?;

    let manifest = read_sidecar(&dir.join(CHECKSUM_ASSET_NAME), SIDECAR_LIMIT)?;
    let signature = read_sidecar(&dir.join(SIGNATURE_ASSET_NAME), SIDECAR_LIMIT)?;
    verify_manifest_signature(&manifest, &signature, public_key_hex)?;

    let manifest_text = std::str::from_utf8(&manifest)
        .map_err(|_| format!("{CHECKSUM_ASSET_NAME} geçerli UTF-8 değil"))?;
    let expected = parse_checksum(manifest_text, file_name)?
        .ok_or_else(|| format!("{CHECKSUM_ASSET_NAME} içinde {file_name} için kayıt yok"))?;
    let actual = sha256_file(source)?;
    if !digests_match(&actual, &expected) {
        return Err(format!(
            "SHA256 uyuşmuyor (beklenen {expected}, hesaplanan {actual})"
        ));
    }
    Ok(expected)
}

/// Reads a sidecar file, rejecting files larger than `limit` bytes.
fn read_sidecar(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let metadata =
        fs::metadata(path).map_err(|error| format!("{} okunamadı: {error}", sidecar_name(path)))?;
    if metadata.len() > limit {
        return Err(format!("{} beklenenden büyük", sidecar_name(path)));
    }
    fs::read(path).map_err(|error| format!("{} okunamadı: {error}", sidecar_name(path)))
}

/// File name of a sidecar path, for error messages that do not reveal the
/// staging folder layout.
fn sidecar_name(path: &Path) -> &str {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("yan dosya")
}

/// Compares two hex SHA-256 digests in constant time.
fn digests_match(left: &str, right: &str) -> bool {
    match (hex::decode(left), hex::decode(right)) {
        (Ok(left), Ok(right)) if left.len() == 32 && right.len() == 32 => {
            bool::from(left.ct_eq(&right))
        }
        _ => false,
    }
}

/// Trims leading and trailing ASCII whitespace from a byte slice.
fn trim_ascii(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|byte| !byte.is_ascii_whitespace())
        .map_or(start, |index| index + 1);
    &bytes[start..end]
}

/// Finds the SHA-256 digest for `asset_name` in a `sha256sum`-style checksum file.
///
/// Lines contain `<hex>  [*]<name>`; `*` (binary marker) and a leading `./` in
/// the name are ignored, as are blank lines and `#` comments. Returns `Ok(None)`
/// when no line mentions the asset, `Err` when the matching line holds invalid hex.
pub fn parse_checksum(text: &str, asset_name: &str) -> Result<Option<String>, String> {
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let Some(hash) = fields.next() else {
            continue;
        };
        let Some(name_field) = fields.next() else {
            continue;
        };
        let name = name_field.strip_prefix('*').unwrap_or(name_field);
        let name = name.strip_prefix("./").unwrap_or(name);
        let basename = name.rsplit(['/', '\\']).next().unwrap_or(name);
        if basename != asset_name {
            continue;
        }
        let bytes = hex::decode(hash).map_err(|error| format!("geçersiz checksum: {error}"))?;
        if bytes.len() != 32 {
            return Err("geçersiz checksum: SHA-256 32 bayt olmalı".into());
        }
        return Ok(Some(hex::encode(bytes)));
    }
    Ok(None)
}

/// Computes the lower-case hex SHA-256 of a file.
fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file =
        fs::File::open(path).map_err(|error| format!("güncelleme dosyası açılamadı: {error}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("güncelleme dosyası okunamadı: {error}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Parses up to three numeric components from a version string, ignoring a
/// leading `v` and any pre-release/build suffix on each component.
fn parse_version(version: &str) -> Option<(u64, u64, u64)> {
    let trimmed = version.trim();
    let trimmed = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let mut parts = trimmed.split('.');
    let mut next = || -> Option<u64> {
        let part = parts.next()?.trim();
        let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            None
        } else {
            digits.parse::<u64>().ok()
        }
    };
    let major = next()?;
    let minor = next().unwrap_or(0);
    let patch = next().unwrap_or(0);
    Some((major, minor, patch))
}

/// Returns `true` when `candidate` is a strictly newer semantic version than `current`.
pub fn is_newer_version(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(candidate), Some(current)) => candidate > current,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use ed25519_dalek::{Signer, SigningKey};

    /// Fixed Ed25519 key used only by these tests.
    fn test_signing_key() -> SigningKey {
        SigningKey::from_bytes(&[7u8; 32])
    }

    /// Hex public key matching [`test_signing_key`].
    fn test_public_hex() -> String {
        hex::encode(test_signing_key().verifying_key().to_bytes())
    }

    /// Creates an empty scratch folder unique to `name` and returns it.
    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "screenshoton-updater-test-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn manifest_signature_accepts_valid_and_rejects_tampering() {
        let signing_key = test_signing_key();
        let public_hex = test_public_hex();
        let manifest = format!("{}  app.exe\n", "a".repeat(64));
        let signature = signing_key.sign(manifest.as_bytes());
        let signature_hex = format!("{}\n", hex::encode(signature.to_bytes()));

        // Hex text (with trailing newline) and raw 64 bytes both verify.
        assert!(verify_manifest_signature(
            manifest.as_bytes(),
            signature_hex.as_bytes(),
            &public_hex
        )
        .is_ok());
        assert!(
            verify_manifest_signature(manifest.as_bytes(), &signature.to_bytes(), &public_hex)
                .is_ok()
        );

        // A changed manifest no longer matches the signature.
        let tampered = format!("{}  app.exe\n", "b".repeat(64));
        assert!(verify_manifest_signature(
            tampered.as_bytes(),
            signature_hex.as_bytes(),
            &public_hex
        )
        .is_err());

        // A different key does not authenticate the manifest.
        let other_key = hex::encode(
            SigningKey::from_bytes(&[9u8; 32])
                .verifying_key()
                .to_bytes(),
        );
        assert!(verify_manifest_signature(
            manifest.as_bytes(),
            signature_hex.as_bytes(),
            &other_key
        )
        .is_err());

        // Malformed signatures are rejected instead of panicking.
        assert!(
            verify_manifest_signature(manifest.as_bytes(), b"not-a-signature", &public_hex)
                .is_err()
        );
        assert!(verify_manifest_signature(manifest.as_bytes(), b"", &public_hex).is_err());
    }

    #[test]
    fn staged_package_verification_fails_closed_on_tampering() {
        let dir = scratch_dir("staged");
        let public_hex = test_public_hex();
        let signing_key = test_signing_key();
        let exe = dir.join("app.exe");
        fs::write(&exe, b"release binary").unwrap();
        let digest = sha256_file(&exe).unwrap();
        let manifest = format!("{digest}  app.exe\n");

        // Broken signature: verification must fail.
        fs::write(dir.join(CHECKSUM_ASSET_NAME), &manifest).unwrap();
        fs::write(dir.join(SIGNATURE_ASSET_NAME), b"bad").unwrap();
        assert!(verify_staged_package(&exe, &public_hex).is_err());

        // Properly signed manifest passes and returns the authenticated digest.
        let signature = signing_key.sign(manifest.as_bytes());
        fs::write(
            dir.join(SIGNATURE_ASSET_NAME),
            format!("{}\n", hex::encode(signature.to_bytes())),
        )
        .unwrap();
        assert_eq!(verify_staged_package(&exe, &public_hex).unwrap(), digest);

        // Modifying the executable after signing is caught.
        fs::write(&exe, b"tampered binary").unwrap();
        assert!(verify_staged_package(&exe, &public_hex).is_err());
        fs::write(&exe, b"release binary").unwrap();
        assert!(verify_staged_package(&exe, &public_hex).is_ok());

        // A signed manifest without an entry for this file fails closed.
        let other_manifest = format!("{}  other.exe\n", "c".repeat(64));
        let other_signature = signing_key.sign(other_manifest.as_bytes());
        fs::write(dir.join(CHECKSUM_ASSET_NAME), &other_manifest).unwrap();
        fs::write(
            dir.join(SIGNATURE_ASSET_NAME),
            hex::encode(other_signature.to_bytes()),
        )
        .unwrap();
        assert!(verify_staged_package(&exe, &public_hex).is_err());

        // Missing sidecars fail closed as well.
        fs::remove_file(dir.join(SIGNATURE_ASSET_NAME)).unwrap();
        assert!(verify_staged_package(&exe, &public_hex).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn digests_match_requires_valid_equal_hex() {
        let digest = "a".repeat(64);
        assert!(digests_match(&digest, &digest.to_uppercase()));
        assert!(!digests_match(&digest, &"b".repeat(64)));
        assert!(!digests_match("abcd", "abcd"));
        assert!(!digests_match("zz", "zz"));
    }

    #[test]
    fn version_comparison_handles_numeric_parts() {
        assert!(is_newer_version("1.0.5", "1.0.4"));
        assert!(is_newer_version("v1.0.10", "1.0.9"));
        assert!(is_newer_version("1.1", "1.0.9"));
        assert!(is_newer_version("2.0.0", "1.99.99"));
        assert!(is_newer_version("1.0.5-beta.1", "1.0.4"));
        assert!(!is_newer_version("1.0.4", "1.0.4"));
        assert!(!is_newer_version("1.0.3", "1.0.4"));
        assert!(!is_newer_version("nightly", "1.0.4"));
        assert!(!is_newer_version("", "1.0.4"));
    }

    #[test]
    fn checksum_parser_finds_entries_in_different_formats() {
        let sums = "\
# comment
543db06b8a7e742adf99908c47b524cafc3fe890328438f26e1329c623b079be  ScreenshotOn-Update-windows-amd64.exe
aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa *./other/app.exe

bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb  SHA256SUMS
";
        let expected = "543db06b8a7e742adf99908c47b524cafc3fe890328438f26e1329c623b079be";
        assert_eq!(
            parse_checksum(sums, "ScreenshotOn-Update-windows-amd64.exe").unwrap(),
            Some(expected.into())
        );
        let other = "a".repeat(64);
        assert_eq!(parse_checksum(sums, "app.exe").unwrap(), Some(other));
        // A missing entry is reported as `None`; callers treat that as failure.
        assert_eq!(parse_checksum(sums, "missing.exe").unwrap(), None);
        // Invalid hex on the matching line is an error.
        assert!(parse_checksum("zzzz  app.exe", "app.exe").is_err());
        // Wrong digest length is rejected.
        assert!(parse_checksum("abcd  app.exe", "app.exe").is_err());
    }

    #[test]
    fn update_asset_prefers_the_canonical_name() {
        let asset = |name: &str| GithubAsset {
            name: name.into(),
            browser_download_url: format!("https://example.invalid/{name}"),
        };
        let assets = vec![
            asset("ScreenshotOn-Setup.exe"),
            asset("Other-Update-windows-portable.exe"),
        ];
        assert_eq!(
            select_update_asset(&assets).unwrap().name,
            "Other-Update-windows-portable.exe"
        );
        let mut with_canonical = assets.clone();
        with_canonical.push(asset(UPDATE_ASSET_NAME));
        assert_eq!(
            select_update_asset(&with_canonical).unwrap().name,
            UPDATE_ASSET_NAME
        );
        assert!(select_update_asset(&[asset("notes.txt")]).is_none());
    }

    #[test]
    fn backup_path_appends_old_suffix() {
        assert_eq!(
            backup_path(Path::new(r"C:\Apps\ScreenshotOn\app.exe")),
            PathBuf::from(r"C:\Apps\ScreenshotOn\app.exe.old")
        );
    }
}
