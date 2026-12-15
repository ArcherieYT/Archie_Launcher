use crate::config::{app_data_dir, now_secs};
use crate::state::{AppState, PairingPending};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::time::{Duration, Instant};

pub const API_BASE: &str = "https://ankergames.net/api/v1";
pub const LAUNCHER_VERSION: &str = "0.1.39";
const UA: &str = "AnkerLauncher/0.1.39";

fn default_base_url() -> String {
    "https://ankergames.net".to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    pub token: String,
    #[serde(default)]
    pub expires_at: String,
    #[serde(default)]
    pub device_id: i64,
    #[serde(default)]
    pub device_name: String,
    #[serde(default = "default_base_url")]
    pub base_url: String,
}

impl Session {
    pub fn load() -> Option<Session> {
        let path = app_data_dir().join("session.json");
        let text = fs::read_to_string(path).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn save(&self) -> Result<(), String> {
        let dir = app_data_dir();
        fs::create_dir_all(&dir).map_err(|e| format!("Could not create app data folder: {e}"))?;
        let path = dir.join("session.json");
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(path, text).map_err(|e| format!("Could not save sign-in: {e}"))
    }

    pub fn clear() {
        let path = app_data_dir().join("session.json");
        let _ = fs::remove_file(path);
    }
}

fn api_error(v: &Value, fallback: &str) -> String {
    if let Some(s) = v.get("error").and_then(Value::as_str) {
        if !s.trim().is_empty() {
            return s.trim().to_string();
        }
    }
    if let Some(s) = v.get("message").and_then(Value::as_str) {
        if !s.trim().is_empty() {
            return s.trim().to_string();
        }
    }
    if let Some(obj) = v.get("errors").and_then(Value::as_object) {
        if let Some((_, val)) = obj.iter().next() {
            if let Some(arr) = val.as_array() {
                if let Some(s) = arr.first().and_then(Value::as_str) {
                    return s.to_string();
                }
            }
            if let Some(s) = val.as_str() {
                return s.to_string();
            }
        }
    }
    fallback.to_string()
}

fn with_headers(builder: reqwest::RequestBuilder, auth: Option<&str>) -> reqwest::RequestBuilder {
    let mut b = builder
        .header("Accept", "application/json")
        .header("User-Agent", UA)
        .header("X-Launcher-Version", LAUNCHER_VERSION);
    if let Some(token) = auth {
        b = b.header("Authorization", format!("Bearer {token}"));
    }
    b
}

fn plus_seconds_iso(secs: u64) -> String {
    // Placeholder if the API doesn't return expires_at; callers mostly treat it as informational.
    let _ = secs;
    String::new()
}

pub async fn start_pairing(state: &AppState) -> Result<Value, String> {
    let device_name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows PC".to_string());
    let resp = with_headers(
        state.http.post(format!("{API_BASE}/device/code")).json(&json!({ "device_name": device_name })),
        None,
    )
    .timeout(Duration::from_secs(25))
    .send()
    .await
    .map_err(|e| format!("Could not reach AnkerGames. Check your connection and try again. ({e})"))?;
    let status = resp.status();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(api_error(&v, "Could not start sign-in."));
    }
    let code = v.get("device_code").and_then(Value::as_str).unwrap_or_default().to_string();
    let user_code = v.get("user_code").and_then(Value::as_str).unwrap_or_default().to_string();
    let verification_uri_complete = v.get("verification_uri_complete").and_then(Value::as_str).unwrap_or_default().to_string();
    let verification_uri = v.get("verification_uri").and_then(Value::as_str).unwrap_or("https://ankergames.net/link-device").to_string();
    let expires_in = v.get("expires_in").and_then(Value::as_u64).unwrap_or(600);
    let interval = v.get("interval").and_then(Value::as_u64).unwrap_or(5);
    if code.is_empty() || user_code.is_empty() {
        return Err("AnkerGames returned an incomplete sign-in code.".to_string());
    }
    *state.pairing.lock().unwrap() = Some(PairingPending { device_code: code, created_at: Instant::now(), expires_in });
    Ok(json!({
        "user_code": user_code,
        "verification_uri_complete": verification_uri_complete,
        "verification_uri": verification_uri,
        "expires_in": expires_in,
        "interval": interval.max(3),
        "device_name": device_name,
    }))
}

