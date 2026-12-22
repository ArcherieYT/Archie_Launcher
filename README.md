# Archie Launcher

A sleek, local-first PC game launcher built with **Rust + Tauri 2** and a clean-room web UI.

## What's included

- **Rust backend (`src-tauri/`)**:
  - Fetches the live catalogue, home shelves and game details from `ankergames.net`.
  - Native device-code sign-in pairing (opens `ankergames.net/link-device` in your browser; no password is entered in the app).
  - Real game downloads via the authorised tunnel URL with parallel ranged connections, streaming directly to disk.
  - **Automatic GitHub releases updates:** every launch briefly checks `ArcherieYT/Archie_Launcher` releases; if a newer version exists you see your current version, the new version, the release notes and an **Update now / Not now** choice. Updates are downloaded, SHA-256 verified and installed silently, then the new version restarts.
  - **7-Zip is a required dependency:** all game archives are extracted with 7-Zip. The installer offers it as a required dependency (always installed even if optional runtimes are skipped), and downloading a game without 7-Zip shows a clear "7-Zip is needed to install …" message instead of failing mid-extraction.
  - **Correct archive selection:** games that publish an "Online Fix" alongside the full game (e.g. BeamNG.drive) always download the full game archive, never the fix.
  - **Robust executable detection:** uses the launcher metadata (preferred executable name) and a deeper scan with fallback scoring, so repacks with unusual layouts/launchers are found.
  - **No automatic library folder.** Before installing or playing any AnkerGames title you pick an existing folder. Games extract straight into `<chosen folder>/<Title>-<id>` with a `.archie-game.json` manifest; temp archives live in `<chosen folder>/.archie/` and are deleted after install.
  - **Filesystem-driven AnkerGames library:** only games whose manifest is inside the currently selected folder are shown/launchable. Change the folder and the library immediately reflects what's actually there.
  - **Steam library detection:** parses `libraryfolders.vdf` and `appmanifest_*.acf` across all Steam libraries, matches titles to the catalogue and launches Steam games with `steam.exe -applaunch <appid>`.
  - Launches games directly and reports detailed failures (missing exe/DLL, access denied, admin required, early exit) as bottom-right toasts.
  - **Custom games:** add any `.exe`, `.bat` or `.cmd` already on your PC. Name and working folder are derived from the executable and a background image is picked from nearby cover/screenshot images when possible; everything can be edited or set manually. Stored in `%APPDATA%\ArchieLauncher\custom-games.json`; removing a custom game only removes it from Archie, never its files.
  - **Per-game settings:** every library card has a settings button to edit the display name and background image (and, for custom games, executable, launch arguments and starting folder). The settings dialog also has **Delete game** (uninstall/remove) and **Remove from view**, which hides the game from the library and future rescans without deleting its files; hidden games can be shown again from **Settings → Library → Hidden games**. Name/background overrides for AnkerGames and Steam games live in `%APPDATA%\ArchieLauncher\overrides.json`, hidden game keys in `%APPDATA%\ArchieLauncher\hidden-games.json`.
  - Running custom games are tracked by executable path, so Stop, running state and playtime work the same as for other games.
  - Persistent settings in `%APPDATA%\ArchieLauncher\config.json`; session in `session.json`; catalogue cache in `catalog.json`.
  - **Low memory & smooth scrolling:** single-instance lock prevents duplicate launchers piling up, and WebView2 stays GPU-accelerated while open so scrolling is smooth. Minimising to the tray suspends WebView2 and lowers its memory target. **Settings → Low performance mode** (off by default) removes backdrop blurs if you prefer the lighter look.
- **Launcher UI (`ui/`)**: Home, Discover, live game details, Library (All / AnkerGames / Steam / Custom filters, favourites sections, per-game settings), Downloads queue, Settings and account/folder modals. Light, dark and system themes, plus an optional Low performance mode toggle that disables backdrop blur effects.
- **Installer**: the release binary doubles as a clean installer when named `ArchieLauncher-Setup.exe` (or run with `--installer`). It follows the launcher's saved theme (default **System**):
  1. If an existing install is found, asks **"Want to remove the old Archie Launcher?"** — choosing yes removes the old launcher files/shortcuts (keeping settings, games and playtime) before continuing.
  2. Welcome page with the optional dependency list — 7-Zip is required and always installed; VC++ x64/x86, DirectX, .NET 4.8, XNA, OpenAL and PhysX are optional.
  3. Installs the launcher to `%LOCALAPPDATA%\Programs\ArchieLauncher`, creates Desktop + Start Menu shortcuts using native Windows shortcuts (no PowerShell helper scripts).
  4. Finishes with a "You're all set" page; games folder selection happens inside the launcher when first installing/playing an AnkerGames title.
- **Settings → Launcher**:
  - **Patch & repair:** checks GitHub for the latest release, verifies the installed executable and shortcuts against it, repairs missing shortcuts, or reinstalls the latest release if anything is missing/stale.
  - **Uninstall:** closes Archie and removes the install folder and shortcuts. Your games, games folder and Steam libraries are never touched. An optional checkbox also deletes `%APPDATA%\ArchieLauncher`.
  - **Silent install/update:** `ArchieLauncher-Setup.exe --silent [--wait-pid <pid>] [--restart]` performs a headless install/update (removes stale launcher files, copies the new build, recreates shortcuts, optionally restarts) for updaters and setup scripts.

## Release / update notes

- Releases live at https://github.com/ArcherieYT/Archie_Launcher/releases with a versioned installer asset named `archielauncher-setup-<version>.exe` (for example `archielauncher-setup-0.2.1.exe`) and a SHA-256 digest.
- The version in `Cargo.toml`, `tauri.conf.json` and the app footer always matches the release tag `v<version>`.
- The repository must be public for the launcher to check releases and download updates without a GitHub login.
- The updater looks for `archielauncher-setup-<latest-version>.exe` (any `archielauncher-setup-*.exe` fallback), and the release v0.2.1 also carries a legacy `ArchieLauncher-Setup.exe` alias so installed v0.2.0 copies can auto-update once.
- `pc-setup` installs the latest `archielauncher-setup-*.exe` release asset automatically.

## Build

```powershell
.\package.ps1
```

That reads the version from `src-tauri\Cargo.toml`, builds the release exe and writes `dist\archielauncher-setup-<version>.exe`.
