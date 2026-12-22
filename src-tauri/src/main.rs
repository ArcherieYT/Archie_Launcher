#![windows_subsystem = "windows"]

mod api;
mod config;
mod custom;
mod download;
mod extract;
mod hidden;
mod installer;
mod library;
mod state;
mod updater;
mod winutil;

use config::now_secs;
use serde_json::{json, Value};
use state::AppState;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State};

const CREATE_NO_WINDOW: u32 = 0x08000000;

fn is_installer_mode() -> bool {
    if std::env::args().any(|a| a == "--installer") {
        return true;
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
        .map(|s| s.contains("setup") || s.contains("installer"))
        .unwrap_or(false)
}

fn library_payload(state: &AppState) -> Value {
    let found = library::sync_installed(state);
    let steam_apps = library::steam_apps();
    let custom_games = custom::load_custom_games();
    let (settings_snapshot, configured, ready) = {
        let cfg = state.config.lock().unwrap();
        (cfg.settings.clone(), cfg.library_root_setting(), cfg.library_root_ready())
    };
    let playtimes = library::sync_playtime(state, &found, &steam_apps, &custom_games);
    let mut installed: Vec<Value> = found
        .iter()
        .map(|g| {
            let secs = playtimes.get(&library::anker_key(g.id)).copied();
            library::installed_json(g, secs)
        })
        .collect();
    let mut steam = if settings_snapshot.get("scanSteam").and_then(Value::as_bool).unwrap_or(true) {
        library::steam_apps_json(&steam_apps, &playtimes)
    } else {
        Vec::new()
    };
    custom::apply_overrides(&mut installed, &mut steam);
    let custom_list = custom::custom_games_json(&custom_games, &playtimes);
    let hidden_keys = hidden::load_hidden_set();
    let mut hidden_items: Vec<Value> = Vec::new();
    let (installed, mut hidden_anker) = split_hidden(installed, &hidden_keys, |v| {
        v.get("id").and_then(Value::as_u64).map(|id| format!("a:{id}"))
    });
    let (steam, mut hidden_steam) = split_hidden(steam, &hidden_keys, |v| {
        v.get("steam_app_id")
            .and_then(|x| x.as_str().map(String::from).or_else(|| x.as_u64().map(|n| n.to_string())))
            .filter(|s| !s.is_empty())
            .map(|appid| format!("s:{appid}"))
    });
    let (custom_list, mut hidden_custom) = split_hidden(custom_list, &hidden_keys, |v| {
        v.get("custom_id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(|cid| format!("c:{cid}"))
    });
    hidden_items.append(&mut hidden_anker);
    hidden_items.append(&mut hidden_steam);
    hidden_items.append(&mut hidden_custom);
    json!({
        "anker": installed,
        "steam": steam,
        "custom": custom_list,
        "hidden": hidden_items,
        "library_root": configured.map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
        "library_ready": ready.is_some(),
    })
}

/// Splits library entries into visible and hidden lists, tagging hidden entries with the key
/// needed to restore them later.
fn split_hidden(items: Vec<Value>, hidden: &std::collections::HashSet<String>, key_of: impl Fn(&Value) -> Option<String>) -> (Vec<Value>, Vec<Value>) {
    let mut visible = Vec::new();
    let mut hidden_out = Vec::new();
    for mut item in items {
        let key = key_of(&item);
        let is_hidden = key.as_deref().map(|k| hidden.contains(k)).unwrap_or(false);
        if is_hidden {
            if let (Some(obj), Some(k)) = (item.as_object_mut(), key) {
                obj.insert("hidden_key".to_string(), Value::String(k));
            }
            hidden_out.push(item);
        } else {
            visible.push(item);
        }
    }
    (visible, hidden_out)
}

#[tauri::command]
fn get_running_games(state: State<'_, AppState>) -> Vec<String> {
    let found = library::sync_installed(&state);
    let steam = library::steam_apps();
    let custom = custom::load_custom_games();
    library::sync_playtime(&state, &found, &steam, &custom);
    library::running_keys(&found, &steam, &custom)
}

#[tauri::command]
fn stop_game(state: State<'_, AppState>, game_id: Option<u32>, steam_app_id: Option<String>, custom_id: Option<String>) -> Result<(), String> {
    let pids: Vec<u32> = if let Some(cid) = custom_id.filter(|s| !s.is_empty()) {
        let games = custom::load_custom_games();
        let g = games.into_iter().find(|g| g.custom_id == cid).ok_or_else(|| "That custom game couldn't be found.".to_string())?;
        library::pids_exact(PathBuf::from(&g.executable).as_path())
    } else {
        let root = if let Some(appid) = steam_app_id.filter(|s| !s.is_empty()) {
            library::find_steam_app(&appid)
                .map(|a| a.root)
                .ok_or_else(|| "That Steam game couldn't be found.".to_string())?
        } else {
            let game_id = game_id.ok_or_else(|| "That game couldn't be identified.".to_string())?;
            library::sync_installed(&state)
                .into_iter()
                .find(|g| g.id == game_id)
                .map(|g| PathBuf::from(g.root))
                .ok_or_else(|| "That game isn't installed in the selected games folder.".to_string())?
        };
        library::pids_under(&root)
    };
    if pids.is_empty() {
        return Err("That game isn't running right now.".to_string());
    }
    let killed = library::kill_pids(&pids);
    if killed == 0 {
        return Err("Windows didn't let Archie close the game process.".to_string());
    }
    {
        let mut stopped = state.stopped_pids.lock().unwrap();
        let now = std::time::Instant::now();
        for pid in &pids {
            stopped.push((*pid, now));
        }
    }
    let found = library::sync_installed(&state);
    let steam = library::steam_apps();
    let custom = custom::load_custom_games();
    // Give the processes a moment to exit, then record the session's played time.
    std::thread::sleep(Duration::from_millis(350));
    library::sync_playtime(&state, &found, &steam, &custom);
    Ok(())
}

#[tauri::command]
fn uninstall_game(state: State<'_, AppState>, game_id: Option<u32>, steam_app_id: Option<String>, custom_id: Option<String>) -> Result<String, String> {
    if let Some(cid) = custom_id.filter(|s| !s.is_empty()) {
        if let Some(g) = custom::load_custom_games().into_iter().find(|g| g.custom_id == cid) {
            if !library::pids_exact(PathBuf::from(&g.executable).as_path()).is_empty() {
                return Err("Close the game before removing it from your library.".to_string());
            }
        }
        let title = custom::remove_custom(&cid)?;
        let _ = hidden::unhide_key(&format!("c:{cid}"));
        return Ok(format!("Removed {title} from your library"));
    }
    if let Some(appid) = steam_app_id.filter(|s| !s.is_empty()) {
        library::open_steam_uninstall(&appid)?;
        return Ok("Steam's uninstall dialog was opened".to_string());
    }
    let game_id = game_id.ok_or_else(|| "That game couldn't be identified.".to_string())?;
    let title = library::uninstall_anker(&state, game_id)?;
    let _ = hidden::unhide_key(&format!("a:{game_id}"));
    Ok(format!("Uninstalled {title}"))
}

#[tauri::command]
fn get_bootstrap(state: State<'_, AppState>) -> Value {
    let cfg = state.config.lock().unwrap().clone();
    let session = state.session.lock().unwrap().clone();
    let lib = library_payload(&state);
    json!({
        "mode": if is_installer_mode() { "installer" } else { "launcher" },
        "version": env!("CARGO_PKG_VERSION"),
        "settings": cfg.settings.clone(),
        "installed": lib.get("anker").cloned().unwrap_or_else(|| json!([])),
        "steam": lib.get("steam").cloned().unwrap_or_else(|| json!([])),
        "custom": lib.get("custom").cloned().unwrap_or_else(|| json!([])),
        "hidden": lib.get("hidden").cloned().unwrap_or_else(|| json!([])),
        "library_root": lib.get("library_root").cloned().unwrap_or_else(|| json!("")),
        "library_ready": lib.get("library_ready").cloned().unwrap_or(json!(false)),
        "signed_in": session.is_some(),
        "device_name": session.as_ref().map(|s| s.device_name.clone()).unwrap_or_default(),
        "expires_at": session.as_ref().map(|s| s.expires_at.clone()).unwrap_or_default(),
    })
}

#[tauri::command]
fn get_catalogue() -> Value {
    api::load_cached_catalogue().unwrap_or(Value::Null)
}

#[tauri::command]
async fn sync_catalogue(state: State<'_, AppState>) -> Result<Value, String> {
    api::sync_catalogue(&state).await
}

#[tauri::command]
async fn get_game_detail(state: State<'_, AppState>, id: u32) -> Result<Value, String> {
    api::get_game_detail(&state, id).await
}

#[tauri::command]
fn save_settings(state: State<'_, AppState>, settings: Value) -> Result<(), String> {
    let mut cfg = state.config.lock().unwrap();
    cfg.set_settings(settings);
    cfg.save()
}

#[tauri::command]
fn get_library(state: State<'_, AppState>) -> Value {
    library_payload(&state)
}

#[tauri::command]
fn hide_game(source: String, game_id: Option<u32>, steam_app_id: Option<String>, custom_id: Option<String>) -> Result<(), String> {
    let key = hidden::make_key(&source, game_id, steam_app_id.as_deref(), custom_id.as_deref())?;
    hidden::hide_key(&key)
}

#[tauri::command]
fn unhide_game(key: String) -> Result<(), String> {
    hidden::unhide_key(&key)
}

#[tauri::command]
async fn start_pairing(state: State<'_, AppState>) -> Result<Value, String> {
    let mut v = api::start_pairing(&state).await?;
    let url = v.get("verification_uri_complete").and_then(Value::as_str).unwrap_or_default().to_string();
    let opened = if !url.is_empty() && api::open_browser(&url).is_ok() { true } else { false };
    if let Some(obj) = v.as_object_mut() {
        obj.insert("opened_browser".to_string(), Value::Bool(opened));
    }
    Ok(v)
}

#[tauri::command]
async fn poll_pairing(state: State<'_, AppState>) -> Result<Value, String> {
    api::poll_pairing(&state).await
}

#[tauri::command]
fn sign_out(state: State<'_, AppState>) -> Value {
    *state.session.lock().unwrap() = None;
    api::Session::clear();
    json!({ "signed_in": false })
}

#[tauri::command]
fn open_external(url: String) -> Result<(), String> {
    api::open_browser(&url)
}

#[tauri::command]
async fn pick_folder(default_path: Option<String>) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = rfd::FileDialog::new().set_title("Choose your games folder");
        if let Some(p) = default_path {
            let pb = PathBuf::from(p);
            if pb.is_dir() {
                dialog = dialog.set_directory(pb);
            }
        }
        dialog.pick_folder().map(|p| p.to_string_lossy().to_string())
    })
    .await
    .ok()
    .flatten()
}

