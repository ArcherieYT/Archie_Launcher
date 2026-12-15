use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

const CREATE_NO_WINDOW: u32 = 0x08000000;

fn seven_zip_path() -> Option<PathBuf> {
    for candidate in [
        r"C:\Program Files\7-Zip\7z.exe",
        r"C:\Program Files (x86)\7-Zip\7z.exe",
    ] {
        let p = PathBuf::from(candidate);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn safe_join(dest: &Path, rel: &Path) -> Result<PathBuf, String> {
    let mut out = dest.to_path_buf();
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => out.push(part),
            _ => return Err("The archive contains an unsafe path.".to_string()),
        }
    }
    Ok(out)
}

pub fn extract_archive(archive: &Path, dest: &Path) -> Result<(), String> {
    fs::create_dir_all(dest).map_err(|e| format!("Could not create game folder: {e}"))?;
    let raw_ext = archive
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let ext = if raw_ext == "part" {
        archive
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.rsplit('.').next())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default()
    } else {
        raw_ext
    };

    // 7-Zip is far faster and handles ZIP/RAR/7z reliably. Use it when installed.
    if let Some(seven) = seven_zip_path() {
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
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() { stderr } else { stdout };
        return Err(format!("7-Zip could not extract the archive: {}", detail.trim().lines().last().unwrap_or("unknown error")));
    }

    match ext.as_str() {
        "zip" => extract_zip(archive, dest),
        "7z" => {
            let file = File::open(archive).map_err(|e| format!("Could not open 7z archive: {e}"))?;
            sevenz_rust2::decompress(file, dest).map_err(|e| format!("Could not extract 7z archive: {e}"))
        }
        "rar" => {
            // Windows 11 ships bsdtar, which can read RAR archives.
            let mut cmd = Command::new("tar.exe");
            cmd.arg("-xf").arg(archive).arg("-C").arg(dest);
            #[cfg(windows)]
            cmd.creation_flags(CREATE_NO_WINDOW);
            let output = cmd.output().map_err(|e| format!("Could not start tar: {e}"))?;
            if output.status.success() {
                Ok(())
            } else {
                Err("RAR archives need 7-Zip installed. Install 7-Zip and try again.".to_string())
            }
        }
        _ => Err(format!("Unsupported archive format '.{ext}'.")),
    }
}

fn extract_zip(archive: &Path, dest: &Path) -> Result<(), String> {
    let file = File::open(archive).map_err(|e| format!("Could not open archive: {e}"))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("The archive is not a valid ZIP: {e}"))?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| format!("Could not read archive entry: {e}"))?;
        let name = entry.name().to_string();
        if name.ends_with('/') || name.ends_with('\\') {
            let rel = sanitize_rel(&name)?;
            if !rel.as_os_str().is_empty() {
                fs::create_dir_all(safe_join(dest, &rel)?).map_err(|e| e.to_string())?;
            }
            continue;
        }
        let rel = sanitize_rel(&name)?;
        let out_path = safe_join(dest, &rel)?;
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Could not create folder: {e}"))?;
        }
        let mut out = File::create(&out_path).map_err(|e| format!("Could not create {}: {e}", out_path.display()))?;
        io::copy(&mut entry, &mut out).map_err(|e| format!("Could not extract {name}: {e}"))?;
    }
    Ok(())
}

fn sanitize_rel(name: &str) -> Result<PathBuf, String> {
    let normalized = name.replace('\\', "/");
    let mut out = PathBuf::new();
    for part in normalized.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.contains(':') {
            return Err("The archive contains an unsafe path.".to_string());
        }
        out.push(part);
    }
    Ok(out)
}

pub fn find_executable(root: &Path, title: &str) -> Option<PathBuf> {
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

    let mut best: Option<(i32, PathBuf)> = None;
    for (path, depth) in candidates {
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase();
        let stem = Path::new(&fname).file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let stem_norm: String = stem.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        if fname.ends_with(".exe") && is_skipped_exe(&fname) {
            continue;
        }
        let mut score = 0i32;
        if fname.ends_with(".exe") {
            score += 50;
        } else if fname.ends_with(".bat") || fname.ends_with(".cmd") {
            score += 10;
        } else {
            continue;
        }
        if !title_norm.is_empty() && (stem_norm == title_norm || title_norm.contains(&stem_norm) && stem_norm.len() >= 4) {
            score += 120;
        }
        if !root_norm.is_empty() && stem_norm == root_norm {
            score += 80;
        }
        if fname.contains("shipping") || fname.contains("win64") {
            score += 20;
        }
        let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if size > 100_000 {
            score += 10;
        }
        if size < 20_000 && fname.ends_with(".exe") {
            score -= 25;
        }
        score -= depth as i32 * 3;
        if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
            best = Some((score, path));
        }
    }
    best.map(|(_, p)| p)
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

fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<(PathBuf, usize)>) {
    if depth > 5 {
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
            walk(root, &path, depth + 1, out);
        } else if ft.is_file() {
            out.push((path, depth));
        }
    }
}

pub fn dir_size(path: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(entries) = fs::read_dir(path) else { return 0 };
    for entry in entries.flatten() {
        if let Ok(ft) = entry.file_type() {
            if ft.is_dir() {
                total = total.saturating_add(dir_size(&entry.path()));
            } else if ft.is_file() {
                total = total.saturating_add(entry.metadata().map(|m| m.len()).unwrap_or(0));
            }
        }
    }
    total
}
