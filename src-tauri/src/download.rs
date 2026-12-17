use crate::api;
use crate::config::{now_secs, InstalledGame};
use crate::extract;
use crate::library;
use crate::state::{AppState, DownloadJob};
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

const UA: &str = "AnkerLauncher/0.1.39";

#[derive(Serialize, Clone)]
struct ProgressEvent {
    job_id: String,
    game_id: u32,
    title: String,
    phase: String,
    bytes_done: u64,
    bytes_total: u64,
    speed_bps: f64,
    progress: f64,
    paused: bool,
    message: Option<String>,
}

enum JobError {
    Cancelled,
    Message(String),
}

impl From<String> for JobError {
    fn from(s: String) -> Self {
        JobError::Message(s)
    }
}

fn emit(app: &AppHandle, job: &DownloadJob, phase: &str, done: u64, total: u64, speed: f64, progress: f64, paused: bool, message: Option<String>) {
    let title = job.title.lock().map(|t| t.clone()).unwrap_or_else(|_| "Game".to_string());
    let _ = app.emit(
        "download://progress",
        ProgressEvent {
            job_id: job.id.clone(),
            game_id: job.game_id,
            title,
            phase: phase.to_string(),
            bytes_done: done,
            bytes_total: total,
            speed_bps: speed,
            progress,
            paused,
            message,
        },
    );
}

pub fn spawn_download(app: AppHandle, state: AppState, game_id: u32) -> Result<String, String> {
    if state.config.lock().unwrap().library_root_ready().is_none() {
        return Err("Choose an existing games folder before installing AnkerGames titles.".to_string());
    }
    if state.session.lock().unwrap().is_none() {
        return Err("Sign in to AnkerGames to download games.".to_string());
    }
    let mut jobs = state.jobs.lock().unwrap();
    if let Some(existing) = jobs.values().find(|j| j.game_id == game_id && !j.cancelled.load(Ordering::Relaxed)) {
        return Ok(existing.id.clone());
    }
    let id = format!("job-{game_id}-{}", now_secs());
    let job = Arc::new(DownloadJob {
        id: id.clone(),
        game_id,
        title: Mutex::new("Game".to_string()),
        part: Mutex::new(None),
        paused: AtomicBool::new(false),
        cancelled: AtomicBool::new(false),
        bytes_done: AtomicU64::new(0),
        bytes_total: AtomicU64::new(0),
    });
    jobs.insert(id.clone(), job.clone());
    drop(jobs);

    let job_for_task = job.clone();
    tauri::async_runtime::spawn(async move {
        let result = run_job(&app, &state, &job_for_task).await;
        match result {
            Ok(()) => {}
            Err(err) => {
                let part_cleanup = { job_for_task.part.lock().unwrap().clone() };
                if let Some(part) = part_cleanup {
                    let _ = tokio::fs::remove_file(part).await;
                }
                let done = job_for_task.bytes_done.load(Ordering::Relaxed);
                let total = job_for_task.bytes_total.load(Ordering::Relaxed);
                let progress = if total > 0 { done as f64 / total as f64 * 100.0 } else { 0.0 };
                match err {
                    JobError::Cancelled => emit(&app, &job_for_task, "cancelled", done, total, 0.0, progress, false, Some("Download cancelled.".to_string())),
                    JobError::Message(msg) => emit(&app, &job_for_task, "error", done, total, 0.0, progress, false, Some(msg)),
                }
            }
        }
        state.jobs.lock().unwrap().remove(&job_for_task.id);
    });
    Ok(id)
}

