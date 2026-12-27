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
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

const UA: &str = "AnkerLauncher/0.1.39";
/// How many times a single connection retries a transient failure (5xx, 429, dropped socket,
/// stalled read) before giving up and letting the job-level fallback take over.
const MAX_TRANSIENT_ATTEMPTS: u32 = 6;
/// Upper bound on full restart/fallback attempts for one download job.
const MAX_JOB_RECOVERIES: u32 = 8;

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

/// Outcome of a range/stream worker. Transient host errors are retried inside the worker;
/// anything that comes back out here needs a job-level reaction (fresh link, single connection,
/// or a non-range stream).
#[derive(Debug)]
enum RangeError {
    Cancelled,
    LinkExpired(u16),
    RangeIgnored,
    Transient(String),
    Fatal(String),
}

fn is_transient_status(code: u16) -> bool {
    code == 408 || code == 425 || code == 429 || (500..=599).contains(&code)
}

fn is_expired_status(code: u16) -> bool {
    matches!(code, 401 | 403 | 404 | 410)
}

fn parse_retry_after(resp: &reqwest::Response) -> Option<Duration> {
    let raw = resp.headers().get("retry-after")?.to_str().ok()?.trim();
    let secs = raw.parse::<u64>().ok()?;
    Some(Duration::from_secs(secs.min(30)))
}

/// Exponential backoff (0.7s, 1.4s, 2.8s, … up to 15s), honouring a server Retry-After.
fn retry_delay(failures: u32, retry_after: Option<Duration>) -> Duration {
    let base_ms = 700u64.saturating_mul(1u64 << failures.saturating_sub(1).min(5));
    let backoff = Duration::from_millis(base_ms).min(Duration::from_secs(15));
    let retry = retry_after.unwrap_or(Duration::ZERO).min(Duration::from_secs(30));
    backoff.max(retry)
}

fn set_retry_hint(job: &DownloadJob, message: String, delay: Duration) {
    *job.retry_hint.lock().unwrap() = Some((message, Instant::now() + delay + Duration::from_millis(400)));
}

fn retry_hint(job: &DownloadJob) -> Option<String> {
    let guard = job.retry_hint.lock().unwrap();
    match guard.as_ref() {
        Some((msg, until)) if Instant::now() < *until => Some(msg.clone()),
        _ => None,
    }
}

async fn wait_while_paused(job: &DownloadJob) -> Result<(), RangeError> {
    loop {
        if job.cancelled.load(Ordering::Relaxed) {
            return Err(RangeError::Cancelled);
        }
        if job.paused.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(120)).await;
        } else {
            return Ok(());
        }
    }
}

async fn wait_retry(job: &DownloadJob, delay: Duration) -> Result<(), RangeError> {
    let deadline = Instant::now() + delay;
    loop {
        if job.cancelled.load(Ordering::Relaxed) {
            return Err(RangeError::Cancelled);
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(());
        }
        tokio::time::sleep((deadline - now).min(Duration::from_millis(150))).await;
    }
}

fn emit_progress(app: &AppHandle, job: &DownloadJob, downloaded: &AtomicU64, total: u64, speed: f64) {
    let done = downloaded.load(Ordering::Relaxed);
    let paused = job.paused.load(Ordering::Relaxed);
    let pct = if total > 0 { (done as f64 / total as f64 * 100.0).min(100.0) } else { 0.0 };
    if let Some(msg) = retry_hint(job) {
        emit(app, job, "retrying", done, total, 0.0, pct, paused, Some(msg));
    } else {
        emit(app, job, "downloading", done, total, if paused { 0.0 } else { speed }, pct, paused, None);
    }
}

