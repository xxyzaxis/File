The first release of Foldwick, a fast file manager written in Rust.

**This is a beta.** Keep a backup of important files while you try it.

## Downloads

| File | For |
|---|---|
| `foldwick-win-Setup.exe` | Windows 11 on Intel or AMD |
| `foldwick-win-arm64-Setup.exe` | Windows 11 on ARM (Snapdragon) |
| `...-Portable.zip` | Windows without installing: unzip and run |
| `foldwick-mac.dmg` | macOS 26, Apple silicon and Intel |
| `foldwick-android.apk` | Android 8 and later |
| `.deb` | Debian, Ubuntu, Mint (`amd64` for PCs, `arm64` for ARM) |
| `.rpm` | Fedora and others (`x86_64` or `aarch64`) |
| `.AppImage` | Any other Linux: make it executable and run |

The files are not signed with a paid certificate, so the first start asks for a confirmation:

- **Windows:** More info, then Run anyway.
- **Mac:** open it once, then System Settings, Privacy & Security, Open Anyway.
- **Android:** allow installs from your browser or file app.

Linux needs a graphics card with a Vulkan or OpenGL driver, or Ubuntu 24.04 and its like: without a graphics card, the window stays blank on Ubuntu 22.04.

`SHA256SUMS.txt` lists the checksums.

## What it does

- Tabs, dual panes, and details, grid, list, column and photo views
- Archives that open like folders (ZIP, 7z, RAR, tar, ISO)
- Preview on Space, bulk rename, undo and redo, disk usage
- 49 interface languages

The Android app is new and smaller: browse, search, copy, move, rename, delete, share, and open or make archives (ZIP, 7z, tar.zst; RAR and ISO open too). It is in English for now.

Updates are not automatic yet: get new versions from this page.

Foldwick is based on MIT-licensed code; see `LICENSE`.
