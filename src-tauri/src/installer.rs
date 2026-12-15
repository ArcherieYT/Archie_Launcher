use crate::config::{app_data_dir, install_dir};
use crate::state::AppState;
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
    for (d, size) in DEPS.iter().zip(sizes.into_iter()) {
        let installed = is_dep_installed(d.id);
        total += size;
        if !installed {
            missing += size;
        }
        deps.push(json!({
            "id": d.id,
            "name": d.name,
            "detail": d.detail,
            "size_bytes": size,
            "installed": installed,
        }));
    }
    json!({
        "install_dir": install_dir().to_string_lossy(),
        "launcher_version": env!("CARGO_PKG_VERSION"),
        "dependencies": deps,
        "total_bytes": total,
        "missing_bytes": missing,
    })
}

fn ps_quote(s: &str) -> String {
    s.replace('\'', "''")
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
    create_shortcuts(&target, &dir);
    emit(app, "launcher", "Launcher installed", None, None, None, Some(8.0));

    let mut outcomes: Vec<(String, String, String)> = Vec::new();

    if install_dependencies {
        let temp = std::env::temp_dir().join("archie-setup");
        let _ = fs::create_dir_all(&temp);
        let mut missing: Vec<&DepDef> = Vec::new();
        for d in DEPS {
            if is_dep_installed(d.id) {
                outcomes.push((d.id.to_string(), "already".to_string(), "Already installed".to_string()));
            } else {
                missing.push(d);
            }
        }
        let missing_count = missing.len().max(1);
        for (idx, dep) in missing.iter().enumerate() {
            emit(app, "dependency_download", &format!("Downloading {}…", dep.name), Some(dep.id), Some(0), Some(dep.fallback_size), Some(8.0 + 60.0 * idx as f64 / missing_count as f64));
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
                    let pct = if total > 0 { Some(8.0 + (68.0 * (idx as f64 + done as f64 / total as f64) / missing_count as f64)) } else { None };
                    emit(app, "dependency_download", &format!("Downloading {}…", dep.name), Some(dep.id), Some(done), Some(total), pct);
                }
            }
            file.flush().await.map_err(|e| format!("Could not finish writing {}: {e}", dep.name))?;
            emit(app, "dependency_download", &format!("Downloaded {}", dep.name), Some(dep.id), Some(done), Some(total), Some(8.0 + 68.0 * (idx as f64 + 1.0) / missing_count as f64));
        }

        if !missing.is_empty() {
            emit(app, "dependency_install", "Installing dependencies — approve the Windows prompt…", None, None, None, Some(80.0));
            let result_path = temp.join("results.json");
            let _ = fs::remove_file(&result_path);
            let mut script = String::new();
            script.push_str("$ErrorActionPreference = 'Continue'\n$script:results = @()\n");
            script.push_str("function Run-Step([string]$id, [string]$file, [string]$argLine) {\n  try {\n    if ($argLine) { $p = Start-Process -FilePath $file -ArgumentList $argLine -Wait -PassThru } else { $p = Start-Process -FilePath $file -Wait -PassThru }\n    $code = $p.ExitCode\n    $ok = ($code -eq 0 -or $code -eq 3010 -or $code -eq 1641)\n    $script:results += [pscustomobject]@{ id = $id; code = $code; ok = $ok; error = $null }\n  } catch {\n    $script:results += [pscustomobject]@{ id = $id; code = -1; ok = $false; error = $_.Exception.Message }\n  }\n}\n");
            for dep in &missing {
                let file_path = temp.join(dep.filename);
                match dep.kind {
                    "directx" => {
                        let dx_dir = temp.join("directx");
                        let _ = fs::remove_dir_all(&dx_dir);
                        let extract_status = Command::new(&file_path)
                            .arg("/Q")
                            .arg(format!("/T:{}", dx_dir.to_string_lossy()))
                            .status();
                        let dxsetup = dx_dir.join("DXSETUP.exe");
                        if extract_status.map(|s| s.success()).unwrap_or(false) && dxsetup.is_file() {
                            script.push_str(&format!(
                                "Run-Step '{}' '{}' '/silent'\n",
                                ps_quote(dep.id),
                                ps_quote(&dxsetup.to_string_lossy())
                            ));
                        } else {
                            outcomes.push((dep.id.to_string(), "failed".to_string(), "Could not unpack the DirectX installer.".to_string()));
                        }
                    }
                    "msi" => {
                        let args = format!("/i \"{}\" {}", file_path.to_string_lossy(), dep.args);
                        script.push_str(&format!(
                            "Run-Step '{}' 'msiexec.exe' '{}'\n",
                            ps_quote(dep.id),
                            ps_quote(&args)
                        ));
                    }
                    "openal" => {
                        let oal_path = temp.join("oalinst.exe");
                        match extract_openal(&file_path, &oal_path) {
                            Ok(()) => {
                                script.push_str(&format!(
                                    "Run-Step '{}' '{}' '{}'\n",
                                    ps_quote(dep.id),
                                    ps_quote(&oal_path.to_string_lossy()),
                                    ps_quote(dep.args)
                                ));
                            }
                            Err(e) => outcomes.push((dep.id.to_string(), "failed".to_string(), e)),
                        }
                    }
                    _ => {
                        script.push_str(&format!(
                            "Run-Step '{}' '{}' '{}'\n",
                            ps_quote(dep.id),
                            ps_quote(&file_path.to_string_lossy()),
                            ps_quote(dep.args)
                        ));
                    }
                }
            }
            script.push_str(&format!(
                "$script:results | ConvertTo-Json -Depth 4 | Set-Content -Path '{}' -Encoding UTF8\n",
                ps_quote(&result_path.to_string_lossy())
            ));
            let script_path = temp.join("install-deps.ps1");
            fs::write(&script_path, script).map_err(|e| format!("Could not prepare the dependency installer: {e}"))?;
            let ps_cmd = format!(
                "Start-Process -FilePath 'powershell.exe' -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-WindowStyle','Hidden','-File','{}') -Verb RunAs -Wait",
                ps_quote(&script_path.to_string_lossy())
            );
            let mut cmd = Command::new("powershell.exe");
            cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-Command", &ps_cmd]);
            #[cfg(windows)]
            cmd.creation_flags(CREATE_NO_WINDOW);
            let elevated_ok = cmd.output().map(|o| o.status.success()).unwrap_or(false);
            if elevated_ok {
                if let Ok(text) = fs::read_to_string(&result_path) {
                    let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                    let arr: Vec<Value> = if let Some(a) = parsed.as_array() {
                        a.clone()
                    } else if parsed.is_object() {
                        vec![parsed]
                    } else {
                        Vec::new()
                    };
                    for item in arr {
                        let id = item.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
                        if id.is_empty() {
                            continue;
                        }
                        let ok = item.get("ok").and_then(Value::as_bool).unwrap_or(false);
                        if ok {
                            outcomes.retain(|o| o.0 != id);
                            outcomes.push((id, "installed".to_string(), "Installed".to_string()));
                        } else {
                            let code = item.get("code").and_then(Value::as_i64).unwrap_or(-1);
                            let err = item.get("error").and_then(Value::as_str).unwrap_or("").to_string();
                            let msg = if err.to_lowercase().contains("cancel") {
                                "Administrator permission was declined.".to_string()
                            } else if !err.is_empty() {
                                err
                            } else {
                                format!("Installer exited with code {code}.")
                            };
                            outcomes.retain(|o| o.0 != id);
                            outcomes.push((id, "failed".to_string(), msg));
                        }
                    }
                } else {
                    for dep in &missing {
                        if !outcomes.iter().any(|o| o.0 == dep.id) {
                            outcomes.push((dep.id.to_string(), "failed".to_string(), "The dependency installer didn't report a result.".to_string()));
                        }
                    }
                }
            } else {
                for dep in &missing {
                    if !outcomes.iter().any(|o| o.0 == dep.id) {
                        outcomes.push((dep.id.to_string(), "failed".to_string(), "Administrator permission was declined or the dependency installer could not start.".to_string()));
                    }
                }
            }
            emit(app, "dependencies_done", "Dependencies finished", None, None, None, Some(96.0));
        }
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