async fn run_job(app: &AppHandle, state: &AppState, job: &Arc<DownloadJob>) -> Result<(), JobError> {
    emit(app, job, "preparing", 0, 0, 0.0, 0.0, false, Some("Fetching game details...".to_string()));
    let detail = api::get_game_detail(state, job.game_id).await?;
    let title = detail.get("title").and_then(serde_json::Value::as_str).unwrap_or("Game").to_string();
    if !extract::is_seven_zip_installed() {
        return Err(JobError::Message(format!(
            "7-Zip is needed to install {title}. Install 7-Zip (7-zip.org), then try again."
        )));
    }
    let slug = detail.get("slug").and_then(serde_json::Value::as_str).unwrap_or("game").to_string();
    let poster = detail.get("poster").and_then(serde_json::Value::as_str).map(String::from);
    let cover = detail
        .get("cover")
        .and_then(serde_json::Value::as_str)
        .map(String::from)
        .or_else(|| poster.clone());
    let size_gb = detail.get("size_gb").and_then(serde_json::Value::as_f64).unwrap_or(0.0);
    *job.title.lock().unwrap() = title.clone();

    let files = detail.get("files").and_then(serde_json::Value::as_array).cloned().unwrap_or_default();
    let file = select_download_file(&files)
        .ok_or_else(|| JobError::Message(format!("AnkerGames has no downloadable file for {title}.")))?;
    let file_id = file.get("id").and_then(serde_json::Value::as_u64).unwrap_or(0) as u32;
    if file_id == 0 {
        return Err(JobError::Message("AnkerGames didn't return a valid file id for this game.".to_string()));
    }

    emit(app, job, "authorizing", 0, 0, 0.0, 0.0, false, Some("Waiting for AnkerGames to authorise the download...".to_string()));
    let auth = api::authorize_download(state, file_id).await?;
    let url = auth.get("url").and_then(serde_json::Value::as_str).unwrap_or_default().to_string();
    if url.is_empty() {
        return Err(JobError::Message("AnkerGames didn't return a download link.".to_string()));
    }
    let connections = auth
        .pointer("/transfer/connections")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(4)
        .clamp(1, 8) as usize;
    let expected_sha = auth
        .pointer("/file/sha256")
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
        .or_else(|| {
            file.get("sha256")
                .and_then(serde_json::Value::as_str)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_ascii_lowercase())
        });

    // Probe the tunnel URL to discover the file name, total size and range support.
    let probe = state
        .http
        .get(&url)
        .header("Range", "bytes=0-0")
        .header("User-Agent", UA)
        .timeout(Duration::from_secs(25))
        .send()
        .await
        .map_err(|e| format!("Could not reach the download host: {e}"))?;
    let probe_status = probe.status();
    if !(probe_status.is_success() || probe_status.as_u16() == 206) {
        return Err(JobError::Message(format!("The download host refused the file (HTTP {}).", probe_status.as_u16())));
    }
    let range_supported = probe_status.as_u16() == 206;
    let total = probe
        .headers()
        .get("content-range")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.rsplit('/').next())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .or_else(|| probe.headers().get("content-length").and_then(|h| h.to_str().ok()).and_then(|s| s.trim().parse::<u64>().ok()))
        .unwrap_or(0);
    let filename = probe
        .headers()
        .get("content-disposition")
        .and_then(|h| h.to_str().ok())
        .and_then(parse_filename)
        .unwrap_or_else(|| format!("{}.zip", sanitize_filename(&slug)));
    let _ = probe.bytes().await;
    if total == 0 {
        return Err(JobError::Message("The download host did not report a file size. Try again shortly.".to_string()));
    }
    job.bytes_total.store(total, Ordering::Relaxed);

    let library_root = state
        .config
        .lock()
        .unwrap()
        .library_root_ready()
        .ok_or_else(|| JobError::Message("Your games folder is missing. Choose it again in Settings.".to_string()))?;
    // Hidden working folder inside the user-selected folder; archives are deleted after install.
    let dl_dir = library_root.join(".archie").join("downloads").join(file_id.to_string());
    tokio::fs::create_dir_all(&dl_dir).await.map_err(|e| format!("Could not create the downloads folder: {e}"))?;
    let archive_path = dl_dir.join(&filename);
    let part_path = dl_dir.join(format!("{filename}.part"));
    *job.part.lock().unwrap() = Some(part_path.clone());
    let _ = tokio::fs::remove_file(&part_path).await;
    {
        let f = tokio::fs::File::create(&part_path).await.map_err(|e| format!("Could not create the download file: {e}"))?;
        f.set_len(total).await.map_err(|e| format!("Could not reserve disk space for the download: {e}"))?;
    }

    emit(app, job, "downloading", 0, total, 0.0, 0.0, false, None);
    let downloaded = Arc::new(AtomicU64::new(0));
    let started = Instant::now();

    if range_supported && connections > 1 {
        let mut handles = Vec::new();
        let chunk = (total + connections as u64 - 1) / connections as u64;
        for i in 0..connections {
            let start = i as u64 * chunk;
            if start >= total {
                break;
            }
            let end = (start + chunk).min(total) - 1;
            let client = state.http.clone();
            let url_c = url.clone();
            let part_c = part_path.clone();
            let dl = downloaded.clone();
            let job_c = Arc::clone(job);
            handles.push(tokio::spawn(async move {
                download_range(&client, &url_c, &part_c, start, end, dl, job_c).await
            }));
        }
        let all = async move {
            let mut first_err: Option<String> = None;
            for h in handles {
                match h.await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => {
                        if first_err.is_none() {
                            first_err = Some(e);
                        }
                    }
                    Err(e) => {
                        if first_err.is_none() {
                            first_err = Some(format!("Download task failed: {e}"));
                        }
                    }
                }
            }
            match first_err {
                Some(e) => Err(e),
                None => Ok(()),
            }
        };
        tokio::pin!(all);
        let mut last_done = 0u64;
        let mut last_tick = Instant::now();
        loop {
            tokio::select! {
                res = &mut all => {
                    res?;
                    break;
                }
                _ = tokio::time::sleep(Duration::from_millis(200)) => {
                    let done = downloaded.load(Ordering::Relaxed);
                    let dt = last_tick.elapsed().as_secs_f64().max(0.001);
                    let speed = (done.saturating_sub(last_done)) as f64 / dt;
                    last_done = done;
                    last_tick = Instant::now();
                    job.bytes_done.store(done, Ordering::Relaxed);
                    let paused = job.paused.load(Ordering::Relaxed);
                    let pct = (done as f64 / total as f64 * 100.0).min(100.0);
                    emit(app, job, "downloading", done, total, if paused { 0.0 } else { speed }, pct, paused, None);
                }
            }
        }
    } else {
        let job_c = Arc::clone(job);
        let dl = downloaded.clone();
        let part_c = part_path.clone();
        let download = download_stream(&state.http, &url, &part_c, dl, job_c);
        tokio::pin!(download);
        let mut last_done = 0u64;
        let mut last_tick = Instant::now();
        loop {
            tokio::select! {
                res = &mut download => {
                    res?;
                    break;
                }
                _ = tokio::time::sleep(Duration::from_millis(200)) => {
                    let done = downloaded.load(Ordering::Relaxed);
                    let dt = last_tick.elapsed().as_secs_f64().max(0.001);
                    let speed = (done.saturating_sub(last_done)) as f64 / dt;
                    last_done = done;
                    last_tick = Instant::now();
                    job.bytes_done.store(done, Ordering::Relaxed);
                    let paused = job.paused.load(Ordering::Relaxed);
                    let pct = (done as f64 / total as f64 * 100.0).min(100.0);
                    emit(app, job, "downloading", done, total, if paused { 0.0 } else { speed }, pct, paused, None);
                }
            }
        }
    }

    if job.cancelled.load(Ordering::Relaxed) {
        return Err(JobError::Cancelled);
    }
    let final_done = downloaded.load(Ordering::Relaxed);
    if final_done < total {
        return Err(JobError::Message(format!("The download ended early ({final_done} of {total} bytes). Try again.")));
    }
    job.bytes_done.store(total, Ordering::Relaxed);

    if let Some(sha) = expected_sha {
        emit(app, job, "verifying", total, total, 0.0, 99.0, false, Some("Verifying archive...".to_string()));
        let part_check = part_path.clone();
        let actual = tauri::async_runtime::spawn_blocking(move || sha256_file(&part_check)).await.map_err(|e| JobError::Message(format!("Verification task failed: {e}")))?;
        let actual = actual?;
        if actual != sha {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(JobError::Message("The downloaded file didn't match AnkerGames's checksum. Please download it again.".to_string()));
        }
    }

    if tokio::fs::try_exists(&archive_path).await.unwrap_or(false) {
        let _ = tokio::fs::remove_file(&archive_path).await;
    }
    tokio::fs::rename(&part_path, &archive_path)
        .await
        .map_err(|e| format!("Could not finish the download: {e}"))?;
    *job.part.lock().unwrap() = None;

    emit(app, job, "extracting", total, total, 0.0, 99.0, false, Some("Extracting files with 7-Zip...".to_string()));
    let safe_title = sanitize_filename(&title);
    // Install directly into the folder the user pointed at — no extra wrapper folder.
    let dest = library_root.join(format!("{safe_title}-{}", job.game_id));
    if tokio::fs::try_exists(&dest).await.unwrap_or(false) {
        if dest.join(library::MANIFEST).is_file() {
            let dest_c = dest.clone();
            tauri::async_runtime::spawn_blocking(move || std::fs::remove_dir_all(dest_c))
                .await
                .map_err(|e| format!("Could not prepare the game folder: {e}"))?
                .map_err(|e| format!("Could not prepare the game folder: {e}"))?;
        } else {
            return Err(JobError::Message(format!(
                "A folder named \"{}\" already exists in your games folder. Rename or remove it, then try again.",
                dest.file_name().and_then(|n| n.to_str()).unwrap_or("game")
            )));
        }
    }
    let archive_c = archive_path.clone();
    let dest_c = dest.clone();
    let extract_res = tauri::async_runtime::spawn_blocking(move || extract::extract_archive(&archive_c, &dest_c))
        .await
        .map_err(|e| JobError::Message(format!("Extraction task failed: {e}")))?;
    if let Err(e) = extract_res {
        let _ = tokio::fs::remove_dir_all(&dest).await;
        return Err(JobError::Message(e));
    }

    emit(app, job, "finalizing", total, total, 0.0, 99.5, false, Some("Finishing installation...".to_string()));
    let preferred = preferred_executable(&detail);
    let exe_abs = match extract::find_executable(&dest, &title, preferred.as_deref()) {
        Some(p) => p,
        None => {
            let summary = extract::summarize_dir(&dest);
            let _ = tokio::fs::remove_dir_all(&dest).await;
            return Err(JobError::Message(format!(
                "{title} was extracted with 7-Zip, but no runnable .exe or launcher script was found. Extracted: {summary}. This archive may use an unusual layout - try adding the game manually or check for a newer release."
            )));
        }
    };
    let relative_exe = exe_abs.strip_prefix(&dest).map(|p| p.to_path_buf()).unwrap_or(exe_abs);
    let size_bytes = if size_gb > 0.0 { (size_gb * 1e9) as u64 } else { total };
    let entry = InstalledGame {
        id: job.game_id,
        title: title.clone(),
        slug: slug.clone(),
        root: dest.to_string_lossy().to_string(),
        executable: relative_exe.to_string_lossy().to_string(),
        poster,
        cover,
        size_bytes,
        installed_at: now_secs(),
        last_played_at: None,
        playtime_minutes: 0,
        file_id,
    };
    library::write_manifest(&dest, &entry)?;
    let delete_archive = {
        let mut cfg = state.config.lock().unwrap();
        cfg.installed.retain(|g| g.id != job.game_id);
        cfg.installed.push(entry);
        let del = cfg.setting_bool("deleteArchive", true);
        cfg.save()?;
        del
    };
    if delete_archive {
        let _ = tokio::fs::remove_file(&archive_path).await;
        if let Some(parent) = archive_path.parent() {
            let _ = tokio::fs::remove_dir(parent).await;
            if let Some(archie_dir) = parent.parent() {
                let _ = tokio::fs::remove_dir(archie_dir).await;
                if let Some(archie_root) = archie_dir.parent() {
                    let _ = tokio::fs::remove_dir(archie_root).await;
                }
            }
        }
    }
    let elapsed = started.elapsed();
    let _ = elapsed;
    emit(app, job, "done", total, total, 0.0, 100.0, false, Some("Installed".to_string()));
    Ok(())
}

