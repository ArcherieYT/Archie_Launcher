use crate::config::{now_secs, InstalledGame};
use crate::state::AppState;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const MANIFEST: &str = ".archie-game.json";

fn read_manifest(dir: &Path) -> Option<InstalledGame> {
    let text = fs::read_to_string(dir.join(MANIFEST)).ok()?;
    let text = text.trim_start_matches('\u{feff}');
    let mut g: InstalledGame = serde_json::from_str(text).ok()?;
    // The folder may have been moved or pointed to from a new library root; trust the actual location.
    g.root = dir.to_string_lossy().to_string();
    Some(g)
}

pub fn write_manifest(dir: &Path, game: &InstalledGame) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("Could not create the game folder: {e}"))?;
    let text = serde_json::to_string_pretty(game).map_err(|e| e.to_string())?;
    fs::write(dir.join(MANIFEST), text).map_err(|e| format!("Could not write the game manifest: {e}"))
}

/// Only AnkerGames titles that live inside the selected library folder are returned.
pub fn scan_anker_games(root: &Path) -> Vec<InstalledGame> {
    if !root.is_dir() {
        return Vec::new();
    }
    let mut found: Vec<InstalledGame> = Vec::new();
    let mut seen: std::collections::HashSet<u32> = std::collections::HashSet::new();

    // If the user points directly at a single game folder, allow that too.
    if let Some(g) = read_manifest(root) {
        if seen.insert(g.id) {
            found.push(g);
        }
    }

    let mut dirs_to_scan: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            if path.is_dir() {
                dirs_to_scan.push(path);
            }
        }
    }
    // Backwards compatibility with the old <root>/Games/<game> layout, if it still exists.
    let legacy = root.join("Games");
    if legacy.is_dir() {
        if let Ok(entries) = fs::read_dir(&legacy) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    dirs_to_scan.push(path);
                }
            }
        }
    }
    for dir in dirs_to_scan {
        if let Some(g) = read_manifest(&dir) {
            if seen.insert(g.id) {
                found.push(g);
            }
        }
    }
    found.sort_by(|a, b| (b.last_played_at.unwrap_or(0), b.installed_at).cmp(&(a.last_played_at.unwrap_or(0), a.installed_at)));
    found
}

/// Scan the selected folder and keep config.installed in sync (so stale entries from other
/// folders are never shown or launchable).
pub fn sync_installed(state: &AppState) -> Vec<InstalledGame> {
    let (found, changed) = {
        let mut cfg = state.config.lock().unwrap();
        let root = cfg.library_root_ready();
        let found = match root {
            Some(r) => scan_anker_games(&r),
            None => Vec::new(),
        };
        let changed = serde_json::to_string(&cfg.installed).ok() != serde_json::to_string(&found).ok();
        if changed {
            cfg.installed = found.clone();
            let _ = cfg.save();
        }
        (found, changed)
    };
    let _ = changed;
    found
}

fn seconds_to_minutes(secs: u64) -> u64 {
    if secs == 0 { 0 } else { ((secs + 59) / 60).max(1) }
}

pub fn installed_json(g: &InstalledGame, play_seconds: Option<u64>) -> Value {
    let minutes = match play_seconds {
        Some(s) => seconds_to_minutes(s),
        None => g.playtime_minutes,
    };
    json!({
        "id": g.id,
        "title": g.title,
        "slug": g.slug,
        "root": g.root,
        "executable": g.executable,
        "poster": g.poster,
        "cover": g.cover,
        "size_bytes": g.size_bytes,
        "bytes": g.size_bytes,
        "installed_at": g.installed_at,
        "last_played_at": g.last_played_at,
        "playtime_minutes": minutes,
        "source": "archie",
        "file_id": g.file_id,
        "steam_app_id": null,
        "catalog_id": g.id
    })
}

/* ---------------- running processes + real playtime tracking ---------------- */