fn create_shortcuts(exe: &Path, dir: &Path) {
    let script = format!(
        "$ws = New-Object -ComObject WScript.Shell; foreach ($folder in @([Environment]::GetFolderPath('Desktop'), [Environment]::GetFolderPath('Programs'))) {{ $s = $ws.CreateShortcut((Join-Path $folder 'Archie Launcher.lnk')); $s.TargetPath = '{}'; $s.WorkingDirectory = '{}'; $s.IconLocation = '{},0'; $s.Description = 'Archie Launcher'; $s.Save() }}",
        ps_quote(&exe.to_string_lossy()),
        ps_quote(&dir.to_string_lossy()),
        ps_quote(&exe.to_string_lossy())
    );
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-Command", &script]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let _ = cmd.output();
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

fn spawn_powershell_script(script: &str, name: &str) -> Result<(), String> {
    let dir = std::env::temp_dir().join("archie-launcher-helper");
    fs::create_dir_all(&dir).map_err(|e| format!("Could not prepare the launcher helper: {e}"))?;
    let path = dir.join(format!("{name}-{}.ps1", std::process::id()));
    fs::write(&path, format!("\u{feff}{script}")).map_err(|e| format!("Could not prepare the launcher helper: {e}"))?;
    let path_s = path.to_string_lossy().to_string();
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File", &path_s]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.spawn().map(|_| ()).map_err(|e| format!("Could not start the launcher helper: {e}"))
}

/// Headless install for scripts (Setup exe --silent): copies the launcher into place and creates shortcuts.
pub fn silent_install() -> i32 {
    let current = match std::env::current_exe() {
        Ok(p) => p,
        Err(_) => return 1,
    };
    let dir = install_dir();
    if fs::create_dir_all(&dir).is_err() {
        return 1;
    }
    let target = dir.join("archie-launcher.exe");
    let same = current.canonicalize().ok().zip(target.canonicalize().ok()).map(|(a, b)| a == b).unwrap_or(false);
    if !same {
        let mut copied = false;
        for _ in 0..20 {
            if fs::copy(&current, &target).is_ok() {
                copied = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        if !copied {
            return 1;
        }
    }
    create_shortcuts(&target, &dir);
    if target.is_file() { 0 } else { 1 }
}

/// Reinstalls the launcher from the running build after exiting, keeping all data in APPDATA.
pub fn patch(app: &AppHandle) -> Result<(), String> {
    let current = std::env::current_exe().map_err(|e| format!("Could not find the launcher program: {e}"))?;
    let dir = install_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Could not create the install folder: {e}"))?;
    let target = dir.join("archie-launcher.exe");
    let pid = std::process::id();
    let temp = std::env::temp_dir().join("archie-launcher-patch");
    fs::create_dir_all(&temp).map_err(|e| format!("Could not prepare the patch: {e}"))?;
    let temp_exe = temp.join(format!("archie-patch-{pid}.exe"));
    let _ = fs::remove_file(&temp_exe);
    fs::copy(&current, &temp_exe).map_err(|e| format!("Could not prepare the patch: {e}"))?;
    create_shortcuts(&target, &dir);
    let script = format!(
        "$ErrorActionPreference = 'SilentlyContinue'\ntry {{ Wait-Process -Id {pid} -Timeout 25 -ErrorAction SilentlyContinue }} catch {{}}\nStart-Sleep -Milliseconds 450\n$src = '{}'\n$target = '{}'\n$ok = $false\nfor ($i = 0; $i -lt 40; $i++) {{\n  Copy-Item -LiteralPath $src -Destination $target -Force -ErrorAction SilentlyContinue\n  if ($?) {{ $ok = $true; break }}\n  Start-Sleep -Milliseconds 250\n}}\nif ($ok) {{\n  Remove-Item -LiteralPath $src -Force -ErrorAction SilentlyContinue\n  Start-Process -FilePath $target\n}}\nRemove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue\n",
        ps_quote(&temp_exe.to_string_lossy()),
        ps_quote(&target.to_string_lossy())
    );
    spawn_powershell_script(&script, "patch")?;
    let app_c = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(600));
        app_c.exit(0);
    });
    Ok(())
}

