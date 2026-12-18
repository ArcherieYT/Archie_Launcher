use crate::config::install_dir;
use crate::installer;
use crate::state::AppState;
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

pub const REPO: &str = "ArcherieYT/Archie_Launcher";
pub const ASSET_PREFIX: &str = "archielauncher-setup-";
pub const LEGACY_ASSET_NAME: &str = "ArchieLauncher-Setup.exe";

fn asset_priority(name: &str, version: &str) -> i32 {
    let lower = name.to_ascii_lowercase();
    let expected = format!("{}{}.exe", ASSET_PREFIX, version.to_ascii_lowercase());
    if lower == expected {
        100
    } else if lower.starts_with(ASSET_PREFIX) && lower.ends_with(".exe") {
        60
    } else if lower == LEGACY_ASSET_NAME.to_ascii_lowercase() {
        10
    } else {
        0
    }
}

#[derive(Serialize, Clone)]
struct UpdateProgress {
    phase: String,
    message: String,
    bytes_done: u64,
    bytes_total: u64,
    percent: f64,
}

fn emit(app: &AppHandle, phase: &str, message: &str, done: u64, total: u64, percent: f64) {
    let _ = app.emit(
        "update://progress",
        UpdateProgress {
            phase: phase.to_string(),
            message: message.to_string(),
            bytes_done: done,
            bytes_total: total,
            percent,
        },
    );
}

pub fn current_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let cleaned = text.trim().trim_start_matches(['v', 'V']);
    let core = cleaned.split('-').next().unwrap_or(cleaned);
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() < 2 {
        return None;
    }
    let major = parts[0].parse::<u64>().ok()?;
    let minor = parts[1].parse::<u64>().ok()?;
    let patch = parts.get(2).and_then(|p| p.parse::<u64>().ok()).unwrap_or(0);
    Some((major, minor, patch))
}

/// True when `latest` is a newer version than `current`.
fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        _ => latest.trim_start_matches(['v', 'V']) != current.trim_start_matches(['v', 'V']),
    }
}

fn is_older(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l < c,
        _ => false,
    }
}

#[derive(Clone, Debug)]
struct ReleaseAsset {
    name: String,
    url: String,
    size: u64,
    sha256: Option<String>,
}

#[derive(Clone, Debug)]
struct ReleaseInfo {
    tag: String,
    version: String,
    notes: String,
    html_url: String,
    asset: Option<ReleaseAsset>,
}

async fn fetch_release(http: &reqwest::Client, path: &str) -> Result<ReleaseInfo, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/{path}");
    let resp = http
        .get(&url)
        .header("User-Agent", format!("ArchieLauncher/{}", current_version()))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .map_err(|e| format!("Could not reach GitHub: {e}"))?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err("No GitHub release was found for Archie Launcher.".to_string());
    }
    if !status.is_success() {
        return Err(format!("GitHub returned HTTP {}.", status.as_u16()));
    }
    let v: Value = resp.json().await.map_err(|e| format!("GitHub sent an unreadable release response: {e}"))?;
    let tag = v.get("tag_name").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if tag.is_empty() {
        return Err("The GitHub release has no version tag.".to_string());
    }
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    let notes = v.get("body").and_then(Value::as_str).unwrap_or("").to_string();
    let html_url = v.get("html_url").and_then(Value::as_str).unwrap_or("https://github.com/ArcherieYT/Archie_Launcher/releases").to_string();
    let mut asset: Option<ReleaseAsset> = None;
    let mut best_priority = 0;
    if let Some(assets) = v.get("assets").and_then(Value::as_array) {
        for a in assets {
            let name = a.get("name").and_then(Value::as_str).unwrap_or("");
            let priority = asset_priority(name, &version);
            if priority > best_priority {
                let url = a.get("browser_download_url").and_then(Value::as_str).unwrap_or("").to_string();
                let size = a.get("size").and_then(Value::as_u64).unwrap_or(0);
                let sha256 = a
                    .get("digest")
                    .and_then(Value::as_str)
                    .and_then(|d| d.strip_prefix("sha256:"))
                    .map(|s| s.to_ascii_lowercase())
                    .filter(|s| s.len() == 64);
                best_priority = priority;
                asset = Some(ReleaseAsset { name: name.to_string(), url, size, sha256 });
            }
        }
    }
    Ok(ReleaseInfo { tag, version, notes, html_url, asset })
}