#[cfg(windows)]
pub fn pids_under(root: &Path) -> Vec<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};

    let mut out = Vec::new();
    let my_pid = std::process::id();
    let root_norm = root.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    if root_norm.is_empty() {
        return out;
    }
    let mut prefix = root_norm.clone();
    prefix.push('\\');
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            return out;
        }
        let mut pe: PROCESSENTRY32W = std::mem::zeroed();
        pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut pe) != 0 {
            loop {
                let pid = pe.th32ProcessID;
                if pid != 0 && pid != my_pid {
                    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                    if !h.is_null() {
                        let mut buf = [0u16; 1024];
                        let mut len = buf.len() as u32;
                        if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0 {
                            let path = String::from_utf16_lossy(&buf[..len as usize]).replace('/', "\\").to_lowercase();
                            if path == root_norm || path.starts_with(&prefix) {
                                out.push(pid);
                            }
                        }
                        CloseHandle(h);
                    }
                }
                if Process32NextW(snap, &mut pe) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    out
}

#[cfg(windows)]
pub fn pids_exact(exe_path: &Path) -> Vec<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};

    let mut out = Vec::new();
    let my_pid = std::process::id();
    let want = exe_path.to_string_lossy().replace('/', "\\").to_lowercase();
    if want.is_empty() {
        return out;
    }
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            return out;
        }
        let mut pe: PROCESSENTRY32W = std::mem::zeroed();
        pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut pe) != 0 {
            loop {
                let pid = pe.th32ProcessID;
                if pid != 0 && pid != my_pid {
                    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                    if !h.is_null() {
                        let mut buf = [0u16; 1024];
                        let mut len = buf.len() as u32;
                        if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0 {
                            let path = String::from_utf16_lossy(&buf[..len as usize]).replace('/', "\\").to_lowercase();
                            if path == want {
                                out.push(pid);
                            }
                        }
                        CloseHandle(h);
                    }
                }
                if Process32NextW(snap, &mut pe) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    out
}

#[cfg(not(windows))]
pub fn pids_exact(_exe_path: &Path) -> Vec<u32> {
    Vec::new()
}

#[cfg(not(windows))]
pub fn pids_under(_root: &Path) -> Vec<u32> {
    Vec::new()
}

#[cfg(windows)]
pub fn kill_pids(pids: &[u32]) -> usize {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};

    if pids.is_empty() {
        return 0;
    }
    // Kill child processes first as well.
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap != INVALID_HANDLE_VALUE && !snap.is_null() {
            let mut pe: PROCESSENTRY32W = std::mem::zeroed();
            pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snap, &mut pe) != 0 {
                loop {
                    if pe.th32ParentProcessID != pe.th32ProcessID {
                        children.entry(pe.th32ParentProcessID).or_default().push(pe.th32ProcessID);
                    }
                    if Process32NextW(snap, &mut pe) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
    }
    let mut targets: Vec<u32> = Vec::new();
    let mut stack: Vec<u32> = pids.to_vec();
    while let Some(pid) = stack.pop() {
        if targets.contains(&pid) {
            continue;
        }
        targets.push(pid);
        if let Some(kids) = children.get(&pid) {
            for k in kids {
                if !targets.contains(k) {
                    stack.push(*k);
                }
            }
        }
    }
    let mut killed = 0;
    let my_pid = std::process::id();
    for pid in targets {
        if pid == 0 || pid == my_pid {
            continue;
        }
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if !h.is_null() {
                if TerminateProcess(h, 1) != 0 {
                    killed += 1;
                }
                CloseHandle(h);
            }
        }
    }
    killed
}

#[cfg(not(windows))]
pub fn kill_pids(_pids: &[u32]) -> usize {
    0
}

/// Terminates exactly the given PIDs without touching child processes (used to close the old
/// launcher while the installer is still sharing its WebView2 browser process).
#[cfg(windows)]
pub fn terminate_pids(pids: &[u32]) -> usize {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    let mut killed = 0;
    let my_pid = std::process::id();
    for pid in pids {
        if *pid == 0 || *pid == my_pid {
            continue;
        }
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, *pid);
            if !h.is_null() {
                if TerminateProcess(h, 1) != 0 {
                    killed += 1;
                }
                CloseHandle(h);
            }
        }
    }
    killed
}

#[cfg(not(windows))]
pub fn terminate_pids(_pids: &[u32]) -> usize {
    0
}

pub fn playtime_path() -> PathBuf {
    crate::config::app_data_dir().join("playtime.json")
}

pub fn load_playtime() -> HashMap<String, u64> {
    fs::read_to_string(playtime_path())
        .ok()
        .and_then(|s| serde_json::from_str::<HashMap<String, u64>>(&s).ok())
        .unwrap_or_default()
}