fn launch_error_message(err: &std::io::Error) -> String {
    match err.raw_os_error() {
        Some(2) | Some(3) => "The game executable wasn't found. It may have been moved or deleted.".to_string(),
        Some(126) => "A required DLL is missing, so the game couldn't start. Try installing the Visual C++ and DirectX runtimes in Settings.".to_string(),
        Some(193) => "The game executable isn't valid for this PC (wrong architecture).".to_string(),
        Some(740) => "This game requires administrator rights to start.".to_string(),
        Some(5) => "Windows denied access to the game executable.".to_string(),
        _ => format!("Couldn't start the game: {err}"),
    }
}

fn launch_steam_app(appid: &str) -> Result<(), String> {
    if appid.is_empty() || !appid.chars().all(|c| c.is_ascii_digit()) {
        return Err("That Steam game has an invalid app id.".to_string());
    }
    let exe = library::steam_exe_path()
        .ok_or_else(|| "Steam isn't installed or couldn't be found, so this game can't be launched.".to_string())?;
    let mut cmd = Command::new(&exe);
    cmd.args(["-applaunch", appid]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn().map_err(|e| format!("Couldn't ask Steam to launch the game: {e}"))?;
    Ok(())
}

fn consume_stopped(state: &AppState, pid: u32) -> bool {
    let mut list = state.stopped_pids.lock().unwrap();
    list.retain(|(_, t)| t.elapsed() < Duration::from_secs(10));
    if let Some(idx) = list.iter().position(|(p, _)| *p == pid) {
        list.remove(idx);
        true
    } else {
        false
    }
}

fn launch_custom_game_inner(app: &AppHandle, state: &AppState, custom_id: &str) -> Result<(), String> {
    let mut games = custom::load_custom_games();
    let idx = games.iter().position(|g| g.custom_id == custom_id).ok_or_else(|| "That custom game couldn't be found.".to_string())?;
    let game = games[idx].clone();
    let exe = PathBuf::from(&game.executable);
    if !exe.is_file() {
        return Err(format!("The game executable is missing ({}). Open its settings and choose the executable again.", game.executable));
    }
    let cwd = if !game.working_dir.trim().is_empty() && PathBuf::from(&game.working_dir).is_dir() {
        PathBuf::from(&game.working_dir)
    } else {
        exe.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."))
    };
    let args = custom::split_args(&game.args);
    let ext = exe.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let mut cmd = if ext == "bat" || ext == "cmd" {
        let mut c = Command::new("cmd.exe");
        c.arg("/C").arg(&exe).args(&args);
        c
    } else {
        let mut c = Command::new(&exe);
        c.args(&args);
        c
    };
    let mut child = cmd
        .current_dir(&cwd)
        .spawn()
        .map_err(|e| format!("Couldn't launch {}: {}", game.title, launch_error_message(&e)))?;
    games[idx].last_played_at = Some(now_secs());
    let _ = custom::save_custom_games(&games);
    let title = game.title.clone();
    let app_c = app.clone();
    let state_c = state.clone();
    std::thread::spawn(move || {
        let pid = child.id();
        std::thread::sleep(Duration::from_millis(300));
        let start = std::time::Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if !status.success() && !consume_stopped(&state_c, pid) {
                        let code = status.code().map(|c| format!("0x{:08X}", c as u32)).unwrap_or_else(|| "unknown".to_string());
                        let msg = format!("{title} closed immediately (exit code {code}). Check that the game files and required runtimes are installed.");
                        let _ = app_c.emit("launch://failed", json!({ "title": title, "message": msg }));
                    }
                    break;
                }
                Ok(None) => {
                    if start.elapsed() > Duration::from_secs(6) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(250));
                }
                Err(_) => break,
            }
        }
    });
    Ok(())
}

