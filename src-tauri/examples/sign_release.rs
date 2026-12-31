//! Release signing helper for ScreenshotOn's self-updater.
//!
//! The updater pins an Ed25519 public key (`UPDATE_PUBLIC_KEY_HEX` in
//! `src/updater.rs`) and only installs an update whose `SHA256SUMS` manifest
//! carries a valid signature from that key. This example creates the key pair
//! and signs the release manifest with it.
//!
//! Run from `src-tauri`:
//!
//! ```text
//! cargo run --example sign_release -- keygen <private-key-file>
//! cargo run --example sign_release -- sign <private-key-file> <file>...
//! cargo run --example sign_release -- verify <public-key-hex> <folder>
//! ```
//!
//! `keygen` writes a 32-byte Ed25519 private key as hex to `<private-key-file>`
//! (refusing to overwrite an existing file) and prints the matching public key.
//! Keep the private key out of the repository and back it up: releases signed
//! with any other key are rejected by already installed apps.
//!
//! `sign` hashes every given file, writes `SHA256SUMS` (sha256sum format,
//! basenames sorted) next to the first file, signs the exact manifest bytes and
//! writes the lower-case hex signature to `SHA256SUMS.sig` in the same folder.
//!
//! `verify` re-checks a release folder the way the app does before uploading.
//!
//! Release folder for GitHub:
//!
//! ```text
//! ScreenshotOn-Setup.exe
//! ScreenshotOn-Update-windows-amd64.exe
//! SHA256SUMS
//! SHA256SUMS.sig
//! ```
//!
//! Upload all four to the GitHub release. The running app downloads
//! `SHA256SUMS` and `SHA256SUMS.sig` first, verifies the signature with the
//! pinned key, and only then checks the downloaded executable against the
//! signed digest.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::process::ExitCode;

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// Name of the checksum manifest asset.
const MANIFEST_NAME: &str = "SHA256SUMS";
/// Name of the detached signature asset over the manifest bytes.
const SIGNATURE_NAME: &str = "SHA256SUMS.sig";
/// Ed25519 private key / public key length in bytes.
const KEY_LENGTH: usize = 32;
/// Ed25519 signature length in bytes.
const SIGNATURE_LENGTH: usize = 64;

/// Entry point; dispatches to `keygen`, `sign` or `verify`.
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("keygen") => cmd_keygen(&args[1..]),
        Some("sign") => cmd_sign(&args[1..]),
        Some("verify") => cmd_verify(&args[1..]),
        _ => Err(usage()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Command summary printed when the arguments do not match a command.
fn usage() -> String {
    [
        "usage:",
        "  sign_release keygen <private-key-file>",
        "  sign_release sign <private-key-file> <file>...",
        "  sign_release verify <public-key-hex> <folder>",
    ]
    .join("\n")
}

/// Generates a new Ed25519 key pair and writes the private key to `args[0]`.
fn cmd_keygen(args: &[String]) -> Result<(), String> {
    let [key_path] = args else {
        return Err(usage());
    };
    let key_path = Path::new(key_path);
    if let Some(parent) = key_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)
            .map_err(|error| format!("{} oluşturulamadı: {error}", parent.display()))?;
    }

    // Refuse to overwrite: losing or replacing a release key breaks updates
    // for every installed copy, so a second keygen should be deliberate.
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    let mut file = options.open(key_path).map_err(|error| {
        format!(
            "{} oluşturulamadı (zaten varsa üzerine yazılmaz): {error}",
            key_path.display()
        )
    })?;

    let mut seed = [0u8; KEY_LENGTH];
    getrandom::fill(&mut seed).map_err(|error| format!("rastgele anahtar üretilemedi: {error}"))?;
    let signing_key = SigningKey::from_bytes(&seed);
    let public_hex = hex::encode(signing_key.verifying_key().to_bytes());

    writeln!(file, "{}", hex::encode(seed))
        .map_err(|error| format!("{} yazılamadı: {error}", key_path.display()))?;

    println!("private key: {}", key_path.display());
    println!("public key : {public_hex}");
    println!();
    println!("Embed as UPDATE_PUBLIC_KEY_HEX in src/updater.rs if it is not already.");
    println!("Back up the private key separately and never commit it.");
    Ok(())
}