async fn download_range(
    client: &reqwest::Client,
    url: &str,
    part: &Path,
    start: u64,
    end: u64,
    downloaded: Arc<AtomicU64>,
    job: Arc<DownloadJob>,
) -> Result<(), String> {
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .open(part)
        .await
        .map_err(|e| format!("Could not open the download file: {e}"))?;
    file.seek(std::io::SeekFrom::Start(start)).await.map_err(|e| format!("Could not seek download file: {e}"))?;
    let resp = client
        .get(url)
        .header("Range", format!("bytes={start}-{end}"))
        .header("User-Agent", UA)
        .send()
        .await
        .map_err(|e| format!("Download connection failed: {e}"))?;
    if resp.status().as_u16() != 206 {
        return Err(format!("Download host returned HTTP {} for a range request.", resp.status().as_u16()));
    }
    let mut stream = resp.bytes_stream();
    while let Some(item) = stream.next().await {
        loop {
            if job.cancelled.load(Ordering::Relaxed) {
                return Err("__cancelled__".to_string());
            }
            if job.paused.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(120)).await;
            } else {
                break;
            }
        }
        let bytes = item.map_err(|e| format!("Download connection failed: {e}"))?;
        file.write_all(&bytes).await.map_err(|e| format!("Could not write the download: {e}"))?;
        downloaded.fetch_add(bytes.len() as u64, Ordering::Relaxed);
    }
    Ok(())
}

