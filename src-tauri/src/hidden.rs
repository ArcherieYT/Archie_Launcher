use crate::config::app_data_dir;
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

/// Games the user removed from view. Keys match the override key format:
/// `a:<catalog id>` for AnkerGames, `s:<steam app id>` for Steam and
/// `c:<custom id>` for custom games.
fn hidden_path() -> PathBuf {
    app_data_dir().join("hidden-games.json")
}

pub fn load_hidden() -> Vec<String> {
    let raw: Vec<String> = fs::read_to_string(hidden_path())
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<String>>(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default();
    let mut seen = HashSet::new();
    raw.into_iter()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty() && seen.insert(k.clone()))
        .collect()
}

pub fn load_hidden_set() -> HashSet<String> {
    load_hidden().into_iter().collect()
}

fn save_hidden(keys: &[String]) -> Result<(), String> {
    let dir = app_data_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Could not create app data folder: {e}"))?;
    let text = serde_json::to_string_pretty(keys).map_err(|e| e.to_string())?;
    fs::write(hidden_path(), text).map_err(|e| format!("Could not save hidden games: {e}"))
}

pub fn make_key(source: &str, game_id: Option<u32>, steam_app_id: Option<&str>, custom_id: Option<&str>) -> Result<String, String> {
    match source {
        "archie" | "anker" | "ankergames" => {
            let id = game_id.ok_or_else(|| "That game couldn't be identified.".to_string())?;
            Ok(format!("a:{id}"))
        }
        "steam" => {
            let appid = steam_app_id.unwrap_or("").trim();
            if appid.is_empty() || !appid.chars().all(|c| c.is_ascii_digit()) {
                return Err("That Steam game couldn't be identified.".to_string());
            }
            Ok(format!("s:{appid}"))
        }
        "custom" => {
            let cid = custom_id.unwrap_or("").trim();
            if cid.is_empty() {
                return Err("That custom game couldn't be identified.".to_string());
            }
            Ok(format!("c:{cid}"))
        }
        _ => Err("That game couldn't be identified.".to_string()),
    }
}

pub fn hide_key(key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("That game couldn't be identified.".to_string());
    }
    let mut keys = load_hidden();
    if !keys.iter().any(|k| k == key) {
        keys.push(key.to_string());
        save_hidden(&keys)?;
    }
    Ok(())
}

pub fn unhide_key(key: &str) -> Result<(), String> {
    let key = key.trim();
    let mut keys = load_hidden();
    let before = keys.len();
    keys.retain(|k| k != key);
    if keys.len() != before {
        save_hidden(&keys)?;
    }
    Ok(())
}