/// Removes the installed launcher and shortcuts after exiting. Games are never touched.
pub fn uninstall(app: &AppHandle, remove_data: bool) -> Result<(), String> {
    let dir = install_dir();
    let appdata = app_data_dir();
    let pid = std::process::id();
    let mut script = format!(
        "$ErrorActionPreference = 'SilentlyContinue'\ntry {{ Wait-Process -Id {pid} -Timeout 25 -ErrorAction SilentlyContinue }} catch {{}}\nStart-Sleep -Milliseconds 450\nforeach ($folder in @([Environment]::GetFolderPath('Desktop'), [Environment]::GetFolderPath('Programs'))) {{\n  Remove-Item -LiteralPath (Join-Path $folder 'Archie Launcher.lnk') -Force -ErrorAction SilentlyContinue\n}}\n$dir = '{}'\nfor ($i = 0; $i -lt 25; $i++) {{\n  if (-not (Test-Path -LiteralPath $dir)) {{ break }}\n  Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue\n  if (Test-Path -LiteralPath $dir) {{ Start-Sleep -Milliseconds 300 }}\n}}\n",
        ps_quote(&dir.to_string_lossy())
    );
    if remove_data {
        script.push_str(&format!(
            "Remove-Item -LiteralPath '{}' -Recurse -Force -ErrorAction SilentlyContinue\n",
            ps_quote(&appdata.to_string_lossy())
        ));
    }
    script.push_str("Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue\n");
    spawn_powershell_script(&script, "uninstall")?;
    let app_c = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(600));
        app_c.exit(0);
    });
    Ok(())
}
