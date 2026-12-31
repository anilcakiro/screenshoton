# Privacy Policy

**Effective date:** December 31, 2026

This Privacy Policy explains how **ScreenshotOn** ("the app", "we", "us") handles information. ScreenshotOn is a Windows desktop screenshot and annotation tool distributed through GitHub Releases and Windows Package Manager (WinGet).

ScreenshotOn is designed to work locally. We do not operate an account system, analytics service, advertising network, or telemetry server.

## 1. Information stored on your device

ScreenshotOn stores the following information locally on your Windows PC:

| Data | Location | Why it is stored |
| --- | --- | --- |
| Application settings | `%APPDATA%\ScreenshotOn\settings.json` | Remembers your hotkeys, after-selection behavior, save folder, language, theme, autostart, overlay preload, and PrintScreen preferences. |
| Screenshot history | `%LOCALAPPDATA%\ScreenshotOn\history\` (fallback: `%TEMP%\screenshoton-history\`) | Keeps PNG copies of captures shown in the in-app history gallery. |
| Saved screenshots | `%USERPROFILE%\Pictures\ScreenshotOn\` by default, or a folder you choose | Stores PNG files you save or auto-save. |
| Update staging files | `%TEMP%\screenshoton-update\` | Temporarily holds a downloaded update, checksum manifest, and signature while installing an update. |
| Windows settings | Registry under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` and `HKCU\Control Panel\Keyboard` | Stores the optional "Start with Windows" entry and the optional PrintScreen takeover preference. |

Screenshots can contain sensitive or personal information visible on your screen. You control where saved files go and what you keep in history. ScreenshotOn does not upload screenshots, history, settings, or any other local files to us or to third parties.

When you copy a screenshot, the image is placed on the Windows clipboard. The clipboard is managed by Windows and other applications you use; ScreenshotOn does not read clipboard history.

## 2. Collection and use of information

We do **not** collect, transmit, sell, rent, or share personal information. Specifically, ScreenshotOn has:

- no user accounts or sign-in;
- no analytics, telemetry, crash reporting, or usage tracking;
- no advertising or third-party tracking SDKs;
- no cloud storage or synchronization;
- no background network communication during capture, annotation, history browsing, or normal app use.

The app uses the camera-like screen capture permissions provided by Windows only to capture the screen region you request.

## 3. Network access and updates

ScreenshotOn accesses the network only when you choose to check for, download, or install an update in **Settings → Updates**. In that case, the app sends HTTPS requests to GitHub (`api.github.com` and `github.com`) to read the latest release information and download the update files.

As with any internet request, GitHub receives standard technical information such as your IP address, request headers, and the time of the request. GitHub processes that information under its own privacy policy: <https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement>.

Downloaded update files are verified on your device before installation using a pinned Ed25519 signature and SHA-256 checksums. No screenshot, setting, or history data is included in update requests.

## 4. Data retention and deletion

Local data remains on your device until you delete it:

- **History:** Delete individual items or use **Delete all** in the History page to permanently remove history PNGs. History is not automatically expired.
- **Saved screenshots:** Delete files from your chosen save folder using File Explorer.
- **Settings:** Change them in the app, or delete `%APPDATA%\ScreenshotOn\settings.json` after closing the app to reset all settings.
- **All local app data:** After uninstalling the app, you can manually remove `%APPDATA%\ScreenshotOn`, `%LOCALAPPDATA%\ScreenshotOn`, and your screenshot save folder. The uninstaller may leave these folders in place so your settings and screenshots are not lost unexpectedly.
- **Update staging files:** Removed automatically after the update completes or fails; you may also delete `%TEMP%\screenshoton-update\` manually when the app is not updating.

Because we do not receive your data, there is no server-side copy for us to delete.

## 5. Security

ScreenshotOn stores its data in your Windows user profile, where it is protected by your Windows account permissions. Update packages are authenticated with a pinned Ed25519 public key and verified against SHA-256 checksums before the executable is replaced. No method of storage or transmission is completely secure; you should protect access to your Windows account and review screenshots before saving or sharing them.

## 6. Your choices and controls

You can:

- disable **Start with Windows** and **Take over the PrintScreen key** at any time in Settings;
- disable **Add copied items to history** or **Auto Save** in Settings;
- choose a different save folder;
- delete history items, saved files, and local app data as described above;
- avoid update network requests by not using the update check/download buttons.

## 7. Children's privacy

ScreenshotOn is a general-purpose desktop utility and is not directed to children. We do not knowingly collect personal information from anyone, including children.

## 8. Changes to this policy

We may update this Privacy Policy to reflect changes to the app or applicable requirements. The revised policy will be posted at this URL with a new effective date. Continued use of the app after an update means you should review the current policy.

## 9. Contact

For privacy questions or requests, open an issue at:

<https://github.com/anilcakiro/screenshoton/issues>