fn content_range_start(value: &str) -> Option<u64> {
    let v = value.trim();
    let rest = v.strip_prefix("bytes ").or_else(|| v.strip_prefix("BYTES "))?;
    rest.split('-').next()?.trim().parse::<u64>().ok()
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
        retry_hint: Mutex::new(None),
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
    // A 5xx/429 here is usually the file host being busy, so retry briefly instead of failing.
    let mut probe = None;
    let mut last_probe_error = String::new();
    for attempt in 0..4u32 {
        match state
            .http
            .get(&url)
            .header("Range", "bytes=0-0")
            .header("User-Agent", UA)
            .header("Accept-Encoding", "identity")
            .timeout(Duration::from_secs(25))
            .send()
            .await
        {
            Ok(resp) => {
                let code = resp.status().as_u16();
                if is_transient_status(code) && attempt < 3 {
                    last_probe_error = format!("HTTP {code}");
                    let delay = retry_delay(attempt + 1, parse_retry_after(&resp));
                    emit(
                        app,
                        job,
                        "retrying",
                        0,
                        0,
                        0.0,
                        0.0,
                        false,
                        Some(format!("Download host is busy (HTTP {code}) — retrying in {}s…", delay.as_secs().max(1))),
                    );
                    drop(resp);
                    tokio::time::sleep(delay).await;
                    continue;
                }
                probe = Some(resp);
                break;
            }
            Err(e) => {
                last_probe_error = e.to_string();
                if attempt < 3 {
                    let delay = retry_delay(attempt + 1, None);
                    emit(
                        app,
                        job,
                        "retrying",
                        0,
                        0,
                        0.0,
                        0.0,
                        false,
                        Some(format!("Download host connection failed — retrying in {}s…", delay.as_secs().max(1))),
                    );
                    tokio::time::sleep(delay).await;
                    continue;
                }
            }
        }
    }
    let probe = probe.ok_or_else(|| {
        JobError::Message(format!("Could not reach the download host ({last_probe_error}). Try again shortly."))
    })?;
    let probe_status = probe.status();
    if !(probe_status.is_success() || probe_status.as_u16() == 206) {
        let code = probe_status.as_u16();
        let msg = if is_transient_status(code) {
            format!("The download host is temporarily unavailable (HTTP {code}). Try again in a moment.")
        } else {
            format!("The download host refused the file (HTTP {code}).")
        };
        return Err(JobError::Message(msg));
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
    // Never read the probe body: if Range was ignored it would be the entire archive.
    drop(probe);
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

    let mut active_url = url.clone();
    let mut range_supported = range_supported;
    let mut active_connections = if range_supported { connections.max(1) } else { 1 };
    let mut force_single = !range_supported;
    let mut reauth_used = 0u32;
    let mut recoveries = 0u32;

    let download_result: Result<(), JobError> = loop {
        if job.cancelled.load(Ordering::Relaxed) {
            break Err(JobError::Cancelled);
        }
        // Each fresh attempt rewrites the .part file from byte 0. Transient host errors are
        // retried inside the workers (resuming from the current byte) and never get here.
        downloaded.store(0, Ordering::Relaxed);
        job.bytes_done.store(0, Ordering::Relaxed);
        {
            let f = tokio::fs::OpenOptions::new()
                .write(true)
                .open(&part_path)
                .await
                .map_err(|e| JobError::Message(format!("Could not prepare the download file: {e}")))?;
            f.set_len(total)
                .await
                .map_err(|e| JobError::Message(format!("Could not reserve disk space for the download: {e}")))?;
        }

        let attempt = if range_supported && !force_single && active_connections > 1 {
            let chunk = (total + active_connections as u64 - 1) / active_connections as u64;
            let mut segments = Vec::new();
            for i in 0..active_connections {
                let start = i as u64 * chunk;
                if start >= total {
                    break;
                }
                segments.push((start, (start + chunk).min(total) - 1));
            }
            download_ranges(
                app,
                &state.http,
                &active_url,
                &part_path,
                total,
                segments,
                downloaded.clone(),
                Arc::clone(job),
            )
            .await
        } else if range_supported {
            download_ranges(
                app,
                &state.http,
                &active_url,
                &part_path,
                total,
                vec![(0, total - 1)],
                downloaded.clone(),
                Arc::clone(job),
            )
            .await
        } else {
            download_plain(
                app,
                &state.http,
                &active_url,
                &part_path,
                total,
                downloaded.clone(),
                Arc::clone(job),
            )
            .await
        };

        match attempt {
            Ok(()) => break Ok(()),
            Err(RangeError::Cancelled) => break Err(JobError::Cancelled),
            Err(RangeError::RangeIgnored) => {
                recoveries += 1;
                if recoveries > MAX_JOB_RECOVERIES {
                    break Err(JobError::Message("The download host kept ignoring byte-range requests.".to_string()));
                }
                range_supported = false;
                force_single = true;
                emit(
                    app,
                    job,
                    "retrying",
                    0,
                    total,
                    0.0,
                    0.0,
                    false,
                    Some("Download host doesn't support resuming — restarting as a single stream…".to_string()),
                );
                continue;
            }
            Err(RangeError::LinkExpired(code)) => {
                recoveries += 1;
                if reauth_used >= 2 || recoveries > MAX_JOB_RECOVERIES {
                    break Err(JobError::Message(format!("AnkerGames's download link expired (HTTP {code}). Please try again.")));
                }
                reauth_used += 1;
                // A fresh authorisation replaces the expired/one-use link. On the second expiry
                // drop to a single connection so one-time links are consumed by one request.
                if reauth_used >= 2 {
                    force_single = true;
                    active_connections = 1;
                }
                emit(app, job, "authorizing", 0, 0, 0.0, 0.0, false, Some("Download link expired — requesting a fresh link…".to_string()));
                match api::authorize_download(state, file_id).await {
                    Ok(fresh) => {
                        if let Some(fresh_url) = fresh.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) {
                            active_url = fresh_url.to_string();
                        } else {
                            break Err(JobError::Message("AnkerGames didn't return a fresh download link.".to_string()));
                        }
                        if let Some(c) = fresh.pointer("/transfer/connections").and_then(Value::as_u64) {
                            let c = c.clamp(1, 8) as usize;
                            active_connections = if force_single { 1 } else { active_connections.min(c) };
                        }
                        continue;
                    }
                    Err(e) => break Err(JobError::Message(e)),
                }
            }
            Err(RangeError::Transient(msg)) => {
                recoveries += 1;
                if recoveries > MAX_JOB_RECOVERIES {
                    break Err(JobError::Message(msg));
                }
                if !force_single && active_connections > 1 {
                    // Parallel range requests can trigger 503/429 on hosts with a low concurrency
                    // allowance. Back off to one connection and resume from the start.
                    force_single = true;
                    active_connections = 1;
                    emit(
                        app,
                        job,
                        "retrying",
                        0,
                        total,
                        0.0,
                        0.0,
                        false,
                        Some("Download host is busy — retrying with a single connection…".to_string()),
                    );
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    continue;
                }
                if reauth_used < 2 {
                    // A fresh link may be routed to a healthy host; try that before giving up.
                    reauth_used += 1;
                    emit(
                        app,
                        job,
                        "authorizing",
                        0,
                        0,
                        0.0,
                        0.0,
                        false,
                        Some("Download host is busy — requesting a fresh download link…".to_string()),
                    );
                    if let Ok(fresh) = api::authorize_download(state, file_id).await {
                        if let Some(fresh_url) = fresh.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) {
                            active_url = fresh_url.to_string();
                            tokio::time::sleep(Duration::from_secs(2)).await;
                            continue;
                        }
                    }
                }
                break Err(JobError::Message(msg));
            }
            Err(RangeError::Fatal(msg)) => break Err(JobError::Message(msg)),
        }
    };
    *job.retry_hint.lock().unwrap() = None;
    download_result?;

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