pub async fn poll_pairing(state: &AppState) -> Result<Value, String> {
    let code = {
        let guard = state.pairing.lock().unwrap();
        match guard.as_ref() {
            Some(p) => {
                if p.created_at.elapsed().as_secs() > p.expires_in + 30 {
                    return Err("The sign-in code expired. Start sign-in again.".to_string());
                }
                p.device_code.clone()
            }
            None => return Err("No sign-in is in progress. Press Sign in to start again.".to_string()),
        }
    };
    let resp = with_headers(
        state.http.post(format!("{API_BASE}/device/poll")).json(&json!({ "device_code": code })),
        None,
    )
    .timeout(Duration::from_secs(25))
    .send()
    .await
    .map_err(|e| format!("Could not check sign-in status. ({e})"))?;
    let status = resp.status();
    let v: Value = resp.json().await.unwrap_or(Value::Null);

    if status.as_u16() == 202 || v.get("status").and_then(Value::as_str) == Some("pending") {
        return Ok(json!({ "status": "pending" }));
    }
    if status.is_success() {
        let token = v
            .get("token")
            .or_else(|| v.get("access_token"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if token.is_empty() {
            // Some approval payloads wrap the session in a nested object.
            if let Some(session_val) = v.get("session") {
                if let Some(t) = session_val.get("token").and_then(Value::as_str) {
                    let expires_at = session_val.get("expires_at").and_then(Value::as_str).unwrap_or_default().to_string();
                    let device_id = session_val.get("device_id").and_then(Value::as_i64).unwrap_or(0);
                    let device_name = session_val.get("device_name").and_then(Value::as_str).unwrap_or("Windows PC").to_string();
                    let session = Session { token: t.to_string(), expires_at, device_id, device_name, base_url: default_base_url() };
                    session.save()?;
                    *state.session.lock().unwrap() = Some(session.clone());
                    *state.pairing.lock().unwrap() = None;
                    return Ok(json!({ "status": "approved", "device_name": session.device_name, "expires_at": session.expires_at }));
                }
            }
            let st = v.get("status").and_then(Value::as_str).unwrap_or("");
            if st == "approved" || st == "ok" {
                return Err("AnkerGames approved the device but didn't return a session token.".to_string());
            }
            return Err(api_error(&v, "AnkerGames did not approve the sign-in."));
        }
        let expires_at = v.get("expires_at").and_then(Value::as_str).map(String::from)
            .unwrap_or_else(|| plus_seconds_iso(v.get("expires_in").and_then(Value::as_u64).unwrap_or(0)));
        let device_id = v.pointer("/device/id").and_then(Value::as_i64)
            .or_else(|| v.get("device_id").and_then(Value::as_i64))
            .unwrap_or(0);
        let device_name = v.pointer("/device/name").and_then(Value::as_str)
            .or_else(|| v.get("device_name").and_then(Value::as_str))
            .unwrap_or("Windows PC")
            .to_string();
        let base_url = v.get("base_url").and_then(Value::as_str).unwrap_or("https://ankergames.net").to_string();
        let session = Session { token, expires_at, device_id, device_name, base_url };
        session.save()?;
        *state.session.lock().unwrap() = Some(session.clone());
        *state.pairing.lock().unwrap() = None;
        return Ok(json!({ "status": "approved", "device_name": session.device_name, "expires_at": session.expires_at }));
    }
    let msg = api_error(&v, "");
    let low = msg.to_lowercase();
    if low.contains("pending") || low.contains("slow") || low.contains("not yet") {
        return Ok(json!({ "status": "pending" }));
    }
    if low.contains("declined") || low.contains("denied") || low.contains("rejected") {
        *state.pairing.lock().unwrap() = None;
        return Err("This sign-in request was declined.".to_string());
    }
    if low.contains("expired") {
        *state.pairing.lock().unwrap() = None;
        return Err("The sign-in code expired. Start sign-in again.".to_string());
    }
    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        *state.pairing.lock().unwrap() = None;
    }
    Err(if msg.is_empty() { "AnkerGames did not approve the sign-in yet.".to_string() } else { msg })
}

pub async fn refresh_session(state: &AppState) -> Result<Session, String> {
    let current = state.session.lock().unwrap().clone().ok_or_else(|| "Not signed in to AnkerGames.".to_string())?;
    let resp = with_headers(
        state.http.post(format!("{API_BASE}/auth/refresh")).json(&json!({})),
        Some(&current.token),
    )
    .timeout(Duration::from_secs(25))
    .send()
    .await
    .map_err(|e| format!("Could not refresh sign-in: {e}"))?;
    let status = resp.status();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(api_error(&v, "Could not renew AnkerGames sign-in."));
    }
    let token = v.get("token").or_else(|| v.get("access_token")).and_then(Value::as_str).unwrap_or_default().to_string();
    if token.is_empty() {
        return Err("AnkerGames didn't return a renewed token.".to_string());
    }
    let expires_at = v.get("expires_at").and_then(Value::as_str).map(String::from).unwrap_or_else(|| current.expires_at.clone());
    let device_id = v.pointer("/device/id").and_then(Value::as_i64).unwrap_or(current.device_id);
    let device_name = v.pointer("/device/name").and_then(Value::as_str).map(String::from).unwrap_or_else(|| current.device_name.clone());
    let session = Session { token, expires_at, device_id, device_name, base_url: current.base_url };
    session.save()?;
    *state.session.lock().unwrap() = Some(session.clone());
    Ok(session)
}