fn save_playtime(map: &HashMap<String, u64>) {
    if let Ok(text) = serde_json::to_string_pretty(map) {
        let _ = fs::write(playtime_path(), text);
    }
}

pub fn anker_key(id: u32) -> String {
    format!("a:{id}")
}

pub fn steam_key(appid: &str) -> String {
    format!("s:{appid}")
}

pub fn custom_key(custom_id: &str) -> String {
    format!("c:{custom_id}")
}

pub fn forget_playtime(key: &str) {
    let mut map = load_playtime();
    if map.remove(key).is_some() {
        save_playtime(&map);
    }
}

/// Updates tracked play sessions. Running games accumulate time from the moment they are first
/// seen until they stop; finished sessions are persisted to playtime.json.
pub fn sync_playtime(state: &AppState, anker: &[InstalledGame], steam: &[SteamApp], custom: &[crate::custom::CustomGame]) -> HashMap<String, u64> {
    let mut map = load_playtime();
    let mut sessions = state.play_sessions.lock().unwrap();
    let mut running: HashMap<String, bool> = HashMap::new();
    for g in anker {
        running.insert(anker_key(g.id), !pids_under(Path::new(&g.root)).is_empty());
    }
    for a in steam {
        running.insert(steam_key(&a.appid), !pids_under(&a.root).is_empty());
    }
    for c in custom {
        running.insert(custom_key(&c.custom_id), !pids_exact(Path::new(&c.executable)).is_empty());
    }
    // Start tracking newly running games.
    for (key, is_running) in &running {
        if *is_running && !sessions.contains_key(key) {
            sessions.insert(key.clone(), std::time::Instant::now());
        }
    }
    // Stop tracking games that have exited and persist their elapsed time.
    let stopped: Vec<String> = sessions.keys().filter(|k| !*running.get(*k).unwrap_or(&false)).cloned().collect();
    let mut changed = false;
    for key in stopped {
        if let Some(started) = sessions.remove(&key) {
            let secs = started.elapsed().as_secs();
            if secs > 0 {
                *map.entry(key).or_insert(0) += secs;
                changed = true;
            }
        }
    }
    if changed {
        save_playtime(&map);
    }
    // Live view includes the current running sessions.
    let mut live = map.clone();
    for (key, started) in sessions.iter() {
        *live.entry(key.clone()).or_insert(0) += started.elapsed().as_secs();
    }
    live
}