/// Runs one or more inclusive byte-range segments in parallel while emitting progress from a
/// single coordinator. Any worker that fails after its own retries aborts the rest and returns
/// the error so the job can fall back (single connection, fresh link, or plain stream).
async fn download_ranges(
    app: &AppHandle,
    client: &reqwest::Client,
    url: &str,
    part: &Path,
    total: u64,
    segments: Vec<(u64, u64)>,
    downloaded: Arc<AtomicU64>,
    job: Arc<DownloadJob>,
) -> Result<(), RangeError> {
    let mut set = tokio::task::JoinSet::new();
    for (start, end) in segments {
        let client = client.clone();
        let url = url.to_string();
        let part = part.to_path_buf();
        let dl = downloaded.clone();
        let job_c = job.clone();
        set.spawn(async move { download_range(&client, &url, &part, start, end, dl, job_c).await });
    }

    let mut last_done = 0u64;
    let mut last_tick = Instant::now();
    loop {
        tokio::select! {
            joined = set.join_next() => {
                match joined {
                    None => return Ok(()),
                    Some(Ok(Ok(()))) => continue,
                    Some(Ok(Err(err))) => {
                        set.abort_all();
                        while set.join_next().await.is_some() {}
                        return Err(err);
                    }
                    Some(Err(e)) if e.is_cancelled() => continue,
                    Some(Err(e)) => {
                        set.abort_all();
                        while set.join_next().await.is_some() {}
                        return Err(RangeError::Fatal(format!("Download task failed: {e}")));
                    }
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(200)) => {
                if job.cancelled.load(Ordering::Relaxed) {
                    set.abort_all();
                    while set.join_next().await.is_some() {}
                    return Err(RangeError::Cancelled);
                }
                let done = downloaded.load(Ordering::Relaxed);
                let dt = last_tick.elapsed().as_secs_f64().max(0.001);
                let speed = (done.saturating_sub(last_done)) as f64 / dt;
                last_done = done;
                last_tick = Instant::now();
                job.bytes_done.store(done, Ordering::Relaxed);
                emit_progress(app, &job, &downloaded, total, speed);
            }
        }
    }
}

/// Downloads one inclusive byte range of the archive. Transient failures (503/429/5xx, dropped
/// connections, stalled reads, short responses) are retried with exponential backoff and resume
/// from the last byte written, so a busy download host no longer kills the whole install.
async fn download_range(
    client: &reqwest::Client,
    url: &str,
    part: &Path,
    start: u64,
    end: u64,
    downloaded: Arc<AtomicU64>,
    job: Arc<DownloadJob>,
) -> Result<(), RangeError> {
    let mut pos = start;
    let mut failures: u32 = 0;
    loop {
        wait_while_paused(&job).await?;
        let resp = match client
            .get(url)
            .header("Range", format!("bytes={pos}-{end}"))
            .header("User-Agent", UA)
            .header("Accept-Encoding", "identity")
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                failures += 1;
                let detail = format!("Download connection failed: {e}");
                if failures >= MAX_TRANSIENT_ATTEMPTS {
                    return Err(RangeError::Transient(format!(
                        "The download host kept dropping the connection ({detail} — gave up after {failures} attempts)."
                    )));
                }
                let delay = retry_delay(failures, None);
                let msg = format!(
                    "Download connection dropped — retrying in {}s (attempt {}/{})…",
                    delay.as_secs().max(1),
                    failures + 1,
                    MAX_TRANSIENT_ATTEMPTS
                );
                set_retry_hint(&job, msg, delay);
                wait_retry(&job, delay).await?;
                continue;
            }
        };
        let status = resp.status().as_u16();
        if status == 206 {
            if let Some(cr) = resp.headers().get("content-range").and_then(|h| h.to_str().ok()) {
                if let Some(rstart) = content_range_start(cr) {
                    if rstart != pos {
                        // Host answered with a different range than requested; restart cleanly.
                        return Err(RangeError::RangeIgnored);
                    }
                }
            }
            let mut file = tokio::fs::OpenOptions::new()
                .write(true)
                .open(part)
                .await
                .map_err(|e| RangeError::Fatal(format!("Could not open the download file: {e}")))?;
            file.seek(std::io::SeekFrom::Start(pos))
                .await
                .map_err(|e| RangeError::Fatal(format!("Could not seek download file: {e}")))?;
            let mut stream = resp.bytes_stream();
            let mut failure: Option<String> = None;
            while pos <= end {
                let item = tokio::select! {
                    item = stream.next() => item,
                    _ = tokio::time::sleep(Duration::from_millis(250)) => {
                        if job.cancelled.load(Ordering::Relaxed) {
                            return Err(RangeError::Cancelled);
                        }
                        continue;
                    }
                };
                match item {
                    Some(Ok(bytes)) => {
                        if bytes.is_empty() {
                            continue;
                        }
                        wait_while_paused(&job).await?;
                        let remaining = end - pos + 1;
                        let take = (bytes.len() as u64).min(remaining) as usize;
                        if take > 0 {
                            file.write_all(&bytes[..take])
                                .await
                                .map_err(|e| RangeError::Fatal(format!("Could not write the download: {e}")))?;
                            pos += take as u64;
                            downloaded.fetch_add(take as u64, Ordering::Relaxed);
                            failures = 0;
                        }
                    }
                    Some(Err(e)) => {
                        failure = Some(format!("Download connection failed: {e}"));
                        break;
                    }
                    None => {
                        if pos <= end {
                            failure = Some("The download connection closed early".to_string());
                        }
                        break;
                    }
                }
            }
            if let Some(detail) = failure {
                failures += 1;
                if failures >= MAX_TRANSIENT_ATTEMPTS {
                    return Err(RangeError::Transient(format!(
                        "The download host kept failing mid-transfer ({detail} — gave up after {failures} attempts)."
                    )));
                }
                let delay = retry_delay(failures, None);
                let msg = format!(
                    "Download connection dropped at {} MB — retrying in {}s (attempt {}/{})…",
                    pos / 1_000_000,
                    delay.as_secs().max(1),
                    failures + 1,
                    MAX_TRANSIENT_ATTEMPTS
                );
                set_retry_hint(&job, msg, delay);
                wait_retry(&job, delay).await?;
                continue;
            }
            if pos > end {
                return Ok(());
            }
            continue;
        }
        if status == 200 {
            // Range was ignored: the body would be the whole file from byte 0.
            return Err(RangeError::RangeIgnored);
        }
        if is_expired_status(status) {
            return Err(RangeError::LinkExpired(status));
        }
        if is_transient_status(status) {
            failures += 1;
            let retry_after = parse_retry_after(&resp);
            if failures >= MAX_TRANSIENT_ATTEMPTS {
                return Err(RangeError::Transient(format!(
                    "Download host returned HTTP {status} for a range request (gave up after {failures} attempts)."
                )));
            }
            let delay = retry_delay(failures, retry_after);
            let msg = format!(
                "Download host was busy (HTTP {status}) — retrying in {}s (attempt {}/{})…",
                delay.as_secs().max(1),
                failures + 1,
                MAX_TRANSIENT_ATTEMPTS
            );
            drop(resp);
            set_retry_hint(&job, msg, delay);
            wait_retry(&job, delay).await?;
            continue;
        }
        return Err(RangeError::Fatal(format!("Download host returned HTTP {status} for a range request.")));
    }
}

