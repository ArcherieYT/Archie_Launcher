use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn app_data_dir_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("ArchieLauncher")
}

pub fn app_data_dir() -> PathBuf {
    let dir = app_data_dir_path();
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn local_app_data() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn install_dir() -> PathBuf {
    local_app_data().join("Programs").join("ArchieLauncher")
}

pub fn default_settings() -> Value {
    json!({
        "theme": "system",
        "compact": false,
        "installPath": "",
        "concurrent": 2,
        "limit": 0,
        "deleteArchive": true,
        "fastInstall": true,
        "scanSteam": true,
        "installRuntimes": true,
        "autoDetectExe": true,
        "pauseWhilePlaying": true,
        "closeToTray": true,
        "startMinimized": false,
        "startWithOs": false,
        "notifications": true
    })
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct InstalledGame {
    pub id: u32,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub root: String,
    #[serde(default)]
    pub executable: String,
    #[serde(default)]
    pub poster: Option<String>,
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub installed_at: i64,
    #[serde(default)]
    pub last_played_at: Option<i64>,
    #[serde(default)]
    pub playtime_minutes: u64,
    #[serde(default)]
    pub file_id: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Config {
    #[serde(default)]
    pub settings: Value,
    #[serde(default)]
    pub installed: Vec<InstalledGame>,
}

impl Default for Config {
    fn default() -> Self {
        Self { settings: default_settings(), installed: Vec::new() }
    }
}

impl Config {
    pub fn load() -> Self {
        let path = app_data_dir().join("config.json");
        let mut cfg: Config = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if !cfg.settings.is_object() {
            cfg.settings = default_settings();
        } else {
            // fill missing defaults
            if let (Some(obj), Some(defs)) = (cfg.settings.as_object_mut(), default_settings().as_object()) {
                for (k, v) in defs {
                    if !obj.contains_key(k) {
                        obj.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        cfg
    }

    pub fn save(&self) -> Result<(), String> {
        let dir = app_data_dir();
        fs::create_dir_all(&dir).map_err(|e| format!("Could not create app data folder: {e}"))?;
        let path = dir.join("config.json");
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(&path, text).map_err(|e| format!("Could not save config: {e}"))
    }

    pub fn setting(&self, key: &str) -> Option<&Value> {
        self.settings.as_object().and_then(|m| m.get(key))
    }

    pub fn setting_bool(&self, key: &str, default: bool) -> bool {
        self.setting(key).and_then(Value::as_bool).unwrap_or(default)
    }

    pub fn library_root_setting(&self) -> Option<PathBuf> {
        self.setting("installPath")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
    }

    /// The configured games folder, but only if it actually exists. We never auto-create it.
    pub fn library_root_ready(&self) -> Option<PathBuf> {
        self.library_root_setting().filter(|p| p.is_dir())
    }

    pub fn set_settings(&mut self, value: Value) {
        let mut merged = default_settings();
        if let (Some(dst), Some(src)) = (merged.as_object_mut(), value.as_object()) {
            copy_known_settings(dst, src);
        }
        self.settings = merged;
    }
}

fn copy_known_settings(dst: &mut Map<String, Value>, src: &Map<String, Value>) {
    for (k, v) in src {
        if dst.contains_key(k) {
            dst.insert(k.clone(), v.clone());
        }
    }
}