fn play_game_inner(app: &AppHandle, state: &AppState, game_id: Option<u32>, steam_app_id: Option<String>, custom_id: Option<String>) -> Result<(), String> {
    if let Some(cid) = custom_id.filter(|s| !s.is_empty()) {
        return launch_custom_game_inner(app, state, &cid);
    }
    if let Some(appid) = steam_app_id.filter(|s| !s.is_empty()) {
        return launch_steam_app(&appid);
    }
    let game_id = game_id.ok_or_else(|| "That game couldn't be identified.".to_string())?;
    // Only launch Anker games that actually live in the currently pointed games folder.
    if state.config.lock().unwrap().library_root_ready().is_none() {
        return Err("Choose your games folder before playing AnkerGames titles.".to_string());
    }
    let entry = library::sync_installed(state).into_iter().find(|g| g.id == game_id);
    let entry = entry.ok_or_else(|| "That game isn't installed in the selected games folder.".to_string())?;
    let root = PathBuf::from(&entry.root);
    let exe = root.join(&entry.executable);
    if !exe.is_file() {
        return Err(format!("{} can't start because its executable is missing ({}). Reinstall the game to fix it.", entry.title, entry.executable));
    }
    let cwd = exe.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| root.clone());
    let mut child = Command::new(&exe)
        .current_dir(&cwd)
        .spawn()
        .map_err(|e| format!("Couldn't launch {}: {}", entry.title, launch_error_message(&e)))?;
    {
        let played_at = now_secs();
        let mut updated = entry.clone();
        updated.last_played_at = Some(played_at);
        let _ = library::write_manifest(PathBuf::from(&updated.root).as_path(), &updated);
        let mut cfg = state.config.lock().unwrap();
        if let Some(g) = cfg.installed.iter_mut().find(|g| g.id == game_id) {
            g.last_played_at = Some(played_at);
        }
        let _ = cfg.save();
    }
    let title = entry.title.clone();
    let app_c = app.clone();
    let state_c = state.clone();
    std::thread::spawn(move || {
        let pid = child.id();
        std::thread::sleep(Duration::from_millis(300));
        let start = std::time::Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if !status.success() && !consume_stopped(&state_c, pid) {
                        let code = status.code().map(|c| format!("0x{:08X}", c as u32)).unwrap_or_else(|| "unknown".to_string());
                        let msg = format!("{title} closed immediately (exit code {code}). A required runtime or file may be missing — try installing the dependencies.");
                        let _ = app_c.emit("launch://failed", json!({ "game_id": game_id, "title": title, "message": msg }));
                    }
                    break;
                }
                Ok(None) => {
                    if start.elapsed() > Duration::from_secs(6) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(250));
                }
                Err(_) => break,
            }
        }
    });
    Ok(())
}

