//! Konfiguration (Umgebungsvariablen) und gemeinsamer Zustand.

use crate::crypto::Vault;
use sqlx::SqlitePool;
use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Instant};
use tokio::sync::{Mutex, Notify};

#[derive(Debug, Clone)]
pub struct Config {
    pub listen: String,
    pub data_dir: PathBuf,
    pub key_file: PathBuf,
    pub public_url: String,
    pub secure_cookie: bool,
    pub max_upload_bytes: usize,
    /// Proxy-Header (`X-Real-IP`/`X-Forwarded-For`) annehmen: `Some(true/false)` fest eingestellt,
    /// `None` = nur bei Verbindungen von 127.0.0.1/::1 (Proxy auf demselben Server).
    pub trust_proxy: Option<bool>,
    pub ocr_languages: String,
    /// Nur für neue Installationen: verschlüsselt speichern? (Standard: ja)
    pub encryption: Option<bool>,
    /// Lesbarer Ablage-Ordner (Speicherpfade); Standard: `<data>/ablage`
    pub mirror_dir: PathBuf,
}

fn env(key: &str) -> Option<String> {
    std::env::var(key).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

impl Config {
    pub fn from_env() -> Self {
        let listen = env("NV_LISTEN").unwrap_or_else(|| "127.0.0.1:8090".into());
        let public_url = env("NV_PUBLIC_URL").unwrap_or_else(|| format!("http://{listen}")).trim_end_matches('/').to_string();
        let data_dir: PathBuf = env("NV_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| "/var/lib/nexoravault".into());
        Self {
            mirror_dir: env("NV_ABLAGE_DIR").map(PathBuf::from).unwrap_or_else(|| data_dir.join("ablage")),
            data_dir,
            key_file: env("NV_KEY_FILE").map(PathBuf::from).unwrap_or_else(|| "/etc/nexoravault/key".into()),
            secure_cookie: env("NV_SECURE_COOKIE").map(|v| v != "false" && v != "0").unwrap_or(public_url.starts_with("https://")),
            max_upload_bytes: env("NV_MAX_UPLOAD_MB").and_then(|v| v.parse::<usize>().ok()).unwrap_or(100) * 1024 * 1024,
            trust_proxy: env("NV_TRUST_PROXY").map(|v| v == "true" || v == "1"),
            ocr_languages: env("NV_OCR_LANGUAGES").unwrap_or_else(|| "deu+eng".into()),
            encryption: env("NV_ENCRYPTION").map(|v| !matches!(v.to_lowercase().as_str(), "false" | "0" | "no" | "off" | "nein")),
            listen,
            public_url,
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub cfg: Arc<Config>,
    pub vault: Vault,
    /// Weckt die Dokumentverarbeitung (Texterkennung) auf.
    pub worker: Arc<Notify>,
    pub login_attempts: Arc<Mutex<HashMap<String, (u32, Instant)>>>,
    /// Größere Schreibvorgänge (neues Dokument, Verarbeitung) nacheinander statt gleichzeitig:
    /// SQLite kann ohnehin nur einen Schreiber – so wartet niemand in der Datenbank.
    pub write_lock: Arc<Mutex<()>>,
    /// Weckt den Abgleich des Ablage-Ordners auf.
    pub mirror: Arc<Notify>,
    /// Weckt den E-Mail-Abruf auf ("Jetzt abrufen").
    pub mail_wake: Arc<Notify>,
}

pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub fn new_id() -> String {
    uuid::Uuid::now_v7().to_string()
}
