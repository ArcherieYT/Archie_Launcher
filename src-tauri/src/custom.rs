use crate::config::{app_data_dir, now_secs};
use crate::library;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CustomGame {
    pub custom_id: String,
    #[serde(default)]
    pub num_id: u32,
    pub title: String,
    pub executable: String,
    #[serde(default)]
    pub args: String,
    #[serde(default)]
    pub working_dir: String,
    #[serde(default)]
    pub background: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub last_played_at: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct GameOverride {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub background: String,
}

fn custom_path() -> PathBuf {
    app_data_dir().join("custom-games.json")
}

fn overrides_path() -> PathBuf {
    app_data_dir().join("overrides.json")
}

fn next_num_id(games: &[CustomGame]) -> u32 {
    let max = games.iter().map(|g| g.num_id).filter(|n| *n >= 2_000_000_000).max().unwrap_or(2_000_000_000);
    max.saturating_add(1)
}

pub fn load_custom_games() -> Vec<CustomGame> {
    let mut games: Vec<CustomGame> = fs::read_to_string(custom_path())
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<CustomGame>>(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default();
    let mut changed = false;
    let mut max_id = games.iter().map(|g| g.num_id).filter(|n| *n >= 2_000_000_000).max().unwrap_or(2_000_000_000);
    for g in games.iter_mut() {
        if g.num_id < 2_000_000_000 {
            max_id = max_id.saturating_add(1);
            g.num_id = max_id;
            changed = true;
        }
    }
    if changed {
        let _ = save_custom_games(&games);
    }
    games
}

pub fn save_custom_games(games: &[CustomGame]) -> Result<(), String> {
    let dir = app_data_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Could not create app data folder: {e}"))?;
    let text = serde_json::to_string_pretty(games).map_err(|e| e.to_string())?;
    fs::write(custom_path(), text).map_err(|e| format!("Could not save custom games: {e}"))
}

fn load_overrides() -> HashMap<String, GameOverride> {
    fs::read_to_string(overrides_path())
        .ok()
        .and_then(|s| serde_json::from_str::<HashMap<String, GameOverride>>(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

fn save_overrides(map: &HashMap<String, GameOverride>) -> Result<(), String> {
    let dir = app_data_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Could not create app data folder: {e}"))?;
    let text = serde_json::to_string_pretty(map).map_err(|e| e.to_string())?;
    fs::write(overrides_path(), text).map_err(|e| format!("Could not save game settings: {e}"))
}

fn pretty_title(stem: &str) -> String {
    let cleaned = stem.replace(['_', '-', '.'], " ");
    let words: Vec<String> = cleaned
        .split_whitespace()
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect();
    if words.is_empty() {
        "Custom game".to_string()
    } else {
        words.join(" ")
    }
}

fn image_ext(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).map(|s| s.to_ascii_lowercase()).as_deref(),
        Some("png") | Some("jpg") | Some("jpeg") | Some("webp") | Some("gif")
    )
}

fn score_image(path: &Path, bonus: i32) -> Option<i32> {
    if !image_ext(path) {
        return None;
    }
    let size = fs::metadata(path).ok().map(|m| m.len()).unwrap_or(0);
    if size < 8_000 || size > 25_000_000 {
        return None;
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase();
    let mut score = bonus;
    for kw in ["cover", "background", "banner", "header", "hero", "splash", "wallpaper", "art"] {
        if name.contains(kw) {
            score += 60;
            break;
        }
    }
    for bad in ["icon", "logo", "thumb", "avatar", "cursor", "flag"] {
        if name.contains(bad) {
            score -= 50;
        }
    }
    if size > 30_000 {
        score += 10;
    }
    if size > 150_000 {
        score += 10;
    }
    Some(score)
}

fn detect_background(exe: &Path) -> String {
    let Some(dir) = exe.parent() else { return String::new() };
    let mut best: Option<(i32, PathBuf)> = None;
    let mut consider = |p: PathBuf, bonus: i32| {
        if let Some(score) = score_image(&p, bonus) {
            if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                best = Some((score, p));
            }
        }
    };
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_file() {
                consider(p, 0);
            } else if p.is_dir() {
                let lname = e.file_name().to_string_lossy().to_lowercase();
                if lname.contains("screenshot") || lname.contains("art") || lname.contains("media") || lname.contains("image") {
                    if let Ok(inner) = fs::read_dir(&p) {
                        for (idx, ie) in inner.flatten().enumerate() {
                            if idx > 40 {
                                break;
                            }
                            if ie.path().is_file() {
                                consider(ie.path(), 5);
                            }
                        }
                    }
                }
            }
        }
    }
    best.map(|(_, p)| p.to_string_lossy().to_string()).unwrap_or_default()
}

pub fn derive_info(executable: &str) -> Value {
    let path = PathBuf::from(executable.trim());
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Custom game");
    let title = pretty_title(stem);
    let working_dir = path.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
    let background = detect_background(&path);
    json!({
        "title": title,
        "working_dir": working_dir,
        "background": background,
    })
}

pub fn save_game_settings(payload: &Value) -> Result<Value, String> {
    let source = payload.get("source").and_then(Value::as_str).unwrap_or("custom").to_string();
    let title = payload.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let background = payload.get("background").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if source == "custom" {
        let executable = payload.get("executable").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let args = payload.get("args").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let working_dir = payload.get("working_dir").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if title.is_empty() {
            return Err("Give the game a name.".to_string());
        }
        let exe_path = PathBuf::from(&executable);
        if executable.is_empty() || !exe_path.is_file() {
            return Err("Choose an existing game executable.".to_string());
        }
        let mut games = load_custom_games();
        let mut custom_id = payload.get("custom_id").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let existing_idx = if custom_id.is_empty() { None } else { games.iter().position(|g| g.custom_id == custom_id) };
        let num_id = if let Some(idx) = existing_idx {
            let g = &mut games[idx];
            g.title = title;
            g.executable = executable;
            g.args = args;
            g.working_dir = working_dir;
            g.background = background;
            g.num_id
        } else {
            let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
            let base = format!("cg-{ts}");
            let mut cid = base.clone();
            let mut n = 1;
            while games.iter().any(|g| g.custom_id == cid) {
                cid = format!("{base}-{n}");
                n += 1;
            }
            custom_id = cid;
            let nid = next_num_id(&games);
            games.push(CustomGame {
                custom_id: custom_id.clone(),
                num_id: nid,
                title,
                executable,
                args,
                working_dir,
                background,
                created_at: now_secs(),
                last_played_at: None,
            });
            nid
        };
        save_custom_games(&games)?;
        Ok(json!({ "custom_id": custom_id, "id": num_id }))
    } else {
        let key = if source == "steam" {
            let appid = payload.get("steam_app_id").and_then(|v| v.as_str().map(String::from).or_else(|| v.as_u64().map(|n| n.to_string()))).unwrap_or_default();
            if appid.is_empty() { return Err("That Steam game couldn't be identified.".to_string()); }
            format!("s:{appid}")
        } else {
            let id = payload.get("catalog_id").and_then(Value::as_u64)
                .or_else(|| payload.get("id").and_then(Value::as_u64))
                .ok_or_else(|| "That game couldn't be identified.".to_string())?;
            format!("a:{id}")
        };
        let mut overrides = load_overrides();
        if title.is_empty() && background.is_empty() {
            overrides.remove(&key);
        } else {
            overrides.insert(key, GameOverride { name: title, background });
        }
        save_overrides(&overrides)?;
        Ok(json!({ "ok": true }))
    }
}

pub fn remove_custom(custom_id: &str) -> Result<String, String> {
    let mut games = load_custom_games();
    let idx = games.iter().position(|g| g.custom_id == custom_id).ok_or_else(|| "That custom game couldn't be found.".to_string())?;
    let title = games.remove(idx).title;
    save_custom_games(&games)?;
    library::forget_playtime(&library::custom_key(custom_id));
    Ok(title)
}

pub fn apply_overrides(installed: &mut [Value], steam: &mut [Value]) {
    let overrides = load_overrides();
    if overrides.is_empty() {
        return;
    }
    for v in installed.iter_mut() {
        if let Some(id) = v.get("id").and_then(Value::as_u64) {
            if let Some(o) = overrides.get(&format!("a:{id}")) {
                if let Some(obj) = v.as_object_mut() {
                    if !o.name.trim().is_empty() {
                        obj.insert("title".into(), Value::String(o.name.clone()));
                    }
                    if !o.background.trim().is_empty() {
                        obj.insert("background".into(), Value::String(o.background.clone()));
                    }
                }
            }
        }
    }
    for v in steam.iter_mut() {
        if let Some(appid) = v.get("steam_app_id").and_then(|x| x.as_str().map(String::from).or_else(|| x.as_u64().map(|n| n.to_string()))) {
            if let Some(o) = overrides.get(&format!("s:{appid}")) {
                if let Some(obj) = v.as_object_mut() {
                    if !o.name.trim().is_empty() {
                        obj.insert("title".into(), Value::String(o.name.clone()));
                    }
                    if !o.background.trim().is_empty() {
                        obj.insert("background".into(), Value::String(o.background.clone()));
                    }
                }
            }
        }
    }
}

pub fn custom_games_json(custom: &[CustomGame], playtimes: &HashMap<String, u64>) -> Vec<Value> {
    custom
        .iter()
        .map(|g| {
            let secs = *playtimes.get(&library::custom_key(&g.custom_id)).unwrap_or(&0);
            let minutes = if secs == 0 { 0 } else { ((secs + 59) / 60).max(1) };
            let exe = PathBuf::from(&g.executable);
            let root = if !g.working_dir.trim().is_empty() {
                g.working_dir.clone()
            } else {
                exe.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default()
            };
            let size = exe.metadata().map(|m| m.len()).unwrap_or(0);
            json!({
                "id": g.num_id,
                "custom_id": g.custom_id,
                "title": g.title,
                "root": root,
                "executable": g.executable,
                "args": g.args,
                "working_dir": g.working_dir,
                "background": g.background,
                "poster": null,
                "cover": null,
                "size_bytes": size,
                "bytes": 0,
                "installed_at": g.created_at,
                "last_played_at": g.last_played_at,
                "playtime_minutes": minutes,
                "source": "custom",
                "catalog_id": null,
                "steam_app_id": null
            })
        })
        .collect()
}

pub fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for c in s.chars() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else {
                cur.push(c);
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
        } else if c.is_whitespace() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}