pub async fn authorize_download(state: &AppState, file_id: u32) -> Result<Value, String> {
    for _attempt in 0..4 {
        let session = state.session.lock().unwrap().clone().ok_or_else(|| "Sign in to AnkerGames to download games.".to_string())?;
        let resp = with_headers(
            state.http.post(format!("{API_BASE}/downloads/{file_id}/authorize")).json(&json!({})),
            Some(&session.token),
        )
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| format!("Could not reach AnkerGames to authorise this download. ({e})"))?;
        let status = resp.status();
        let v: Value = resp.json().await.unwrap_or(Value::Null);
        if status.as_u16() == 425 {
            let wait = v.get("retry_after").and_then(Value::as_u64)
                .or_else(|| v.get("wait_seconds").and_then(Value::as_u64))
                .unwrap_or(5);
            tokio::time::sleep(Duration::from_secs(wait.min(30) + 1)).await;
            continue;
        }
        if status == StatusCode::UNAUTHORIZED {
            match refresh_session(state).await {
                Ok(_) => continue,
                Err(_) => {
                    *state.session.lock().unwrap() = None;
                    Session::clear();
                    return Err("Your AnkerGames sign-in expired. Sign in again to download.".to_string());
                }
            }
        }
        if status.is_success() {
            return Ok(v);
        }
        let msg = api_error(&v, "AnkerGames refused the download request.");
        if status == StatusCode::FORBIDDEN || status == StatusCode::TOO_MANY_REQUESTS {
            return Err(msg);
        }
        return Err(msg);
    }
    Err("The download didn't become ready in time. Try again in a moment.".to_string())
}

async fn get_public_json(http: &reqwest::Client, url: &str, query: &[(&str, String)]) -> Result<Value, String> {
    let resp = http
        .get(url)
        .query(query)
        .header("Accept", "application/json")
        .header("User-Agent", UA)
        .header("X-Launcher-Version", LAUNCHER_VERSION)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| format!("Could not reach AnkerGames: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| format!("Could not read AnkerGames response: {e}"))?;
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(api_error(&v, &format!("AnkerGames returned HTTP {}", status.as_u16())));
    }
    if v.is_null() {
        return Err("AnkerGames returned an unexpected response.".to_string());
    }
    Ok(v)
}

fn non_null(v: Option<&Value>) -> Value {
    match v {
        Some(Value::Null) | None => Value::Null,
        Some(x) => x.clone(),
    }
}

fn trim_game(g: &Value) -> Value {
    let cover = g.get("cover").filter(|v| !v.is_null()).cloned().or_else(|| g.get("poster").cloned()).unwrap_or(Value::Null);
    json!({
        "id": g.get("id").cloned().unwrap_or(Value::Null),
        "slug": g.get("slug").cloned().unwrap_or(Value::Null),
        "title": g.get("title").cloned().unwrap_or(Value::Null),
        "subtitle": non_null(g.get("subtitle")),
        "edition": non_null(g.get("edition")),
        "steam_app_id": non_null(g.get("steam_app_id")),
        "poster": non_null(g.get("poster")),
        "cover": cover,
        "size_gb": non_null(g.get("size_gb")),
        "release_date": non_null(g.get("release_date")),
        "rating": non_null(g.get("rating")),
        "genres": g.get("genres").cloned().unwrap_or_else(|| json!([])),
        "is_working": g.get("is_working").cloned().unwrap_or(json!(true)),
        "nsfw": g.get("nsfw").cloned().unwrap_or(json!(false)),
        "downloads": g.get("downloads").cloned().unwrap_or(json!(0)),
        "weekly_downloads": g.get("weekly_downloads").cloned().unwrap_or(json!(0)),
        "published_at": non_null(g.get("published_at")),
        "listed_at": non_null(g.get("listed_at")),
        "updated_at": non_null(g.get("updated_at")),
        "changed_at": non_null(g.get("changed_at")),
        "multiplayer": non_null(g.get("multiplayer")),
        "online_fix": non_null(g.get("online_fix")),
        "co_op": non_null(g.get("co_op")),
        "vr": non_null(g.get("vr")),
        "steam_deck": non_null(g.get("steam_deck")),
        "controller": non_null(g.get("controller")),
        "low_end": non_null(g.get("low_end")),
        "early_access": non_null(g.get("early_access")),
        "hw": g.get("hw").cloned().unwrap_or_else(|| json!({})),
        "version": g.pointer("/version/label").cloned().unwrap_or(Value::Null),
        "upstream_version": g.get("upstream_version").cloned().unwrap_or(Value::Null),
    })
}

