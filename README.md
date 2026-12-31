<<<<<<< HEAD
https://github.com/user-attachments/assets/786a94a4-5b5e-4c4d-bfc2-7d341b138c13
=======
https://github.com/user-attachments/assets/a8d1773d-b8c8-4ce5-b9aa-d1857ea85ead
>>>>>>> d7b3cd1d4fa2185bb2836c12b4ad5d7798f624d5

# ScreenshotOn

A fast, lightweight screenshot tool for Windows.

Capture any region of your screen with a single global hotkey; copy it to the clipboard or save it as a lossless PNG, and optionally annotate it with drawing tools.

[🇹🇷 Türkçe](README.tr.md) · [Privacy Policy](PRIVACY.md)

![Platform](https://img.shields.io/badge/platform-Windows-0078D4)
![Rust](https://img.shields.io/badge/Rust-000000?logo=rust&logoColor=white)
![Tauri](https://img.shields.io/badge/Tauri-2-FFC131?logo=tauri&logoColor=white)
![React](https://img.shields.io/badge/React-19-61DAFB?logo=react&logoColor=white)
![License](https://img.shields.io/badge/license-MIT-green)

---

## Features

### Capture
- Fast fullscreen capture with Windows Graphics Capture, with a GDI fallback
- Free-form region selection on a fullscreen overlay
- Live dimension indicator and 8-way resizing
- Consistent behavior on high-DPI displays
- Lossless PNG output — no quality loss in preview or export

### Drawing and Annotation
- Five tools: pen, arrow, rectangle, ellipse, and auto-numbered pin
- Seven colors, undo, and clear-all
- Annotations are exported together with the selection to clipboard or file
- Re-open captured images from history in the editor

### History
- Captures are automatically added to history
- Thumbnail grid, date-based grouping, and lightbox preview
- Delete individually or all at once, re-copy from history, or edit an image

### Sharing
- One-click copy to clipboard or save as PNG
- Post-selection behavior can be triggered automatically

### Platform
- Global hotkey (default `PrintScreen`)
- Launch at Windows sign-in and run in the system tray
- Verified in-app updates with signed checksums
- Turkish and English interface with light, dark, and system themes

---

## Configurable Settings

| Setting | Description |
|---|---|
| Global hotkey | Default `PrintScreen` — opens the overlay; all shortcuts are remappable |
| Overlay shortcuts | Customize copy, save, reselect, and cancel keys |
| After selection | Manual, Copy, or Save |
| Add copied items to history | Show clipboard-copied images in the history gallery; when off, only saved files are listed |
| Save folder | Changeable via a local directory picker (default: `Pictures\ScreenshotOn`) |
| Auto Save | Copied images are also written to the save folder |
| Theme | Light, dark, or follow the Windows system theme |
| Language | Turkish or English — auto-detected from the PC locale |
| Start with Windows | Run automatically at sign-in |
| Preload overlay | Silently loads the overlay window into memory ~10s after startup; the first screenshot opens almost instantly.<br>• **Off** (default): the overlay is created on first use and consumes no RAM<br>• **On**: instant open in exchange for additional RAM |
| Take over PrintScreen | Disables the Windows Print Screen shortcut (Snipping Tool) so the key only starts ScreenshotOn (default: on) |

---

## System Requirements

- Windows 10/11 (x64)
- Microsoft Edge WebView2 Runtime (built into Windows 11)

## Installation

1. Download `ScreenshotOn-Setup.exe` from [GitHub Releases](https://github.com/anilcakiro/screenshoton/releases/latest).
2. Run the executable — it installs per-user to `%LOCALAPPDATA%\ScreenshotOn` without admin rights.
3. Press `PrintScreen` to open the overlay, select a region, and copy it.

## Tech Stack

| Layer | Technology |
| --- | --- |
| Backend | Rust, [Tauri 2](https://tauri.app), Windows Graphics Capture, Win32 APIs |
| Frontend | React 19, TypeScript, Tailwind CSS 4 |
| Package | Tauri NSIS installer (per-user, no UAC) |
| Updates | GitHub Releases with Ed25519-signed SHA-256 manifest |

## Getting Started

### Prerequisites

- [Rust](https://rustup.rs) (stable MSVC toolchain)
- [Node.js](https://nodejs.org/) 20.19+ or 22.12+
- Microsoft Edge WebView2 Runtime
- Tauri CLI 2 (run through `npx` below)

### Development

```sh
cd frontend
npm install
cd ../src-tauri
cargo run
```

Debug builds start the Vite dev server automatically on `http://localhost:5173` when it is not already running. The dashboard loads the live frontend from the dev server.

### Production Build

Build the frontend first so its output can be embedded in the executable:

```sh
cd frontend
npm run build
cd ../src-tauri
cargo build --release
```

The executable is written to Cargo's target directory (`target/release/screenshoton.exe` for a standard local build).

### Installer

From the repository root, after building the frontend:

```sh
npx @tauri-apps/cli@2.13.1 build --bundles nsis
```

Produces the per-user NSIS installer under Cargo's `release/bundle/nsis/` directory, installed to `%LOCALAPPDATA%\ScreenshotOn` without admin rights.

## Project Structure

```
├── frontend/                 # React + TypeScript frontend
│   ├── src/
│   │   ├── pages/            # Home, Overlay, Selection, Editor, Settings, KeyboardShortcuts
│   │   ├── stores/           # UI and history state
│   │   ├── i18n/             # tr.json / en.json translations
│   │   └── lib/              # Tauri command bindings
│   └── dist/                 # Production frontend build (embedded in the app)
├── src-tauri/                # Rust backend and Tauri configuration
│   ├── src/                  # Capture, overlay, history, settings, hotkeys, updater
│   ├── examples/             # Release signing / verification helper
│   ├── capabilities/         # Tauri permissions
│   └── tauri.conf.json       # App metadata, version, window configuration
├── PRIVACY.md                # Privacy policy
└── RELEASE.md                # Release and update signing guide
```

## Releases & Updates

Each release provides these assets:

| Asset | Purpose |
| --- | --- |
| `ScreenshotOn-Setup.exe` | NSIS installer — first-time installation |
| `ScreenshotOn-Update-windows-amd64.exe` | Raw binary — used by the in-app updater |
| `SHA256SUMS` | SHA-256 checksums for the release executables |
| `SHA256SUMS.sig` | Ed25519 signature over `SHA256SUMS` |

The in-app updater checks the latest GitHub release and only offers an update when the version is newer and the signed checksum manifest and executable verify against the public key embedded in the app. A release without its signature file is not offered as an update.

The single app version lives in `src-tauri/tauri.conf.json` (`version`). Bump it before tagging a release.

## Privacy

ScreenshotOn keeps screenshots, settings, and history on your PC. It does not include telemetry, analytics, or advertising, and it does not transmit your captures. Network access is limited to GitHub Releases when you check for or install an update. See [PRIVACY.md](PRIVACY.md) for full details.

## License

[MIT](LICENSE) © 2026 anilcakiro
