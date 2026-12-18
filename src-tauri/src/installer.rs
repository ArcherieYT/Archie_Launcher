use crate::config::{app_data_dir_path, install_dir};
use crate::extract;
use crate::library;
use crate::state::AppState;
use crate::winutil;
use futures_util::future::join_all;
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::io::AsyncWriteExt;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
const CREATE_NO_WINDOW: u32 = 0x08000000;

struct DepDef {
    id: &'static str,
    name: &'static str,
    detail: &'static str,
    url: &'static str,
    filename: &'static str,
    /// exe | msi | directx | openal
    kind: &'static str,
    args: &'static str,
    fallback_size: u64,
}

const DEPS: &[DepDef] = &[
    DepDef {
        id: "sevenzip",
        name: "7-Zip",
        detail: "Required archive extractor for installing games (ZIP, RAR, 7z)",
        url: "https://github.com/ip7z/7zip/releases/download/26.06/7z2606-x64.msi",
        filename: "7z2606-x64.msi",
        kind: "msi",
        args: "/qn /norestart",
        fallback_size: 2_003_456,
    },
    DepDef {
        id: "vcredist_x64",
        name: "Visual C++ 2015–2022 (x64)",
        detail: "Microsoft Visual C++ Redistributable for 64-bit games",
        url: "https://aka.ms/vs/17/release/vc_redist.x64.exe",
        filename: "vc_redist.x64.exe",
        kind: "exe",
        args: "/install /quiet /norestart",
        fallback_size: 25_635_768,
    },
    DepDef {
        id: "vcredist_x86",
        name: "Visual C++ 2015–2022 (x86)",
        detail: "Microsoft Visual C++ Redistributable for 32-bit games",
        url: "https://aka.ms/vs/17/release/vc_redist.x86.exe",
        filename: "vc_redist.x86.exe",
        kind: "exe",
        args: "/install /quiet /norestart",
        fallback_size: 13_953_392,
    },
    DepDef {
        id: "directx",
        name: "DirectX End-User Runtime",
        detail: "DirectX 9/10/11 libraries from June 2010",
        url: "https://download.microsoft.com/download/8/4/A/84A35BF1-DAFE-4AE8-82AF-AD2AE20B6B14/directx_Jun2010_redist.exe",
        filename: "directx_Jun2010_redist.exe",
        kind: "directx",
        args: "",
        fallback_size: 100_275_120,
    },
    DepDef {
        id: "dotnet48",
        name: ".NET Framework 4.8",
        detail: "Offline runtime installer for .NET Framework 4.8",
        url: "https://download.visualstudio.microsoft.com/download/pr/7afca223-55d2-470a-8edc-6a1739ae3252/abd170b4b0ec15ad0222a809b761a036/ndp48-x86-x64-allos-enu.exe",
        filename: "ndp48-x86-x64-allos-enu.exe",
        kind: "exe",
        args: "/quiet /norestart",
        fallback_size: 72_721_568,
    },
    DepDef {
        id: "xna40",
        name: "XNA Framework 4.0 Refresh",
        detail: "XNA Framework runtime for older games",
        url: "https://download.microsoft.com/download/5/3/A/53A804C8-EC78-43CD-A0F0-2FB4D45603D3/xnafx40_redist.msi",
        filename: "xnafx40_redist.msi",
        kind: "msi",
        args: "/qn /norestart",
        fallback_size: 7_059_456,
    },
    DepDef {
        id: "openal",
        name: "OpenAL 1.1",
        detail: "Creative OpenAL audio runtime",
        url: "https://www.openal.org/downloads/oalinst.zip",
        filename: "oalinst.zip",
        kind: "openal",
        args: "/SILENT",
        fallback_size: 590_434,
    },
    DepDef {
        id: "physx",
        name: "NVIDIA PhysX 9.21",
        detail: "Legacy PhysX System Software",
        url: "https://us.download.nvidia.com/Windows/9.21.0713/PhysX_9.21.0713_SystemSoftware.exe",
        filename: "PhysX_9.21.0713_SystemSoftware.exe",
        kind: "exe",
        args: "/quiet /norestart",
        fallback_size: 27_152_680,
    },
];