fn home_ids(home_data: &Value, key: &str) -> Vec<u32> {
    home_data
        .get(key)
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|x| x.get("id").and_then(Value::as_u64).map(|n| n as u32)).collect())
        .unwrap_or_default()
}

pub async fn sync_catalogue(state: &AppState) -> Result<Value, String> {
    let home_v = get_public_json(&state.http, &format!("{API_BASE}/home"), &[]).await.unwrap_or(Value::Null);
    let home_data = home_v.get("data").cloned().unwrap_or(Value::Null);
    let home = json!({
        "spotlight": home_ids(&home_data, "spotlight"),
        "trending": home_ids(&home_data, "trending"),
        "gameOfTheDay": home_data.pointer("/game_of_the_day/id").and_then(Value::as_u64).map(|n| n as u32),
        "updated": home_ids(&home_data, "updated_this_week"),
        "mostDownloaded": home_ids(&home_data, "most_downloaded"),
        "earlyAccess": home_ids(&home_data, "early_access"),
    });

    let mut games: Vec<Value> = Vec::new();
    let mut cursor: Option<String> = None;
    let mut total = 0usize;
    let mut sync_until = Value::Null;
    let mut contract_version = 4u64;
    for page in 0..60 {
        let mut query: Vec<(&str, String)> = vec![("per_page", "200".to_string())];
        if let Some(c) = &cursor {
            query.push(("cursor", c.clone()));
        }
        let v = get_public_json(&state.http, &format!("{API_BASE}/games"), &query).await?;
        if let Some(arr) = v.get("data").and_then(Value::as_array) {
            for g in arr {
                games.push(trim_game(g));
            }
        }
        if let Some(meta) = v.get("meta") {
            if let Some(t) = meta.get("total").and_then(Value::as_u64) {
                total = t as usize;
            }
            if let Some(cv) = meta.get("contract_version").and_then(Value::as_u64) {
                contract_version = cv;
            }
            if let Some(su) = meta.get("sync_until") {
                sync_until = su.clone();
            }
            cursor = meta.get("next_cursor").and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from);
        } else {
            cursor = None;
        }
        if cursor.is_none() {
            break;
        }
    }
    let payload = json!({
        "meta": {
            "synced_at": now_secs().to_string(),
            "synced_through": sync_until,
            "total": if total > 0 { total } else { games.len() },
            "downloaded": games.len(),
            "contract_version": contract_version,
            "built": now_secs().to_string(),
        },
        "home": home,
        "games": games,
    });
    let dir = app_data_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Could not write catalogue cache: {e}"))?;
    let path = dir.join("catalog.json");
    let text = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
    fs::write(path, text).map_err(|e| format!("Could not save catalogue cache: {e}"))?;
    Ok(payload)
}

pub fn load_cached_catalogue() -> Option<Value> {
    let path = app_data_dir().join("catalog.json");
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

pub async fn get_game_detail(state: &AppState, id: u32) -> Result<Value, String> {
    let url = format!("{API_BASE}/games/{id}");
    match get_public_json(&state.http, &url, &[]).await {
        Ok(v) => {
            if let Some(data) = v.get("data") {
                let dir = app_data_dir().join("details");
                let _ = fs::create_dir_all(&dir);
                let _ = fs::write(dir.join(format!("{id}.json")), serde_json::to_string(data).unwrap_or_default());
                Ok(data.clone())
            } else {
                Err("AnkerGames returned no details for that game.".to_string())
            }
        }
        Err(e) => {
            let cached = app_data_dir().join("details").join(format!("{id}.json"));
            if let Ok(text) = fs::read_to_string(cached) {
                if let Ok(v) = serde_json::from_str::<Value>(&text) {
                    return Ok(v);
                }
            }
            Err(e)
        }
    }
}

pub fn open_browser(url: &str) -> Result<(), String> {
    if !url.starts_with("https://ankergames.net/") {
        return Err("Refusing to open an unknown link.".to_string());
    }
    std::process::Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn()
        .map_err(|e| format!("Could not open your browser: {e}"))?;
    Ok(())
}