#[tauri::command]
fn play_game(app: AppHandle, state: State<'_, AppState>, game_id: Option<u32>, steam_app_id: Option<String>, custom_id: Option<String>) -> Result<(), String> {
    play_game_inner(&app, &state, game_id, steam_app_id, custom_id)
}

#[tauri::command]
fn open_folder(state: State<'_, AppState>, game_id: Option<u32>, steam_app_id: Option<String>, custom_id: Option<String>) -> Result<(), String> {
    let root_path: PathBuf = if let Some(cid) = custom_id.filter(|s| !s.is_empty()) {
        let games = custom::load_custom_games();
        let g = games.into_iter().find(|g| g.custom_id == cid).ok_or_else(|| "That custom game couldn't be found.".to_string())?;
        PathBuf::from(&g.executable).parent().map(|p| p.to_path_buf()).unwrap_or_default()
    } else if let Some(appid) = steam_app_id.filter(|s| !s.is_empty()) {
        library::find_steam_app(&appid)
            .map(|a| a.root)
            .ok_or_else(|| "That Steam game folder couldn't be found.".to_string())?
    } else {
        if state.config.lock().unwrap().library_root_ready().is_none() {
            return Err("Choose your games folder first.".to_string());
        }
        let game_id = game_id.ok_or_else(|| "That game couldn't be identified.".to_string())?;
        library::sync_installed(&state)
            .into_iter()
            .find(|g| g.id == game_id)
            .map(|g| PathBuf::from(g.root))
            .ok_or_else(|| "That game isn't installed in the selected games folder.".to_string())?
    };
    if !root_path.is_dir() {
        return Err("The game folder is missing. It may have been moved or deleted.".to_string());
    }
    winutil::open_folder(&root_path).map_err(|e| format!("Could not open the folder: {e}"))?;
    Ok(())
}

