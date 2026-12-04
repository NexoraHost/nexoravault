//! Einstellungen für die mitdenkenden Funktionen und die Leistung – jede Funktion einzeln
//! an- und abschaltbar (Admin). Gespeichert in `settings` unter `features`.

use crate::{
    auth::{AdminUser, CurrentUser},
    error::{bad, ApiResult},
    state::AppState,
};
use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

fn yes() -> bool {
    true
}
fn auto() -> String {
    "auto".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Features {
    /// Betrag, Fälligkeit, IBAN, Nummern, Laufzeit und Kündigungsfrist aus dem Text erkennen
    #[serde(default = "yes")]
    pub extract: bool,
    /// Melden, wenn ein regelmäßiges Dokument (z. B. Monatsrechnung) ausbleibt
    #[serde(default = "yes")]
    pub missing: bool,
    /// Melden, wenn ein Betrag gegenüber den letzten Malen deutlich steigt
    #[serde(default = "yes")]
    pub price: bool,
    /// Ähnliche Dokumente erkennen (derselbe Brief zweimal gescannt)
    #[serde(default = "yes")]
    pub similar: bool,
    /// Steuer-Export (alle Dokumente eines Jahres mit einem Schlagwort als ZIP)
    #[serde(default = "yes")]
    pub tax: bool,
    /// Wochenüberblick per E-Mail (montags)
    #[serde(default = "yes")]
    pub digest: bool,
    /// Kündigungsschreiben als fertiges PDF
    #[serde(default = "yes")]
    pub letter_pdf: bool,
    /// Dokumente aus E-Mail-Postfächern abholen (IMAP, mit Regeln)
    #[serde(default = "yes")]
    pub mail_import: bool,
    /// Regelmäßig auf GitHub nach einer neuen Version sehen (überträgt keine Daten)
    #[serde(default = "yes")]
    pub update_check: bool,
    /// Leistung: auto | eco | normal
    #[serde(default = "auto")]
    pub power: String,
    /// Texterkennung (aufwendig) nur nachts zwischen 22 und 6 Uhr
    #[serde(default)]
    pub ocr_night: bool,
}

impl Default for Features {
    fn default() -> Self {
        serde_json::from_str("{}").expect("Standardwerte")
    }
}

pub async fn load(state: &AppState) -> Features {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'features'").fetch_optional(&state.db).await.ok().flatten();
    raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default()
}

/// Rechner-Ausstattung: Arbeitsspeicher (MB) und Prozessorkerne
pub fn machine() -> (u64, usize) {
    let mem = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|m| m.lines().find(|l| l.starts_with("MemTotal:")).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<u64>().ok()))
        .map(|kb| kb / 1024)
        .unwrap_or(0);
    // Auch Container-Grenzen (cgroup v2) beachten
    let cg = std::fs::read_to_string("/sys/fs/cgroup/memory.max").ok().and_then(|v| v.trim().parse::<u64>().ok()).map(|b| b / 1024 / 1024);
    let mem = match cg {
        Some(c) if c > 0 && (mem == 0 || c < mem) => c,
        _ => mem,
    };
    (mem, std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1))
}

/// Tatsächlich wirksamer Modus: `eco` auf kleinen Geräten (NAS, Raspberry Pi, kleine VPS).
pub fn effective_power(f: &Features) -> &'static str {
    match f.power.as_str() {
        "eco" => "eco",
        "normal" => "normal",
        _ => {
            let (mem, cpus) = machine();
            if (mem > 0 && mem < 3000) || cpus <= 2 {
                "eco"
            } else {
                "normal"
            }
        }
    }
}

/// Wie viele Dokumente gleichzeitig verarbeitet werden
pub fn workers(f: &Features) -> usize {
    match effective_power(f) {
        "eco" => 1,
        _ => (machine().1 / 2).clamp(1, crate::process::MAX_WORKERS),
    }
}

/// Liegt jetzt im Nachtfenster (22–6 Uhr, Ortszeit)?
pub fn night_now() -> bool {
    use chrono::Timelike;
    let h = chrono::Local::now().hour();
    !(6..22).contains(&h)
}

pub async fn get(State(state): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    let f = load(&state).await;
    let (mem, cpus) = machine();
    Ok(Json(json!({
        "features": f,
        "machine": {"memory_mb": mem, "cpus": cpus, "power": effective_power(&f), "workers": workers(&f)},
    })))
}

pub async fn put(State(state): State<AppState>, _a: AdminUser, Json(f): Json<Features>) -> ApiResult<Json<Value>> {
    if !["auto", "eco", "normal"].contains(&f.power.as_str()) {
        return Err(bad("Unbekannter Leistungsmodus"));
    }
    sqlx::query("INSERT INTO settings (key, value) VALUES ('features', ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value")
        .bind(serde_json::to_string(&f).map_err(anyhow::Error::from)?)
        .execute(&state.db)
        .await?;
    // Verarbeitung aufwecken (Anzahl gleichzeitiger Dokumente, Nachtmodus)
    state.worker.notify_waiters();
    Ok(Json(json!({"ok": true})))
}