/// Plain single-stream download for hosts that don't support byte ranges. A dropped connection
/// restarts from byte 0, retrying transient host errors with backoff.
async fn download_plain(
    app: &AppHandle,
    client: &reqwest::Client,
    url: &str,
    part: &Path,
    total: u64,
    downloaded: Arc<AtomicU64>,
    job: Arc<DownloadJob>,
) -> Result<(), RangeError> {
    let mut failures: u32 = 0;
    loop {
        wait_while_paused(&job).await?;
        downloaded.store(0, Ordering::Relaxed);
        job.bytes_done.store(0, Ordering::Relaxed);

        let resp = match client
            .get(url)
            .header("User-Agent", UA)
            .header("Accept-Encoding", "identity")
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                failures += 1;
                let detail = format!("Download connection failed: {e}");
                if failures >= MAX_TRANSIENT_ATTEMPTS {
                    return Err(RangeError::Transient(format!(
                        "The download host kept dropping the connection ({detail} — gave up after {failures} attempts)."
                    )));
                }
                let delay = retry_delay(failures, None);
                let msg = format!(
                    "Download connection dropped — retrying in {}s (attempt {}/{})…",
                    delay.as_secs().max(1),
                    failures + 1,
                    MAX_TRANSIENT_ATTEMPTS
                );
                set_retry_hint(&job, msg, delay);
                wait_retry(&job, delay).await?;
                continue;
            }
        };
        let status = resp.status().as_u16();
        if is_expired_status(status) {
            return Err(RangeError::LinkExpired(status));
        }
        if is_transient_status(status) {
            failures += 1;
            let retry_after = parse_retry_after(&resp);
            if failures >= MAX_TRANSIENT_ATTEMPTS {
                return Err(RangeError::Transient(format!(
                    "Download host returned HTTP {status} (gave up after {failures} attempts)."
                )));
            }
            let delay = retry_delay(failures, retry_after);
            let msg = format!(
                "Download host was busy (HTTP {status}) — retrying in {}s (attempt {}/{})…",
                delay.as_secs().max(1),
                failures + 1,
                MAX_TRANSIENT_ATTEMPTS
            );
            drop(resp);
            set_retry_hint(&job, msg, delay);
            wait_retry(&job, delay).await?;
            continue;
        }
        if status != 200 && status != 206 {
            return Err(RangeError::Fatal(format!("Download host returned HTTP {status}.")));
        }

        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(part)
            .await
            .map_err(|e| RangeError::Fatal(format!("Could not open the download file: {e}")))?;
        let mut stream = resp.bytes_stream();
        let mut pos: u64 = 0;
        let mut failure: Option<String> = None;
        let mut last_emit = Instant::now();
        let mut last_done = 0u64;
        let mut last_tick = Instant::now();
        loop {
            let item = tokio::select! {
                item = stream.next() => item,
                _ = tokio::time::sleep(Duration::from_millis(250)) => {
                    if job.cancelled.load(Ordering::Relaxed) {
                        return Err(RangeError::Cancelled);
                    }
                    if last_emit.elapsed().as_millis() >= 200 {
                        let done = downloaded.load(Ordering::Relaxed);
                        let dt = last_tick.elapsed().as_secs_f64().max(0.001);
                        let speed = (done.saturating_sub(last_done)) as f64 / dt;
                        last_done = done;
                        last_tick = Instant::now();
                        last_emit = Instant::now();
                        job.bytes_done.store(done, Ordering::Relaxed);
                        emit_progress(app, &job, &downloaded, total, speed);
                    }
                    continue;
                }
            };
            match item {
                Some(Ok(bytes)) => {
                    if bytes.is_empty() {
                        continue;
                    }
                    wait_while_paused(&job).await?;
                    file.write_all(&bytes)
                        .await
                        .map_err(|e| RangeError::Fatal(format!("Could not write the download: {e}")))?;
                    pos += bytes.len() as u64;
                    downloaded.fetch_add(bytes.len() as u64, Ordering::Relaxed);
                    if last_emit.elapsed().as_millis() >= 200 {
                        let done = downloaded.load(Ordering::Relaxed);
                        let dt = last_tick.elapsed().as_secs_f64().max(0.001);
                        let speed = (done.saturating_sub(last_done)) as f64 / dt;
                        last_done = done;
                        last_tick = Instant::now();
                        last_emit = Instant::now();
                        job.bytes_done.store(done, Ordering::Relaxed);
                        emit_progress(app, &job, &downloaded, total, speed);
                    }
                    if job.cancelled.load(Ordering::Relaxed) {
                        return Err(RangeError::Cancelled);
                    }
                }
                Some(Err(e)) => {
                    failure = Some(format!("Download connection failed: {e}"));
                    break;
                }
                None => {
                    if total > 0 && pos < total {
                        failure = Some(format!("The download ended early after {pos} of {total} bytes"));
                    }
                    break;
                }
            }
        }
        if let Some(detail) = failure {
            failures += 1;
            if failures >= MAX_TRANSIENT_ATTEMPTS {
                return Err(RangeError::Transient(format!(
                    "The download host kept failing mid-transfer ({detail} — gave up after {failures} attempts)."
                )));
            }
            let delay = retry_delay(failures, None);
            let msg = format!(
                "Download stream interrupted — restarting in {}s (attempt {}/{})…",
                delay.as_secs().max(1),
                failures + 1,
                MAX_TRANSIENT_ATTEMPTS
            );
            set_retry_hint(&job, msg, delay);
            wait_retry(&job, delay).await?;
            continue;
        }
        if pos >= total || total == 0 {
            return Ok(());
        }
    }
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