fn asset_json(asset: &ReleaseAsset) -> Value {
    json!({
        "name": asset.name,
        "url": asset.url,
        "size": asset.size,
        "sha256": asset.sha256,
    })
}

pub async fn check_update(http: &reqwest::Client) -> Result<Value, String> {
    let cur = current_version();
    let rel = fetch_release(http, "latest").await?;
    if !is_newer(&rel.version, &cur) {
        return Ok(json!({
            "available": false,
            "current_version": cur,
            "latest_version": rel.version,
        }));
    }
    let asset = rel
        .asset
        .clone()
        .ok_or_else(|| format!("Release {} doesn't include an installer (archielauncher-setup-*.exe).", rel.tag))?;
    Ok(json!({
        "available": true,
        "current_version": cur,
        "latest_version": rel.version,
        "tag": rel.tag,
        "notes": rel.notes,
        "release_url": rel.html_url,
        "asset": asset_json(&asset),
    }))
}

pub async fn download_update(app: &AppHandle, state: &AppState, tag: String) -> Result<Value, String> {
    let rel = fetch_release(&state.http, &format!("tags/{tag}")).await?;
    let asset = rel
        .asset
        .clone()
        .ok_or_else(|| format!("Release {} doesn't include an installer (archielauncher-setup-*.exe).", rel.tag))?;
    if !asset.url.starts_with(&format!("https://github.com/{REPO}/releases/download/")) {
        return Err("The release download link wasn't from the Archie Launcher GitHub page.".to_string());
    }
    let sha = asset.sha256.clone().ok_or_else(|| "This release has no SHA-256 checksum, so the update was refused.".to_string())?;

    let temp_dir = std::env::temp_dir().join("archie-update");
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(&temp_dir).map_err(|e| format!("Could not prepare the update folder: {e}"))?;
    let temp_name = Path::new(&asset.name)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("archielauncher-setup-update.exe")
        .to_string();
    let dest = temp_dir.join(temp_name);

    emit(app, "starting", &format!("Connecting to GitHub for v{}…", rel.version), 0, asset.size, 0.0);
    let resp = state
        .http
        .get(&asset.url)
        .header("User-Agent", format!("ArchieLauncher/{}", current_version()))
        .timeout(Duration::from_secs(600))
        .send()
        .await
        .map_err(|e| format!("Could not download the update: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("GitHub refused the update download (HTTP {}).", resp.status().as_u16()));
    }
    let total = resp.content_length().unwrap_or(asset.size);
    let mut file = tokio::fs::File::create(&dest).await.map_err(|e| format!("Could not save the update: {e}"))?;
    let mut stream = resp.bytes_stream();
    let mut done = 0u64;
    let mut last_emit = Instant::now();
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;
    while let Some(item) = stream.next().await {
        let bytes = item.map_err(|e| format!("Update download failed: {e}"))?;
        file.write_all(&bytes).await.map_err(|e| format!("Could not write the update: {e}"))?;
        done += bytes.len() as u64;
        if last_emit.elapsed().as_millis() > 100 {
            last_emit = Instant::now();
            let pct = if total > 0 { (done as f64 / total as f64 * 100.0).min(100.0) } else { 0.0 };
            emit(app, "downloading", &format!("Downloading update v{}…", rel.version), done, total, pct);
        }
    }
    file.flush().await.map_err(|e| format!("Could not finish writing the update: {e}"))?;
    drop(file);
    if asset.size > 0 && done != asset.size {
        let _ = std::fs::remove_file(&dest);
        return Err(format!("The update download was incomplete ({} of {} bytes).", done, asset.size));
    }
    emit(app, "verifying", "Verifying the update checksum…", done, total, 100.0);
    let actual = sha256_file(&dest)?;
    if !actual.eq_ignore_ascii_case(&sha) {
        let _ = std::fs::remove_file(&dest);
        return Err("The update file failed SHA-256 verification and was deleted.".to_string());
    }
    emit(app, "ready", "Update verified — ready to install", done, total, 100.0);
    Ok(json!({
        "path": dest.to_string_lossy(),
        "tag": rel.tag,
        "version": rel.version,
    }))
}

pub fn apply_update(app: &AppHandle, setup_path: String) -> Result<(), String> {
    let path = PathBuf::from(&setup_path);
    if !path.is_file() {
        return Err("The downloaded update installer is missing. Try again.".to_string());
    }
    let pid = std::process::id().to_string();
    let mut cmd = Command::new(&path);
    cmd.args(["--silent", "--wait-pid", &pid, "--restart"]);
    // Never inherit the launcher's install directory as the updater's working directory:
    // Windows keeps a handle on a process's CWD, which would stop the installer replacing files.
    cmd.current_dir(std::env::temp_dir());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.spawn().map_err(|e| format!("Could not start the update installer: {e}"))?;
    let app_c = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(750));
        app_c.exit(0);
    });
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("Could not open {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 1024 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Patch checks: compares this build/version with the latest GitHub release and verifies the
/// installed executable + shortcuts. If anything is missing/stale the UI runs the release installer;
/// otherwise shortcuts are repaired in place and it returns an "up to date" message.
pub async fn check_patch(http: &reqwest::Client) -> Result<Value, String> {
    let cur = current_version();
    let rel = fetch_release(http, "latest").await?;
    if is_older(&rel.version, &cur) {
        return Ok(json!({
            "status": "ok",
            "message": format!("You're running a newer build (v{cur}) than the latest GitHub release (v{}).", rel.version),
        }));
    }
    let dir = install_dir();
    let installed_exe = dir.join("archie-launcher.exe");
    let newer = is_newer(&rel.version, &cur);
    let mut inconsistent = !installed_exe.is_file();
    if !inconsistent {
        if let Some(asset) = &rel.asset {
            if let Some(expected) = &asset.sha256 {
                let actual = sha256_file(&installed_exe)?;
                if !actual.eq_ignore_ascii_case(expected) {
                    inconsistent = true;
                }
            }
        }
    }
    if newer || inconsistent {
        let asset = rel
            .asset
            .clone()
            .ok_or_else(|| format!("Release {} doesn't include an installer (archielauncher-setup-*.exe).", rel.tag))?;
        return Ok(json!({
            "status": "update",
            "reason": if newer { "newer" } else { "inconsistent" },
            "current_version": cur,
            "latest_version": rel.version,
            "tag": rel.tag,
            "notes": rel.notes,
            "release_url": rel.html_url,
            "asset": asset_json(&asset),
            "message": if newer {
                format!("Update v{} is available on GitHub.", rel.version)
            } else {
                format!("Installed files didn't match v{} — reinstalling from GitHub.", rel.version)
            },
        }));
    }
    // Always refresh shortcuts so older shortcuts with a broken icon location (the icon path
    // used to include an extra ",0") get repaired. Rewriting them is instant and local.
    let missing = !installer::shortcuts_present();
    installer::create_shortcuts(&installed_exe, &dir)?;
    if missing {
        return Ok(json!({
            "status": "repaired",
            "message": format!("Archie Launcher v{cur} is up to date — repaired missing shortcuts."),
        }));
    }
    Ok(json!({
        "status": "ok",
        "message": format!("Archie Launcher v{cur} is up to date — files verified and shortcuts refreshed."),
    }))
}