#[tauri::command]
async fn start_download(app: AppHandle, state: State<'_, AppState>, game_id: u32) -> Result<String, String> {
    // Reinstalling a previously hidden game should bring it back into the library.
    let _ = hidden::unhide_key(&format!("a:{game_id}"));
    if !extract::is_seven_zip_installed() {
        let title = api::get_game_detail(&state, game_id)
            .await
            .ok()
            .and_then(|d| d.get("title").and_then(Value::as_str).map(String::from))
            .unwrap_or_else(|| "this game".to_string());
        return Err(format!("7-Zip is needed to install {title}. Install 7-Zip (7-zip.org), then try again."));
    }
    download::spawn_download(app, state.inner().clone(), game_id)
}

#[tauri::command]
fn set_download_paused(state: State<'_, AppState>, job_id: String, paused: bool) -> Result<(), String> {
    download::set_paused(&state, &job_id, paused)
}

#[tauri::command]
fn cancel_download(state: State<'_, AppState>, job_id: String) -> Result<(), String> {
    download::cancel(&state, &job_id)
}

#[tauri::command]
async fn pick_executable() -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || {
        rfd::FileDialog::new()
            .set_title("Choose a game executable")
            .add_filter("Programs", &["exe", "bat", "cmd"])
            .pick_file()
            .map(|p| p.to_string_lossy().to_string())
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
async fn pick_image() -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || {
        rfd::FileDialog::new()
            .set_title("Choose a background image")
            .add_filter("Images", &["png", "jpg", "jpeg", "webp", "gif"])
            .pick_file()
            .map(|p| p.to_string_lossy().to_string())
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
fn derive_custom_game_info(executable: String) -> Value {
    custom::derive_info(&executable)
}

#[tauri::command]
fn save_game_settings(payload: Value) -> Result<Value, String> {
    custom::save_game_settings(&payload)
}

#[tauri::command]
async fn installer_dependencies(state: State<'_, AppState>) -> Result<Value, String> {
    Ok(installer::list_dependencies(&state).await)
}

#[tauri::command]
async fn installer_install(app: AppHandle, state: State<'_, AppState>, install_dependencies: bool) -> Result<Value, String> {
    installer::install(&app, &state, install_dependencies).await
}

#[tauri::command]
fn installer_finish(app: AppHandle) -> Result<(), String> {
    installer::finish(&app)
}

#[tauri::command]
fn installer_cancel(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
fn installer_remove_old() -> Result<String, String> {
    installer::remove_old_install()
}

#[tauri::command]
async fn patch_launcher(state: State<'_, AppState>) -> Result<Value, String> {
    updater::check_patch(&state.http).await
}

#[tauri::command]
async fn check_update(state: State<'_, AppState>) -> Result<Value, String> {
    updater::check_update(&state.http).await
}

#[tauri::command]
async fn download_update(app: AppHandle, state: State<'_, AppState>, tag: String) -> Result<Value, String> {
    updater::download_update(&app, &state, tag).await
}

#[tauri::command]
fn apply_update(app: AppHandle, setup_path: String) -> Result<(), String> {
    updater::apply_update(&app, setup_path)
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
fn uninstall_launcher(app: AppHandle, remove_data: Option<bool>) -> Result<(), String> {
    installer::uninstall(&app, remove_data.unwrap_or(false))
}

#[tauri::command]
fn get_app_mode() -> String {
    if is_installer_mode() { "installer".to_string() } else { "launcher".to_string() }
}

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

static WEBVIEW_ACTIVE: AtomicBool = AtomicBool::new(true);
static WEBVIEW_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn apply_webview_active(app: &AppHandle, active: bool) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.with_webview(move |webview| {
            #[cfg(windows)]
            unsafe {
                use webview2_com::Microsoft::Web::WebView2::Win32::{
                    ICoreWebView2_19, ICoreWebView2_3, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
                    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
                };
                use webview2_com::TrySuspendCompletedHandler;
                use windows::core::Interface;
                let controller = webview.controller();
                if active {
                    let _ = controller.SetIsVisible(true);
                    if let Ok(core) = controller.CoreWebView2() {
                        if let Ok(core3) = core.cast::<ICoreWebView2_3>() {
                            let _ = core3.Resume();
                        }
                        if let Ok(core19) = core.cast::<ICoreWebView2_19>() {
                            let _ = core19.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL);
                        }
                    }
                } else {
                    let _ = controller.SetIsVisible(false);
                    if let Ok(core) = controller.CoreWebView2() {
                        if let Ok(core19) = core.cast::<ICoreWebView2_19>() {
                            let _ = core19.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
                        }
                    }
                    std::thread::sleep(Duration::from_millis(90));
                    if let Ok(core) = controller.CoreWebView2() {
                        if let Ok(core3) = core.cast::<ICoreWebView2_3>() {
                            let handler = TrySuspendCompletedHandler::create(Box::new(|_hr, _ok| Ok(())));
                            let _ = core3.TrySuspend(&handler);
                        }
                    }
                }
            }
        });
    }
}

/// Suspends/resumes the WebView2 (hides it, lowers memory target and suspends rendering) when
/// Archie is minimised or hidden in the tray, cutting memory to roughly 32-45 MB.
fn set_webview_active(app: &AppHandle, active: bool) {
    if WEBVIEW_ACTIVE.swap(active, Ordering::SeqCst) == active {
        return;
    }
    let app_c = app.clone();
    std::thread::spawn(move || {
        let _guard = WEBVIEW_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if WEBVIEW_ACTIVE.load(Ordering::SeqCst) != active {
            return;
        }
        apply_webview_active(&app_c, active);
    });
}

/// Restores the hidden/minimised window through Tauri's own APIs, resuming the WebView first so
/// the window doesn't flash white before its content repaints.
fn restore_window(app: &AppHandle) {
    let app_c = app.clone();
    std::thread::spawn(move || {
        let _guard = WEBVIEW_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if !WEBVIEW_ACTIVE.load(Ordering::SeqCst) {
            WEBVIEW_ACTIVE.store(true, Ordering::SeqCst);
            apply_webview_active(&app_c, true);
        }
        if let Some(win) = app_c.get_webview_window("main") {
            let _ = win.show();
            let _ = win.unminimize();
            let _ = win.set_focus();
        }
    });
}

#[tauri::command]
fn show_main_window(app: AppHandle) {
    restore_window(&app);
}

#[tauri::command]
fn boot_finished(app: AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let visible = win.is_visible().unwrap_or(true);
        let minimized = win.is_minimized().unwrap_or(false);
        if !visible || minimized {
            set_webview_active(&app, false);
        }
    }
}

