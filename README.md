# Archie Launcher

A sleek, local-first PC game launcher built with **Rust + Tauri 2** and a clean-room web UI.

## What's included

- **Rust backend (`src-tauri/`)**:
  - Fetches the live catalogue, home shelves and game details from `ankergames.net`.
  - Native device-code sign-in pairing (opens `ankergames.net/link-device` in your browser; no password is entered in the app).
  - Real game downloads via the authorised tunnel URL with parallel ranged connections, streaming directly to disk.
  - Archive extraction (7-Zip when installed, with pure-Rust ZIP/7z fallback), executable detection and library management.
  - **No automatic library folder.** Before installing or playing any AnkerGames title you pick an existing folder (ideally one excluded from Windows Defender). Games extract straight into `<chosen folder>/<Title>-<id>` with a `.archie-game.json` manifest; temp archives live in `<chosen folder>/.archie/` and are deleted after install.
  - **Filesystem-driven AnkerGames library:** only games whose manifest is inside the currently selected folder are shown/launchable. Change the folder and the library immediately reflects what's actually there.
  - **Steam library detection:** parses `libraryfolders.vdf` and `appmanifest_*.acf` across all Steam libraries, matches titles to the catalogue and launches Steam games with `steam.exe -applaunch <appid>`.
  - Launches AnkerGames executables directly and reports failures (missing exe/DLL, access denied, admin required, early exit) as bottom-right toasts.
  - **Custom games:** add any `.exe`, `.bat` or `.cmd` already on your PC. Name and working folder are derived from the executable and a background image is picked from nearby cover/screenshot images when possible; everything can be edited or set manually. Stored in `%APPDATA%\ArchieLauncher\custom-games.json`; removing a custom game only removes it from Archie, never its files.
  - **Per-game settings:** every library card has a settings button to edit the display name and background image (and, for custom games, executable, launch arguments and starting folder). Name/background overrides for AnkerGames and Steam games live in `%APPDATA%\ArchieLauncher\overrides.json`.
  - Running custom games are tracked by executable path, so Stop, running state and playtime work the same as for other games.
  - Persistent settings in `%APPDATA%\ArchieLauncher\config.json`; session in `session.json`; catalogue cache in `catalog.json`.
- **Launcher UI (`ui/`)**: Home, Discover, live game details, Library (All / AnkerGames / Steam / Custom filters, favourites sections, per-game settings), Downloads queue, Settings and account/folder modals.
- **Installer**: the release binary doubles as a clean installer when renamed to `ArchieLauncher-Setup.exe` (or run with `--installer`). It follows the launcher's saved theme (default **System**, with light and dark variants):
  1. Welcome page with the optional **Install all dependencies** checkbox and summed dependency storage.
  2. Installs the launcher to `%LOCALAPPDATA%\Programs\ArchieLauncher`, creates Desktop + Start Menu shortcuts.
  3. Optionally installs missing runtimes (Visual C++ x64/x86, DirectX June 2010, .NET Framework 4.8, XNA 4.0 Refresh, OpenAL, PhysX) with one UAC prompt.
  4. Finishes with a "You're all set" page; games folder selection happens inside the launcher when first installing/playing an AnkerGames title.
- **Patch & uninstall (Settings → Launcher):**
  - **Patch** re-copies the launcher into `%LOCALAPPDATA%\Programs\ArchieLauncher`, refreshes shortcuts and restarts it. Everything in `%APPDATA%\ArchieLauncher` (`config.json` settings/games folder, `session.json`, `catalog.json`, `playtime.json`, `custom-games.json`, `overrides.json`) is kept, so games, custom entries, playtime and Steam detection are unchanged.
  - **Uninstall** closes Archie and removes the install folder and Desktop/Start Menu shortcuts. Game files and Steam libraries are never touched. An optional checkbox also deletes `%APPDATA%\ArchieLauncher` (settings, sign-in, custom games, playtime); unticked, it stays for a future reinstall.
  - **Silent install:** `ArchieLauncher-Setup.exe --silent` performs a headless install (copies the launcher to `%LOCALAPPDATA%\Programs\ArchieLauncher`, creates shortcuts, exits 0) for setup scripts. It skips optional game runtime downloads; run the Setup UI normally if you also want those.

## Installer portability

- `dist\ArchieLauncher-Setup.exe` is self-contained (~5.8 MB): no GitHub fetch and no external download for the launcher or UI.
- If **Install all dependencies** is ticked and some runtimes are missing, it downloads only those installers from the official Microsoft/NVIDIA/Creative/OpenAL links.
- Requires Microsoft Edge WebView2 Runtime (preinstalled on Windows 11).

## Build

```powershell
cd src-tauri
cargo build --release
Copy-Item target\release\archie-launcher.exe ..\dist\ArchieLauncher-Setup.exe -Force
```