/// Writes `SHA256SUMS` and `SHA256SUMS.sig` for the given files.
fn cmd_sign(args: &[String]) -> Result<(), String> {
    let (key_path, files) = args.split_first().ok_or_else(usage)?;
    if files.is_empty() {
        return Err(usage());
    }
    let signing_key = load_signing_key(Path::new(key_path))?;

    // Hash every file, keyed by its base name (the name GitHub serves it as).
    let mut entries: Vec<(String, String)> = Vec::new();
    for file in files {
        let path = Path::new(file);
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .ok_or_else(|| format!("geçersiz dosya adı: {file}"))?
            .to_string();
        if entries.iter().any(|(existing, _)| existing == &name) {
            return Err(format!("aynı dosya adı iki kez verildi: {name}"));
        }
        entries.push((name, sha256_file(path)?));
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));

    // Build the manifest in `sha256sum` format: "<hex>  <name>\n".
    let mut manifest = String::new();
    for (name, digest) in &entries {
        manifest.push_str(digest);
        manifest.push_str("  ");
        manifest.push_str(name);
        manifest.push('\n');
    }

    // Sign the exact manifest bytes so the signature also covers the digests.
    let signature = signing_key.sign(manifest.as_bytes());

    let out_dir = Path::new(&files[0])
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let manifest_path = out_dir.join(MANIFEST_NAME);
    let signature_path = out_dir.join(SIGNATURE_NAME);
    fs::write(&manifest_path, manifest.as_bytes())
        .map_err(|error| format!("{} yazılamadı: {error}", manifest_path.display()))?;
    fs::write(
        &signature_path,
        format!("{}\n", hex::encode(signature.to_bytes())),
    )
    .map_err(|error| format!("{} yazılamadı: {error}", signature_path.display()))?;

    println!("wrote {}", manifest_path.display());
    println!("wrote {}", signature_path.display());
    println!(
        "public key: {}",
        hex::encode(signing_key.verifying_key().to_bytes())
    );
    Ok(())
}

/// Verifies a release folder's signature and file digests.
fn cmd_verify(args: &[String]) -> Result<(), String> {
    let [public_key_hex, folder] = args else {
        return Err(usage());
    };
    let folder = Path::new(folder);
    let public_key = parse_verifying_key(public_key_hex)?;
    let manifest = fs::read(folder.join(MANIFEST_NAME))
        .map_err(|error| format!("{MANIFEST_NAME} okunamadı: {error}"))?;
    let signature = parse_signature(
        &fs::read(folder.join(SIGNATURE_NAME))
            .map_err(|error| format!("{SIGNATURE_NAME} okunamadı: {error}"))?,
    )?;
    public_key
        .verify_strict(&manifest, &signature)
        .map_err(|_| format!("{MANIFEST_NAME} imzası açık anahtarla eşleşmiyor"))?;

    let text = std::str::from_utf8(&manifest).map_err(|_| "manifest UTF-8 değil".to_string())?;
    let mut checked = 0usize;
    for (index, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let (Some(hash), Some(name)) = (fields.next(), fields.next()) else {
            return Err(format!("manifest satır {}: eksik alan", index + 1));
        };
        let name = name.strip_prefix('*').unwrap_or(name);
        let name = name.strip_prefix("./").unwrap_or(name);
        let actual = sha256_file(&folder.join(name))?;
        let expected =
            hex::decode(hash).map_err(|error| format!("{name}: geçersiz checksum: {error}"))?;
        let actual_bytes = hex::decode(&actual).map_err(|error| error.to_string())?;
        if expected.len() != KEY_LENGTH || !bool::from(expected.ct_eq(&actual_bytes)) {
            return Err(format!("{name}: SHA256 uyuşmuyor"));
        }
        println!("ok  {name}  {actual}");
        checked += 1;
    }
    if checked == 0 {
        return Err("manifest boş".to_string());
    }
    println!("{checked} dosya doğrulandı");
    Ok(())
}

/// Reads a hex-encoded 32-byte Ed25519 private key from `path`.
fn load_signing_key(path: &Path) -> Result<SigningKey, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("{} okunamadı: {error}", path.display()))?;
    let bytes = hex::decode(text.trim())
        .map_err(|error| format!("{} geçerli hex değil: {error}", path.display()))?;
    let seed: [u8; KEY_LENGTH] = bytes
        .try_into()
        .map_err(|_| format!("{} 32 baytlık Ed25519 anahtarı değil", path.display()))?;
    Ok(SigningKey::from_bytes(&seed))
}

/// Parses a hex-encoded 32-byte Ed25519 public key.
fn parse_verifying_key(public_key_hex: &str) -> Result<VerifyingKey, String> {
    let bytes: [u8; KEY_LENGTH] = hex::decode(public_key_hex.trim())
        .map_err(|error| format!("açık anahtar hex değil: {error}"))?
        .try_into()
        .map_err(|_| "açık anahtar 32 bayt olmalı".to_string())?;
    VerifyingKey::from_bytes(&bytes).map_err(|error| format!("açık anahtar okunamadı: {error}"))
}

/// Parses a signature written as hex text or raw 64 bytes.
fn parse_signature(bytes: &[u8]) -> Result<Signature, String> {
    let signature_bytes: [u8; SIGNATURE_LENGTH] = match hex::decode(trim_ascii(bytes)) {
        Ok(decoded) if decoded.len() == SIGNATURE_LENGTH => decoded
            .try_into()
            .map_err(|_| "imza 64 bayt olmalı".to_string())?,
        _ if bytes.len() == SIGNATURE_LENGTH => bytes
            .try_into()
            .map_err(|_| "imza 64 bayt olmalı".to_string())?,
        _ => return Err("imza geçersiz (64 baytlık Ed25519 imzası bekleniyor)".to_string()),
    };
    Ok(Signature::from_bytes(&signature_bytes))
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

/// Computes the lower-case hex SHA-256 of a file.
fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file =
        fs::File::open(path).map_err(|error| format!("{} açılamadı: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("{} okunamadı: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}