#[tauri::command]
async fn auto_rescan(state: State<'_, AppState>) -> Result<Value, String> {
    let path = config::app_data_dir().join("last_rescan.json");
    let now = now_secs();
    let last = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("at").and_then(Value::as_u64))
        .unwrap_or(0) as i64;
    if last > 0 && now - last < 86_400 {
        return Ok(json!({ "rescanned": false, "last_rescan_at": last }));
    }
    let catalogue = api::sync_catalogue(&state).await?;
    let _ = std::fs::write(&path, json!({ "at": now }).to_string());
    Ok(json!({ "rescanned": true, "last_rescan_at": now, "catalogue": catalogue }))
}

fn main() {
    // Release any handle on the install directory inherited from the parent process (e.g. when
    // the launcher spawns the updater or uninstall helper from its own folder).
    let _ = std::env::set_current_dir(std::env::temp_dir());
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--silent") {
        let wait_pid = arg_value(&args, "--wait-pid").and_then(|s| s.parse::<u32>().ok());
        let restart = args.iter().any(|a| a == "--restart");
        std::process::exit(installer::silent_install(wait_pid, restart));
    }
    if args.iter().any(|a| a == "--uninstall-helper") {
        let parent_pid = arg_value(&args, "--uninstall-helper").and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
        let remove_data = args.iter().any(|a| a == "--remove-data");
        installer::uninstall_helper(parent_pid, remove_data);
        std::process::exit(0);
    }
    installer::cleanup_temp_helpers();
    winutil::configure_webview();

    // One launcher per user: re-launching asks the existing instance to restore its window.
    let mut show_event: isize = 0;
    let _instance_lock = if !is_installer_mode() {
        let (first, handle) = winutil::single_instance_lock("Local\\ArchieLauncherSingleInstance");
        if !first {
            winutil::signal_show_event();
            std::process::exit(0);
        }
        // We are the only launcher: clean up orphaned WebView2 processes left by a previous
        // launcher that was force-closed (otherwise the new window can come up blank).
        let stale = winutil::kill_stale_webview_processes();
        if stale > 0 {
            std::thread::sleep(Duration::from_millis(250));
        }
        show_event = winutil::create_show_event();
        handle
    } else {
        std::ptr::null_mut()
    };

    let state = AppState::new();
    tauri::Builder::default()
        .manage(state)
        .setup(move |app| {
            if is_installer_mode() {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.set_title("Archie Launcher Setup");
                    let _ = win.set_min_size(Some(tauri::LogicalSize::new(900.0, 700.0)));
                    let _ = win.set_size(tauri::LogicalSize::new(940.0, 760.0));
                    let _ = win.set_resizable(false);
                    let _ = win.center();
                    let _ = win.show();
                }
            } else {
                let start_minimized = app.state::<AppState>().config.lock().map(|c| c.setting_bool("startMinimized", false)).unwrap_or(false);
                let show_item = MenuItem::with_id(app, "show", "Open Archie Launcher", true, None::<&str>)?;
                let quit_item = MenuItem::with_id(app, "quit", "Quit Archie Launcher", true, None::<&str>)?;
                let menu = Menu::with_items(app, &[&show_item, &quit_item])?;
                let icon = app.default_window_icon().cloned();
                let mut tray_builder = TrayIconBuilder::new()
                    .menu(&menu)
                    .show_menu_on_left_click(false)
                    .tooltip("Archie Launcher")
                    .on_menu_event(|app, event| match event.id.as_ref() {
                        "show" => restore_window(app),
                        "quit" => app.exit(0),
                        _ => {}
                    })
                    .on_tray_icon_event(|tray, event| {
                        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                            restore_window(tray.app_handle());
                        }
                    });
                if let Some(ic) = icon {
                    tray_builder = tray_builder.icon(ic);
                }
                let _tray = tray_builder.build(app)?;

                if let Some(win) = app.get_webview_window("main") {
                    let win_c = win.clone();
                    let app_c = app.handle().clone();
                    win.on_window_event(move |event| match event {
                        tauri::WindowEvent::CloseRequested { api, .. } => {
                            api.prevent_close();
                            let close_to_tray = app_c
                                .state::<AppState>()
                                .config
                                .lock()
                                .map(|c| c.setting_bool("closeToTray", true))
                                .unwrap_or(true);
                            if close_to_tray {
                                let _ = win_c.hide();
                                set_webview_active(&app_c, false);
                            } else {
                                app_c.exit(0);
                            }
                        }
                        tauri::WindowEvent::Resized(_) => {
                            let minimized = win_c.is_minimized().unwrap_or(false);
                            let visible = win_c.is_visible().unwrap_or(true);
                            if minimized || !visible {
                                set_webview_active(&app_c, false);
                            } else {
                                set_webview_active(&app_c, true);
                            }
                        }
                        tauri::WindowEvent::Focused(true) => {
                            set_webview_active(&app_c, true);
                        }
                        _ => {}
                    });
                    if !start_minimized {
                        let _ = win.show();
                    }
                }
                if show_event != 0 {
                    let app_wait = app.handle().clone();
                    std::thread::spawn(move || loop {
                        winutil::wait_show_event(show_event);
                        restore_window(&app_wait);
                    });
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_bootstrap,
            get_catalogue,
            sync_catalogue,
            get_game_detail,
            save_settings,
            get_library,
            hide_game,
            unhide_game,
            start_pairing,
            poll_pairing,
            sign_out,
            open_external,
            pick_folder,
            play_game,
            stop_game,
            open_folder,
            uninstall_game,
            get_running_games,
            start_download,
            set_download_paused,
            cancel_download,
            pick_executable,
            pick_image,
            derive_custom_game_info,
            save_game_settings,
            installer_dependencies,
            installer_install,
            installer_finish,
            installer_cancel,
            installer_remove_old,
            patch_launcher,
            check_update,
            download_update,
            apply_update,
            quit_app,
            show_main_window,
            boot_finished,
            auto_rescan,
            uninstall_launcher,
            get_app_mode
        ])
        .run(tauri::generate_context!())
        .expect("error while running Archie Launcher");
}
