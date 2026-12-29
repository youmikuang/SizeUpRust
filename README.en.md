# SizeUpRust

[中文](README.md) | **English**

SizeUpRust is a macOS menu bar window manager written in Rust, a reimplementation of [SizeUp](https://www.irradiatedsoftware.com/sizeup/). With global shortcuts or the menu bar icon, you can instantly move the current window to the left half, right half, or a quarter of the screen, make it full screen, center it, or send it to an adjacent display or desktop Space.

The app shows a single icon in the menu bar and never takes up a slot in the Dock.

## Features

- **Window layouts**: halves (left, right, up, down), quarters (four corners), full screen, center, and restore to the position before it was moved.
- **Repeated-key cycling**: pressing the same direction key repeatedly cycles the window between 1/2, 1/3, and 2/3 of the width or height.
- **Multiple displays and Spaces**: send a window to the previous or next display, or move it to an adjacent desktop Space.
- **Global shortcuts**: every action has a customizable shortcut, and all shortcuts can be disabled at once; when disabled, the menu bar icon turns gray.
- **Preferences**: General, Shortcuts, Margins, Partitions, and Advanced tabs — every change takes effect immediately.
- **Chinese and English UI**: follow the system language, or pin the interface to English or Simplified Chinese.
- **Action overlay**: a brief highlight appears at the target position when an action runs.
- **Automatic update checks and launch at login.**

## Installation

### Download

Download the DMG from the [Releases](https://github.com/youmikuang/SizeUpRust/releases) page and drag `SizeUpRust.app` to your Applications folder.

- `SizeUpRust-arm64.dmg` / `SizeUpRust-intel.dmg`: standard build (Apple Silicon / Intel)

### Homebrew

A Cask is included in the repository:

```bash
brew install --cask ./Casks/sizeup-rust.rb
```

Releases support both Apple Silicon and Intel Macs and require macOS 12 or later.

### Build from source

You need the Rust toolchain and Xcode Command Line Tools.

```bash
git clone https://github.com/youmikuang/SizeUpRust.git
cd SizeUpRust
./build_app.sh            # build to target/SizeUpRust.app
./build_app.sh --install  # build and install to /Applications
./build_app.sh --open     # build and launch
```

The app icon is generated from code at compile time and does not depend on external image files.

## First launch

SizeUpRust needs Accessibility access to move windows. After launching it for the first time, open System Settings → Privacy & Security → Accessibility and enable SizeUpRust.

When building from source, it is recommended to create a local code-signing certificate first so you don't have to re-grant permission after every rebuild:

1. Open Keychain Access and choose Certificate Assistant → Create a Certificate. Name it `SizeUp Rust Signing` and set the type to Code Signing.
2. In the keychain, set the certificate's Code Signing trust to Always Trust.
3. Run the build script again; it will pick up this certificate automatically.

You can also run the script that generates the certificate, imports it into your keychain, and exports a `.p12` for CI in one step:

```bash
./scripts/setup_signing_cert.sh
```

Release builds (produced by GitHub Actions) use the same certificate name `SizeUp Rust Signing` and the same Bundle ID, so Accessibility permission is preserved when updating the release build or switching between a local test build and the release build. CI requires the repository Secrets `MACOS_SIGNING_CERT_BASE64` (the certificate exported from the keychain as `.p12`, then base64-encoded) and `MACOS_SIGNING_CERT_PASSWORD`; when they are not configured, the build falls back to ad-hoc signing. `MACOS_SIGN_IDENTITY` may also be set if needed.

If the permission state gets stuck, reset it and grant access again:

```bash
tccutil reset Accessibility com.sizeup-rust.app
```

## Default shortcuts

| Action | Shortcut |
| --- | --- |
| Left / Right / Up / Down half | `Ctrl+Alt+Cmd+←` / `→` / `↑` / `↓` |
| Upper-left / Upper-right / Lower-right / Lower-left | `Shift+Ctrl+Alt+←` / `↑` / `→` / `↓` |
| Full screen | `Ctrl+Alt+Cmd+M` |
| Center | `Ctrl+Alt+Cmd+C` |
| Restore | `Ctrl+Alt+Cmd+/` |
| Previous / Next display | `Ctrl+Alt+←` / `Ctrl+Alt+→` |
| Previous / Next Space | `Ctrl+Cmd+←` / `Ctrl+Cmd+→` |

All shortcuts can be changed on the Shortcuts tab in Preferences, and actions you don't need can be hidden from the menu. Checking "Disable shortcuts" in the menu bar icon temporarily disables all shortcuts while keeping the menu usable.

### Known limitations

- Moving a window to another desktop Space relies on a private macOS API. With System Integrity Protection (SIP) fully enabled (the default), the system may refuse this operation; the window then stays put and other actions are unaffected.
- Some apps refuse to be resized. In that case the window is placed at the target position at its actual size.

## Preferences

| Tab | Contents |
| --- | --- |
| General | Launch at login, open Preferences at launch, show menu bar icon, action overlay, tooltips, automatic update checks, interface language, window size when centered |
| Shortcuts | Master switch for shortcuts, record and change each action's shortcut, hide actions from the menu |
| Margins | Screen edges margins, gap between adjacent windows |
| Partitions | Split position for halves and quarters |
| Advanced | Center even when the window wasn't fully resized, pull the window back if it goes off-screen, account for drawer panels when resizing |

The configuration is stored in `~/.config/sizeup-rust/config.toml` and can also be edited directly.

## Notes

SizeUpRust is an unofficial reimplementation of SizeUp. Its layout and icons are modeled on the original software and it is not affiliated with Irradiated Software. All rights to the original SizeUp belong to its author.

## License

[MIT License](LICENSE)