#[derive(Serialize, Clone)]
struct InstallerProgress {
    phase: String,
    message: String,
    dependency_id: Option<String>,
    bytes_done: Option<u64>,
    bytes_total: Option<u64>,
    progress: Option<f64>,
}

fn emit(app: &AppHandle, phase: &str, message: &str, dep: Option<&str>, done: Option<u64>, total: Option<u64>, progress: Option<f64>) {
    let _ = app.emit(
        "installer://progress",
        InstallerProgress {
            phase: phase.to_string(),
            message: message.to_string(),
            dependency_id: dep.map(String::from),
            bytes_done: done,
            bytes_total: total,
            progress,
        },
    );
}

fn reg_u32(root: &winreg::RegKey, path: &str, value: &str) -> Option<u32> {
    let key = root.open_subkey(path).ok()?;
    key.get_value::<u32, _>(value).ok()
}

fn reg_str(root: &winreg::RegKey, path: &str, value: &str) -> Option<String> {
    let key = root.open_subkey(path).ok()?;
    key.get_value::<String, _>(value).ok()
}

fn is_dep_installed(id: &str) -> bool {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    let hklm = winreg::RegKey::predef(HKEY_LOCAL_MACHINE);
    let hkcu = winreg::RegKey::predef(HKEY_CURRENT_USER);
    match id {
        "sevenzip" => extract::is_seven_zip_installed(),
        "vcredist_x64" => {
            reg_u32(&hklm, r"SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64", "Installed") == Some(1)
                || reg_u32(&hklm, r"SOFTWARE\WOW6432Node\Microsoft\VisualStudio\14.0\VC\Runtimes\x64", "Installed") == Some(1)
        }
        "vcredist_x86" => {
            reg_u32(&hklm, r"SOFTWARE\WOW6432Node\Microsoft\VisualStudio\14.0\VC\Runtimes\x86", "Installed") == Some(1)
                || reg_u32(&hklm, r"SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x86", "Installed") == Some(1)
        }
        "directx" => {
            Path::new(r"C:\Windows\System32\d3dx9_43.dll").is_file()
                && Path::new(r"C:\Windows\System32\d3dx11_43.dll").is_file()
                && Path::new(r"C:\Windows\System32\D3DCompiler_43.dll").is_file()
        }
        "dotnet48" => {
            reg_u32(&hklm, r"SOFTWARE\Microsoft\NET Framework Setup\NDP\v4\Full", "Release").map(|r| r >= 528040).unwrap_or(false)
        }
        "xna40" => {
            reg_u32(&hklm, r"SOFTWARE\WOW6432Node\Microsoft\XNA\Framework\v4.0", "Installed") == Some(1)
                || reg_u32(&hkcu, r"SOFTWARE\Microsoft\XNA\Framework\v4.0", "Installed") == Some(1)
                || reg_u32(&hklm, r"SOFTWARE\Microsoft\XNA\Framework\v4.0", "Installed") == Some(1)
        }
        "openal" => Path::new(r"C:\Windows\System32\OpenAL32.dll").is_file(),
        "physx" => Path::new(r"C:\Program Files (x86)\NVIDIA Corporation\PhysX\Engine").is_dir()
            || reg_str(&hklm, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\PhysX", "DisplayName").is_some(),
        _ => false,
    }
}

pub async fn list_dependencies(state: &AppState) -> Value {
    let sizes_fut = DEPS.iter().map(|d| {
        let client = state.http.clone();
        async move {
            let res = client
                .head(d.url)
                .header("User-Agent", "Mozilla/5.0")
                .timeout(Duration::from_secs(8))
                .send()
                .await;
            match res {
                Ok(r) if r.status().is_success() => r.content_length().filter(|n| *n > 0).unwrap_or(d.fallback_size),
                _ => d.fallback_size,
            }
        }
    });
    let sizes = join_all(sizes_fut).await;
    let mut total = 0u64;
    let mut missing = 0u64;
    let mut deps = Vec::new();
    let mut missing_without_required = 0u64;
    for (d, size) in DEPS.iter().zip(sizes.into_iter()) {
        let installed = is_dep_installed(d.id);
        total += size;
        if !installed {
            missing += size;
            if d.id != "sevenzip" {
                missing_without_required += size;
            }
        }
        deps.push(json!({
            "id": d.id,
            "name": d.name,
            "detail": d.detail,
            "size_bytes": size,
            "installed": installed,
            "required": d.id == "sevenzip",
        }));
    }
    json!({
        "install_dir": install_dir().to_string_lossy(),
        "launcher_version": env!("CARGO_PKG_VERSION"),
        "existing_install": install_dir().join("archie-launcher.exe").is_file(),
        "dependencies": deps,
        "total_bytes": total,
        "missing_bytes": missing,
        "missing_bytes_without_required": missing_without_required,
    })
}

fn quote_path(path: &Path) -> String {
    format!("\"{}\"", path.to_string_lossy())
}

async fn download_dep(app: &AppHandle, state: &AppState, dep: &DepDef, temp: &Path, idx: usize, count: usize) -> Result<u64, String> {
    emit(app, "dependency_download", &format!("Downloading {}…", dep.name), Some(dep.id), Some(0), Some(dep.fallback_size), Some(8.0 + 60.0 * idx as f64 / count as f64));
    let dest = temp.join(dep.filename);
    let _ = fs::remove_file(&dest);
    let resp = state
        .http
        .get(dep.url)
        .header("User-Agent", "Mozilla/5.0")
        .timeout(Duration::from_secs(600))
        .send()
        .await
        .map_err(|e| format!("Could not download {}: {e}", dep.name))?;
    if !resp.status().is_success() {
        return Err(format!("Could not download {} (HTTP {}).", dep.name, resp.status().as_u16()));
    }
    let total = resp.content_length().unwrap_or(dep.fallback_size);
    let mut file = tokio::fs::File::create(&dest).await.map_err(|e| format!("Could not save {}: {e}", dep.name))?;
    let mut stream = resp.bytes_stream();
    let mut done = 0u64;
    let mut last_emit = Instant::now();
    while let Some(item) = stream.next().await {
        let bytes = item.map_err(|e| format!("Download of {} failed: {e}", dep.name))?;
        file.write_all(&bytes).await.map_err(|e| format!("Could not write {}: {e}", dep.name))?;
        done += bytes.len() as u64;
        if last_emit.elapsed().as_millis() > 120 {
            last_emit = Instant::now();
            let pct = if total > 0 { Some(8.0 + (68.0 * (idx as f64 + done as f64 / total as f64) / count as f64)) } else { None };
            emit(app, "dependency_download", &format!("Downloading {}…", dep.name), Some(dep.id), Some(done), Some(total), pct);
        }
    }
    file.flush().await.map_err(|e| format!("Could not finish writing {}: {e}", dep.name))?;
    emit(app, "dependency_download", &format!("Downloaded {}", dep.name), Some(dep.id), Some(done), Some(total), Some(8.0 + 68.0 * (idx as f64 + 1.0) / count as f64));
    Ok(done)
}

fn install_dep(app: &AppHandle, dep: &DepDef, temp: &Path, progress: f64) -> Result<(), String> {
    emit(
        app,
        "dependency_install",
        &format!("Installing {} — approve the Windows prompt if asked…", dep.name),
        Some(dep.id),
        None,
        None,
        Some(progress),
    );
    let file_path = temp.join(dep.filename);
    let result = match dep.kind {
        "directx" => {
            let dx_dir = temp.join("directx");
            let _ = fs::remove_dir_all(&dx_dir);
            let mut cmd = Command::new(&file_path);
            cmd.arg("/Q").arg(format!("/T:{}", dx_dir.to_string_lossy()));
            #[cfg(windows)]
            cmd.creation_flags(CREATE_NO_WINDOW);
            let extracted = cmd.status().map(|s| s.success()).unwrap_or(false);
            let dxsetup = dx_dir.join("DXSETUP.exe");
            if extracted && dxsetup.is_file() {
                winutil::run_elevated_wait(&dxsetup, "/silent")
            } else {
                Err("Could not unpack the DirectX installer.".to_string())
            }
        }
        "openal" => {
            let oal_path = temp.join("oalinst.exe");
            extract_openal(&file_path, &oal_path)?;
            winutil::run_elevated_wait(&oal_path, dep.args)
        }
        "msi" => {
            let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
            let msiexec = PathBuf::from(system_root).join("System32").join("msiexec.exe");
            let args = format!("/i {} {}", quote_path(&file_path), dep.args);
            winutil::run_elevated_wait(&msiexec, &args)
        }
        _ => winutil::run_elevated_wait(&file_path, dep.args),
    };
    match result {
        Ok(code) if matches!(code, 0 | 3010 | 1641) => Ok(()),
        Ok(code) => Err(format!("Installer exited with code {code}.")),
        Err(e) => Err(e),
    }
}

pub async fn install(app: &AppHandle, state: &AppState, install_dependencies: bool) -> Result<Value, String> {
    let dir = install_dir();
    emit(app, "launcher", "Installing Archie Launcher…", None, None, None, Some(3.0));
    fs::create_dir_all(&dir).map_err(|e| format!("Could not create the install folder: {e}"))?;
    let current = std::env::current_exe().map_err(|e| format!("Could not find the installer program: {e}"))?;
    let target = dir.join("archie-launcher.exe");
    let same = current.canonicalize().ok().zip(target.canonicalize().ok()).map(|(a, b)| a == b).unwrap_or(false);
    if !same {
        fs::copy(&current, &target).map_err(|e| format!("Could not copy the launcher into {}. Close Archie Launcher if it is open and try again. ({e})", dir.display()))?;
    }
    create_shortcuts(&target, &dir)?;
    emit(app, "launcher", "Launcher installed", None, None, None, Some(8.0));

    let mut outcomes: Vec<(String, String, String)> = Vec::new();
    let temp = std::env::temp_dir().join("archie-setup");
    let _ = fs::create_dir_all(&temp);
    let mut missing: Vec<&DepDef> = Vec::new();
    for d in DEPS {
        if is_dep_installed(d.id) {
            outcomes.push((d.id.to_string(), "already".to_string(), "Already installed".to_string()));
        } else if install_dependencies || d.id == "sevenzip" {
            missing.push(d);
        } else {
            outcomes.push((d.id.to_string(), "skipped".to_string(), "Not installed".to_string()));
        }
    }

    let missing_count = missing.len().max(1);
    let mut downloaded: Vec<&DepDef> = Vec::new();
    for (idx, dep) in missing.iter().enumerate() {
        match download_dep(app, state, dep, &temp, idx, missing_count).await {
            Ok(_) => downloaded.push(*dep),
            Err(e) => {
                outcomes.retain(|o| o.0 != dep.id);
                outcomes.push((dep.id.to_string(), "failed".to_string(), e));
            }
        }
    }

    if !downloaded.is_empty() {
        let total_install = downloaded.len();
        emit(app, "dependency_install", "Installing dependencies — approve the Windows prompts if asked…", None, None, None, Some(80.0));
        for (idx, dep) in downloaded.iter().enumerate() {
            let pct = 80.0 + 16.0 * (idx as f64 + 1.0) / total_install as f64;
            let result = install_dep(app, dep, &temp, pct);
            outcomes.retain(|o| o.0 != dep.id);
            match result {
                Ok(()) => {
                    outcomes.push((dep.id.to_string(), "installed".to_string(), "Installed".to_string()));
                    emit(app, "dependency_done", "Installed", Some(dep.id), None, None, Some(pct));
                }
                Err(e) => {
                    outcomes.push((dep.id.to_string(), "failed".to_string(), e.clone()));
                    emit(app, "dependency_failed", &e, Some(dep.id), None, None, Some(pct));
                }
            }
        }
        emit(app, "dependencies_done", "Dependencies finished", None, None, None, Some(96.0));
    } else if !missing.is_empty() {
        emit(app, "dependencies_done", "Dependencies finished", None, None, None, Some(96.0));
    }

    emit(app, "installed", "Installation complete", None, None, None, Some(100.0));
    let deps_out: Vec<Value> = DEPS
        .iter()
        .map(|d| {
            let found = outcomes.iter().find(|o| o.0 == d.id);
            match found {
                Some((id, status, msg)) => json!({ "id": id, "name": d.name, "status": status, "message": msg }),
                None => json!({ "id": d.id, "name": d.name, "status": "skipped", "message": "Not installed" }),
            }
        })
        .collect();
    Ok(json!({
        "install_dir": dir.to_string_lossy(),
        "exe_path": target.to_string_lossy(),
        "dependencies": deps_out,
    }))
}

fn extract_openal(zip_path: &Path, dest_exe: &Path) -> Result<(), String> {
    let file = fs::File::open(zip_path).map_err(|e| format!("Could not open OpenAL archive: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("Could not read OpenAL archive: {e}"))?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| format!("Could not read OpenAL entry: {e}"))?;
        let name = entry.name().to_ascii_lowercase();
        if name.ends_with("oalinst.exe") {
            let mut out = fs::File::create(dest_exe).map_err(|e| format!("Could not save oalinst.exe: {e}"))?;
            std::io::copy(&mut entry, &mut out).map_err(|e| format!("Could not extract oalinst.exe: {e}"))?;
            return Ok(());
        }
    }
    Err("oalinst.exe was not found inside the OpenAL archive.".to_string())
}

pub fn create_shortcuts(exe: &Path, dir: &Path) -> Result<(), String> {
    let mut first_err: Option<String> = None;
    for lnk in winutil::shortcut_paths() {
        if let Err(e) = winutil::create_shortcut(&lnk, exe, dir, "Archie Launcher") {
            if first_err.is_none() {
                first_err = Some(e);
            }
        }
    }
    match first_err {
        Some(e) => Err(format!("Could not create Archie Launcher shortcuts: {e}")),
        None => Ok(()),
    }
}

pub fn shortcuts_present() -> bool {
    let paths = winutil::shortcut_paths();
    !paths.is_empty() && paths.iter().all(|p| p.is_file())
}

pub fn delete_shortcuts() {
    for lnk in winutil::shortcut_paths() {
        let _ = fs::remove_file(lnk);
    }
}

fn close_launchers_in(dir: &Path) {
    let pids = library::pids_under(dir);
    if !pids.is_empty() {
        // Only terminate the launcher process itself. Killing its child tree would also kill the
        // shared WebView2 browser process that is still rendering this installer window.
        library::terminate_pids(&pids);
        for _ in 0..20 {
            if library::pids_under(dir).is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

fn remove_dir_with_retries(dir: &Path, attempts: usize) -> bool {
    for _ in 0..attempts {
        if !dir.exists() {
            return true;
        }
        if fs::remove_dir_all(dir).is_ok() && !dir.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    !dir.exists()
}

/// Deletes everything inside `dir` (keeping the folder itself) with retries. Safe even when a
/// process still holds the folder open as its working directory, where deleting the folder fails
/// after its contents are already gone.
fn clear_dir_with_retries(dir: &Path, attempts: usize) -> bool {
    if !dir.exists() {
        return true;
    }
    for _ in 0..attempts {
        let mut failed = false;
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let result = if path.is_dir() {
                    fs::remove_dir_all(&path)
                } else {
                    fs::remove_file(&path)
                };
                if result.is_err() && path.exists() {
                    failed = true;
                }
            }
        }
        if !failed {
            return true;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    fs::read_dir(dir).map(|mut entries| entries.next().is_none()).unwrap_or(true)
}

/// Replaces the installed launcher without deleting its folder first. Copying to a sibling staging
/// file and renaming it over the target keeps the previous install intact if anything fails.
fn replace_launcher_file(src: &Path, dir: &Path, target: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let staging = dir.join("archie-launcher.new.exe");
    for _ in 0..40 {
        let _ = fs::remove_file(&staging);
        if fs::copy(src, &staging).is_ok() {
            for _ in 0..40 {
                if fs::rename(&staging, target).is_ok() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(150));
            }
            let _ = fs::remove_file(&staging);
            return false;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    false
}

pub fn finish(app: &AppHandle) -> Result<(), String> {
    let exe = install_dir().join("archie-launcher.exe");
    if !exe.is_file() {
        return Err("The launcher executable wasn't found in the install folder. Run the installer again.".to_string());
    }
    Command::new(&exe).spawn().map_err(|e| format!("Could not launch Archie Launcher: {e}"))?;
    let app_c = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(350));
        app_c.exit(0);
    });
    Ok(())
}

/// Headless install/update: Setup.exe --silent [--wait-pid <pid>] [--restart].
/// Removes stale files from the old install, copies this build into place and recreates shortcuts.
pub fn silent_install(wait_pid: Option<u32>, restart: bool) -> i32 {
    if let Some(pid) = wait_pid {
        winutil::wait_for_process_exit(pid, Duration::from_secs(25));
        std::thread::sleep(Duration::from_millis(250));
    }
    let current = match std::env::current_exe() {
        Ok(p) => p,
        Err(_) => return 1,
    };
    let dir = install_dir();
    let target = dir.join("archie-launcher.exe");
    let same = current.canonicalize().ok().zip(target.canonicalize().ok()).map(|(a, b)| a == b).unwrap_or(false);
    if !same {
        close_launchers_in(&dir);
        if !replace_launcher_file(&current, &dir, &target) {
            return 1;
        }
    }
    if create_shortcuts(&target, &dir).is_err() && !target.is_file() {
        return 1;
    }
    if restart {
        let mut cmd = Command::new(&target);
        cmd.current_dir(&dir);
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        let _ = cmd.spawn();
    }
    if target.is_file() { 0 } else { 1 }
}

/// Called by the installer UI after the user agrees to remove an existing install.
pub fn remove_old_install() -> Result<String, String> {
    let dir = install_dir();
    if !dir.exists() {
        delete_shortcuts();
        return Ok("No old Archie Launcher files were found — starting fresh.".to_string());
    }
    close_launchers_in(&dir);
    if !clear_dir_with_retries(&dir, 20) {
        return Err(format!("Some old files in {} are still in use. Close Archie Launcher (or any Explorer window showing that folder) and try again.", dir.display()));
    }
    // Best effort: if the folder is locked as some process's working directory, an empty folder is
    // harmless and the installer will use it.
    let _ = fs::remove_dir(&dir);
    delete_shortcuts();
    Ok("Removed the old Archie Launcher files and shortcuts.".to_string())
}

/// Copies this executable to a temp uninstaller helper, launches it and exits the running app.
pub fn uninstall(app: &AppHandle, remove_data: bool) -> Result<(), String> {
    let current = std::env::current_exe().map_err(|e| format!("Could not find the launcher program: {e}"))?;
    let helper = std::env::temp_dir().join(format!("archie-uninstaller-{}.exe", std::process::id()));
    let _ = fs::remove_file(&helper);
    fs::copy(&current, &helper).map_err(|e| format!("Could not prepare the uninstaller: {e}"))?;
    let mut cmd = Command::new(&helper);
    cmd.args(["--uninstall-helper", &std::process::id().to_string()]);
    if remove_data {
        cmd.arg("--remove-data");
    }
    cmd.current_dir(std::env::temp_dir());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.spawn().map_err(|e| format!("Could not start the uninstaller: {e}"))?;
    let app_c = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        app_c.exit(0);
    });
    Ok(())
}

/// Runs inside the temp helper process after the main app exits.
pub fn uninstall_helper(parent_pid: u32, remove_data: bool) {
    winutil::wait_for_process_exit(parent_pid, Duration::from_secs(20));
    std::thread::sleep(Duration::from_millis(350));
    let dir = install_dir();
    close_launchers_in(&dir);
    delete_shortcuts();
    let _ = clear_dir_with_retries(&dir, 20);
    let _ = remove_dir_with_retries(&dir, 5);
    if remove_data {
        let data = app_data_dir_path();
        let _ = remove_dir_with_retries(&data, 10);
    }
    if let Ok(exe) = std::env::current_exe() {
        winutil::schedule_delete_on_reboot(&exe);
    }
}

/// Cleans up leftover temp uninstaller helpers from earlier removals (best effort).
pub fn cleanup_temp_helpers() {
    let temp = std::env::temp_dir();
    if let Ok(entries) = fs::read_dir(&temp) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("archie-uninstaller-") && name.ends_with(".exe") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    let _ = fs::remove_dir_all(temp.join("archie-launcher-helper"));
    let _ = fs::remove_dir_all(temp.join("archie-launcher-patch"));
    if let Ok(exe) = std::env::current_exe() {
        if !exe.starts_with(temp.join("archie-update")) {
            let _ = fs::remove_dir_all(temp.join("archie-update"));
        }
    }
}