async fn download_stream(
    client: &reqwest::Client,
    url: &str,
    part: &Path,
    downloaded: Arc<AtomicU64>,
    job: Arc<DownloadJob>,
) -> Result<(), String> {
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(part)
        .await
        .map_err(|e| format!("Could not open the download file: {e}"))?;
    let resp = client.get(url).header("User-Agent", UA).send().await.map_err(|e| format!("Download connection failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Download host returned HTTP {}.", resp.status().as_u16()));
    }
    let mut stream = resp.bytes_stream();
    while let Some(item) = stream.next().await {
        loop {
            if job.cancelled.load(Ordering::Relaxed) {
                return Err("__cancelled__".to_string());
            }
            if job.paused.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(120)).await;
            } else {
                break;
            }
        }
        let bytes = item.map_err(|e| format!("Download connection failed: {e}"))?;
        file.write_all(&bytes).await.map_err(|e| format!("Could not write the download: {e}"))?;
        downloaded.fetch_add(bytes.len() as u64, Ordering::Relaxed);
    }
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("Could not open archive for verification: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 1024 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| format!("Could not read archive for verification: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Pick the main game archive. AnkerGames lists extras such as "Online Fix" as separate
/// direct files too (and sometimes puts them first, e.g. BeamNG.drive) — never download those
/// as the game itself.
fn select_download_file(files: &[Value]) -> Option<&Value> {
    let score = |f: &Value| -> i32 {
        let kind = f.get("kind").and_then(Value::as_str).unwrap_or("");
        let artifact = f.get("artifact_type").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
        let label = f.get("label").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
        let mut s = 0;
        if kind == "direct" {
            s += 10;
        }
        if artifact == "full" {
            s += 100;
        } else if artifact == "online_fix" || label.contains("online fix") {
            s -= 200;
        }
        if label == "direct" {
            s += 40;
        }
        if f.get("sha256").and_then(Value::as_str).map(|v| !v.is_empty()).unwrap_or(false) {
            s += 5;
        }
        s
    };
    files
        .iter()
        .filter(|f| f.get("kind").and_then(Value::as_str) == Some("direct"))
        .max_by_key(|f| score(f))
        .or_else(|| files.iter().find(|f| f.get("kind").and_then(Value::as_str) == Some("direct")))
        .or_else(|| files.first())
}

/// The launcher metadata often names the main executable (or launcher script) — use it to pick
/// the right file when a repack has several executables.
fn preferred_executable(detail: &Value) -> Option<String> {
    let mut out: Option<String> = None;
    if let Some(opts) = detail.get("launch_options") {
        let first = opts.as_array().and_then(|a| a.first()).unwrap_or(opts);
        if let Some(ex) = first.get("executable").and_then(Value::as_str) {
            let t = ex.trim();
            let lower = t.to_ascii_lowercase();
            if lower.ends_with(".exe") || lower.ends_with(".bat") || lower.ends_with(".cmd") {
                out = Some(t.to_string());
            }
        }
    }
    if out.is_none() {
        if let Some(hint) = detail.get("launch_hint").and_then(Value::as_str) {
            for tok in hint.split_whitespace() {
                let cleaned = tok.trim_matches(|c: char| c == ',' || c == ';' || c == '"' || c == '\'' || c == '(' || c == ')');
                let lower = cleaned.to_ascii_lowercase();
                if lower.ends_with(".exe") || lower.ends_with(".bat") || lower.ends_with(".cmd") {
                    out = Some(cleaned.to_string());
                    break;
                }
            }
        }
    }
    out
}

fn parse_filename(disposition: &str) -> Option<String> {
    // Prefer RFC 5987 filename*=UTF-8''...
    for part in disposition.split(';') {
        let p = part.trim();
        if let Some(rest) = p.strip_prefix("filename*=") {
            let value = rest.splitn(2, "''").nth(1).unwrap_or(rest).trim_matches('"');
            let decoded = percent_decode(value);
            if !decoded.is_empty() {
                return Some(sanitize_filename(&decoded));
            }
        }
    }
    for part in disposition.split(';') {
        let p = part.trim();
        if let Some(rest) = p.strip_prefix("filename=") {
            let value = rest.trim().trim_matches('"');
            if !value.is_empty() {
                return Some(sanitize_filename(&percent_decode(value)));
            }
        }
    }
    None
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex_str, 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

pub fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') { '_' } else { c })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches('.').trim();
    if trimmed.is_empty() {
        "game".to_string()
    } else {
        trimmed.chars().take(120).collect()
    }
}

pub fn set_paused(state: &AppState, job_id: &str, paused: bool) -> Result<(), String> {
    let jobs = state.jobs.lock().unwrap();
    let job = jobs.get(job_id).ok_or_else(|| "That download has already finished.".to_string())?;
    job.paused.store(paused, Ordering::Relaxed);
    Ok(())
}

pub fn cancel(state: &AppState, job_id: &str) -> Result<(), String> {
    let jobs = state.jobs.lock().unwrap();
    let job = jobs.get(job_id).ok_or_else(|| "That download has already finished.".to_string())?;
    job.cancelled.store(true, Ordering::Relaxed);
    Ok(())
}