#[cfg(windows)]
fn all_process_paths() -> Vec<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};

    let mut out = Vec::new();
    let my_pid = std::process::id();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            return out;
        }
        let mut pe: PROCESSENTRY32W = std::mem::zeroed();
        pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut pe) != 0 {
            loop {
                let pid = pe.th32ProcessID;
                if pid != 0 && pid != my_pid {
                    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                    if !h.is_null() {
                        let mut buf = [0u16; 1024];
                        let mut len = buf.len() as u32;
                        if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0 {
                            out.push(String::from_utf16_lossy(&buf[..len as usize]).replace('/', "\\").to_lowercase());
                        }
                        CloseHandle(h);
                    }
                }
                if Process32NextW(snap, &mut pe) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    out
}

#[cfg(not(windows))]
fn all_process_paths() -> Vec<String> {
    Vec::new()
}

/// Single process snapshot for every game instead of one full snapshot per installed title.
pub fn running_keys(anker: &[InstalledGame], steam: &[SteamApp], custom: &[crate::custom::CustomGame]) -> Vec<String> {
    let paths = all_process_paths();
    let any_under = |root: &Path| {
        let root_norm = root.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
        if root_norm.is_empty() {
            return false;
        }
        let mut prefix = root_norm.clone();
        prefix.push('\\');
        paths.iter().any(|p| p == &root_norm || p.starts_with(&prefix))
    };
    let mut out = Vec::new();
    for g in anker {
        if any_under(Path::new(&g.root)) {
            out.push(anker_key(g.id));
        }
    }
    for a in steam {
        if any_under(&a.root) {
            out.push(steam_key(&a.appid));
        }
    }
    for c in custom {
        let want = Path::new(&c.executable).to_string_lossy().replace('/', "\\").to_lowercase();
        if !want.is_empty() && paths.iter().any(|p| p == &want) {
            out.push(custom_key(&c.custom_id));
        }
    }
    out
}

pub fn uninstall_anker(state: &AppState, game_id: u32) -> Result<String, String> {
    let games = sync_installed(state);
    let entry = games.into_iter().find(|g| g.id == game_id).ok_or_else(|| "That game isn't installed in the selected games folder.".to_string())?;
    let root = PathBuf::from(&entry.root);
    if !root.join(MANIFEST).is_file() {
        return Err("That folder doesn't look like an Archie Launcher install, so it was left alone.".to_string());
    }
    if let Some(lib_root) = state.config.lock().unwrap().library_root_ready() {
        let lib_c = lib_root.canonicalize().unwrap_or(lib_root);
        let root_c = root.canonicalize().unwrap_or_else(|_| root.clone());
        if !root_c.starts_with(&lib_c) {
            return Err("That game is outside your selected games folder, so it was left alone.".to_string());
        }
    }
    let title = entry.title.clone();
    if let Some(pids) = Some(pids_under(&root)) {
        if !pids.is_empty() {
            kill_pids(&pids);
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
    }
    fs::remove_dir_all(&root).map_err(|e| format!("Could not remove the game files: {e}"))?;
    // Clear tracked playtime for this install as well.
    let mut map = load_playtime();
    if map.remove(&anker_key(game_id)).is_some() {
        save_playtime(&map);
    }
    let _ = sync_installed(state);
    Ok(title)
}

pub fn open_steam_uninstall(appid: &str) -> Result<(), String> {
    if appid.is_empty() || !appid.chars().all(|c| c.is_ascii_digit()) {
        return Err("Invalid Steam app id.".to_string());
    }
    if find_steam_app(appid).is_none() {
        return Err("That Steam game isn't installed in your Steam library.".to_string());
    }
    crate::winutil::open_url(&format!("steam://uninstall/{appid}"))
        .map_err(|e| format!("Could not open Steam's uninstall dialog: {e}"))?;
    Ok(())
}

/* ---------------- Steam library detection ---------------- */

#[derive(Clone, Debug)]
pub struct SteamApp {
    pub appid: String,
    pub title: String,
    pub root: PathBuf,
    pub size_bytes: u64,
    pub installed_at: i64,
    pub last_played_at: Option<i64>,
}

fn steam_root_from_registry() -> Option<PathBuf> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    let hkcu = winreg::RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(key) = hkcu.open_subkey(r"Software\Valve\Steam") {
        if let Ok(p) = key.get_value::<String, _>("SteamPath") {
            let pb = PathBuf::from(p.replace('/', "\\"));
            if pb.is_dir() {
                return Some(pb);
            }
        }
    }
    let hklm = winreg::RegKey::predef(HKEY_LOCAL_MACHINE);
    for path in [r"SOFTWARE\WOW6432Node\Valve\Steam", r"SOFTWARE\Valve\Steam"] {
        if let Ok(key) = hklm.open_subkey(path) {
            if let Ok(p) = key.get_value::<String, _>("InstallPath") {
                let pb = PathBuf::from(p.replace('/', "\\"));
                if pb.is_dir() {
                    return Some(pb);
                }
            }
        }
    }
    for cand in [r"C:\Program Files (x86)\Steam", r"C:\Program Files\Steam"] {
        let pb = PathBuf::from(cand);
        if pb.is_dir() {
            return Some(pb);
        }
    }
    None
}

pub fn steam_exe_path() -> Option<PathBuf> {
    let root = steam_root_from_registry()?;
    let exe = root.join("steam.exe");
    if exe.is_file() {
        Some(exe)
    } else {
        None
    }
}

/// Extract the first two quoted tokens from a VDF/ACF line: "key" "value".
fn parse_vdf_pair(line: &str) -> Option<(String, String)> {
    let mut tokens: Vec<String> = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            let mut s = String::new();
            while let Some(n) = chars.next() {
                if n == '"' {
                    break;
                }
                if n == '\\' {
                    if let Some(esc) = chars.next() {
                        s.push('\\');
                        s.push(esc);
                    }
                } else {
                    s.push(n);
                }
            }
            tokens.push(s.replace("\\\\", "\\"));
            if tokens.len() == 2 {
                return Some((tokens[0].clone(), tokens[1].clone()));
            }
        } else if c == '{' || c == '}' {
            break;
        }
    }
    None
}

