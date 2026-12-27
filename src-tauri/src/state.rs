use crate::api::Session;
use crate::config::Config;
use reqwest::Client;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct PairingPending {
    pub device_code: String,
    pub created_at: Instant,
    pub expires_in: u64,
}

pub struct DownloadJob {
    pub id: String,
    pub game_id: u32,
    pub title: Mutex<String>,
    pub part: Mutex<Option<std::path::PathBuf>>,
    pub paused: AtomicBool,
    pub cancelled: AtomicBool,
    pub bytes_done: AtomicU64,
    pub bytes_total: AtomicU64,
    /// Message + expiry for a transient download-host retry (shown instead of the normal
    /// "Downloading archive" phase while workers are backing off).
    pub retry_hint: Mutex<Option<(String, Instant)>>,
}

#[derive(Clone)]
pub struct AppState {
    pub http: Client,
    pub config: Arc<Mutex<Config>>,
    pub session: Arc<Mutex<Option<Session>>>,
    pub pairing: Arc<Mutex<Option<PairingPending>>>,
    pub jobs: Arc<Mutex<HashMap<String, Arc<DownloadJob>>>>,
    pub play_sessions: Arc<Mutex<HashMap<String, Instant>>>,
    pub stopped_pids: Arc<Mutex<Vec<(u32, Instant)>>>,
}

impl AppState {
    pub fn new() -> Self {
        let http = Client::builder()
            .user_agent("AnkerLauncher/0.1.39")
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(60))
            .pool_max_idle_per_host(8)
            .build()
            .expect("failed to build HTTP client");
        let config = Config::load();
        let session = Session::load();
        Self {
            http,
            config: Arc::new(Mutex::new(config)),
            session: Arc::new(Mutex::new(session)),
            pairing: Arc::new(Mutex::new(None)),
            jobs: Arc::new(Mutex::new(HashMap::new())),
            play_sessions: Arc::new(Mutex::new(HashMap::new())),
            stopped_pids: Arc::new(Mutex::new(Vec::new())),
        }
    }
}
