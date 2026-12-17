use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const CREATE_NO_WINDOW: u32 = 0x08000000;

/// 7-Zip is a required dependency: every game archive is extracted with it, because several
/// AnkerGames repacks use RAR/7z features that the Windows fallbacks cannot handle reliably.
pub fn seven_zip_path() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = vec![
        PathBuf::from(r"C:\Program Files\7-Zip\7z.exe"),
        PathBuf::from(r"C:\Program Files (x86)\7-Zip\7z.exe"),
    ];
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        candidates.insert(0, PathBuf::from(pf).join("7-Zip").join("7z.exe"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(PathBuf::from(local).join("Programs").join("7-Zip").join("7z.exe"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

pub fn is_seven_zip_installed() -> bool {
    seven_zip_path().is_some()
}

pub fn extract_archive(archive: &Path, dest: &Path) -> Result<(), String> {
    fs::create_dir_all(dest).map_err(|e| format!("Could not create game folder: {e}"))?;
    let seven = seven_zip_path().ok_or_else(|| {
        "7-Zip is needed to extract this game's archive. Install 7-Zip (7-zip.org) and try again.".to_string()
    })?;
    let mut cmd = Command::new(&seven);
    cmd.arg("x")
        .arg("-y")
        .arg("-bd")
        .arg(format!("-o{}", dest.to_string_lossy()))
        .arg(archive);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let output = cmd.output().map_err(|e| format!("Could not start 7-Zip: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() { stderr } else { stdout };
        let code = output.status.code().map(|c| c.to_string()).unwrap_or_else(|| "unknown".to_string());
        let last = detail.trim().lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("unknown error");
        Err(format!("7-Zip couldn't extract the archive (exit code {code}): {}", last.trim()))
    }
}

pub fn find_executable(root: &Path, title: &str, preferred: Option<&str>) -> Option<PathBuf> {
    let mut candidates: Vec<(PathBuf, usize)> = Vec::new();
    walk(root, root, 0, &mut candidates);
    let title_norm: String = title.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
    let root_norm: String = root
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let pref = preferred
        .map(|s| s.trim().replace('/', "\\").to_lowercase())
        .filter(|s| !s.is_empty());
    let pref_file = pref.as_ref().and_then(|p| p.rsplit('\\').next()).map(String::from);

    let mut best: Option<(i32, PathBuf)> = None;
    let mut best_skipped: Option<(i32, PathBuf)> = None;
    for (path, depth) in candidates {
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase();
        let stem = Path::new(&fname).file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let stem_norm: String = stem.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let is_exe = fname.ends_with(".exe");
        let is_script = fname.ends_with(".bat") || fname.ends_with(".cmd");
        if !is_exe && !is_script {
            continue;
        }
        let skipped = is_exe && is_skipped_exe(&fname);
        let mut score = if is_exe { 50 } else { 10 };
        if let Some(pf) = &pref_file {
            if &fname == pf {
                score += 400;
            }
        }
        if let Some(p) = &pref {
            let full = path.to_string_lossy().replace('/', "\\").to_lowercase();
            if full.ends_with(p) {
                score += 250;
            }
        }
        if !title_norm.is_empty() && (stem_norm == title_norm || (title_norm.contains(&stem_norm) && stem_norm.len() >= 4)) {
            score += 120;
        }
        if !root_norm.is_empty() && stem_norm == root_norm {
            score += 80;
        }
        if fname.contains("shipping") || fname.contains("win64") {
            score += 20;
        }
        if let Ok(meta) = fs::metadata(&path) {
            let size = meta.len();
            if size > 100_000 {
                score += 10;
            }
            if is_exe && size < 20_000 {
                score -= 25;
            }
        }
        if depth >= 2 {
            score -= (depth as i32 - 1) * 4;
        }
        if skipped {
            // Keep skipped installers/crash handlers as a fallback, but only pick them if the archive
            // has no normal game executable at all.
            if best_skipped.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                best_skipped = Some((score, path));
            }
        } else if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
            best = Some((score, path));
        }
    }
    best.or(best_skipped).map(|(_, p)| p)
}

fn is_skipped_exe(fname: &str) -> bool {
    const KEYWORDS: &[&str] = &[
        "unins", "uninstall", "crashhandler", "crashreport", "crashsender", "crashpad",
        "vcredist", "dxsetup", "dxwebsetup", "oalinst", "dotnetfx", "directx", "physx",
        "easyanticheat", "eossdk", "notification_helper", "steamerrorreporter", "setup",
        "install", "cleanup", "touchup", "ueprereq", "prereq", "redist", "benchmark",
        "unitycrashhandler", "qtwebengineprocess", "cefsharp", "epiconlineservicesinstaller",
        "report", "diagnostics", "updater", "update", "repair", "config", "settings",
        "unity", "subprocess", "helper", "launcher", "webhelper",
    ];
    KEYWORDS.iter().any(|k| fname.contains(k))
}

fn walk(_root: &Path, dir: &Path, depth: usize, out: &mut Vec<(PathBuf, usize)>) {
    if depth > 8 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_dir() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if matches!(name.as_str(), "__macosx" | "$recycle.bin" | "system volume information") {
                continue;
            }
            walk(_root, &path, depth + 1, out);
        } else if ft.is_file() {
            out.push((path, depth));
        }
    }
}

/// Short summary of what was actually extracted, used in the "no executable" error toast.
pub fn summarize_dir(root: &Path) -> String {
    let mut names: Vec<String> = Vec::new();
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            names.push(entry.file_name().to_string_lossy().to_string());
            if names.len() >= 8 {
                names.push("…".to_string());
                break;
            }
        }
    }
    names.sort();
    if names.is_empty() {
        "the game folder is empty".to_string()
    } else {
        names.join(", ")
    }
}