fn parse_acf(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        if let Some((k, v)) = parse_vdf_pair(line.trim()) {
            let lk = k.to_ascii_lowercase();
            if matches!(lk.as_str(), "appid" | "name" | "installdir" | "sizeondisk" | "lastplayed" | "stateflags" | "lastupdated") {
                map.insert(lk, v);
            }
        }
    }
    map
}

fn library_paths(steam_root: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = vec![steam_root.to_path_buf()];
    let vdf = steam_root.join("steamapps").join("libraryfolders.vdf");
    if let Ok(text) = fs::read_to_string(vdf) {
        for line in text.lines() {
            if let Some((k, v)) = parse_vdf_pair(line.trim()) {
                if k == "path" {
                    let pb = PathBuf::from(v.replace('/', "\\"));
                    if pb.is_dir() {
                        paths.push(pb);
                    }
                }
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    paths.retain(|p| seen.insert(p.to_string_lossy().to_lowercase()));
    paths
}

fn find_child_ci(parent: &Path, name: &str) -> Option<PathBuf> {
    let exact = parent.join(name);
    if exact.exists() {
        return Some(exact);
    }
    let want = name.to_lowercase();
    if let Ok(entries) = fs::read_dir(parent) {
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().to_lowercase() == want {
                return Some(e.path());
            }
        }
    }
    None
}

pub fn steam_apps() -> Vec<SteamApp> {
    let Some(steam_root) = steam_root_from_registry() else {
        return Vec::new();
    };
    let mut apps: Vec<SteamApp> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for lib in library_paths(&steam_root) {
        let steamapps = lib.join("steamapps");
        let common = steamapps.join("common");
        let Ok(entries) = fs::read_dir(&steamapps) else { continue };
        for entry in entries.flatten() {
            let fname = entry.file_name().to_string_lossy().to_string();
            let fl = fname.to_ascii_lowercase();
            if !fl.starts_with("appmanifest_") || !fl.ends_with(".acf") {
                continue;
            }
            let Ok(text) = fs::read_to_string(entry.path()) else { continue };
            let kv = parse_acf(&text);
            let appid = kv.get("appid").cloned().unwrap_or_default();
            let name = kv.get("name").cloned().unwrap_or_default();
            let installdir = kv.get("installdir").cloned().unwrap_or_default();
            if appid.is_empty() || name.is_empty() || installdir.is_empty() {
                continue;
            }
            let low_name = name.to_lowercase();
            if appid == "228980"
                || low_name.contains("steamworks common redistributables")
                || low_name.starts_with("proton")
                || low_name.starts_with("steam linux runtime")
                || low_name == "steamvr"
            {
                continue;
            }
            if !seen.insert(appid.clone()) {
                continue;
            }
            let Some(game_dir) = find_child_ci(&common, &installdir) else { continue };
            if !game_dir.is_dir() {
                continue;
            }
            let size = kv.get("sizeondisk").and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
            let last_played = kv.get("lastplayed").and_then(|s| s.parse::<i64>().ok()).filter(|n| *n > 0);
            let installed_at = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or_else(now_secs);
            apps.push(SteamApp { appid, title: name, root: game_dir, size_bytes: size, installed_at, last_played_at: last_played });
        }
    }
    apps.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    apps
}

pub fn steam_apps_json(apps: &[SteamApp], playtimes: &HashMap<String, u64>) -> Vec<Value> {
    apps.iter()
        .map(|a| {
            let appid_num = a.appid.parse::<u64>().unwrap_or(0);
            let synthetic_id = 1_000_000_000u64.saturating_add(appid_num);
            let secs = *playtimes.get(&steam_key(&a.appid)).unwrap_or(&0);
            json!({
                "id": synthetic_id,
                "steam_app_id": a.appid,
                "title": a.title,
                "root": a.root.to_string_lossy(),
                "size_bytes": a.size_bytes,
                "bytes": a.size_bytes,
                "installed_at": a.installed_at,
                "last_played_at": a.last_played_at,
                "playtime_minutes": seconds_to_minutes(secs),
                "source": "steam",
                "catalog_id": null,
                "poster": null,
                "cover": null,
                "executable": null
            })
        })
        .collect()
}

pub fn find_steam_app(appid: &str) -> Option<SteamApp> {
    steam_apps().into_iter().find(|a| a.appid == appid)
}
