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
    /// Steuer-Export (alle Dokumente eines Jahres mit einem Tag als ZIP)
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
    /// Dokumentarten (Rechnung, Vertrag …) benutzen – aus: überall ausgeblendet, nichts wird vergeben
    #[serde(default = "yes")]
    pub doc_types: bool,
    /// Papier sparen: Bilanz, Absender zum Umstellen, „Papier kann weg“ je Dokument
    #[serde(default = "yes")]
    pub paper: bool,
    /// „Zu erledigen“: Verträge, Kündigungen und Aufgaben in Dokumenten erkennen und vorschlagen
    #[serde(default = "yes")]
    pub suggest: bool,
    /// Eindeutige Verträge (Vertragsurkunde, Versicherungsschein, Vertragsbestätigung) gleich anlegen
    #[serde(default = "yes")]
    pub auto_contract: bool,
    /// Absender und Dokumentart selbst aus dem Text erkennen und bei Bedarf neu anlegen
    #[serde(default = "yes")]
    pub auto_detect: bool,
    /// Regelmäßig auf GitHub nach einer neuen Version sehen (überträgt keine Daten)
    #[serde(default = "yes")]
    pub update_check: bool,
    /// Archivfassung jedes PDFs und Bildes im Langzeitformat PDF/A (wie Paperless)
    #[serde(default = "yes")]
    pub pdfa: bool,
    /// Nichtssagende Titel („Scan 2026-12-01“, „IMG_4711“) durch passende ersetzen („Vodafone – Rechnung Dezember 2026“)
    #[serde(default = "yes")]
    pub auto_title: bool,
    /// Auch PDFs, die schon Text enthalten (Scanner mit eigener Texterkennung), selbst neu lesen
    #[serde(default = "yes")]
    pub ocr_redo: bool,
    /// Zusatzmodul „Verträge unterschreiben“: PDFs an Außenstehende senden. Anfangs aus.
    #[serde(default)]
    pub sign: bool,
    /// Leistung: auto | eco | normal
    #[serde(default = "auto")]
    pub power: String,
    /// Alt (bis 0.2.1): Texterkennung nur nachts 22–6 Uhr. Wird beim Laden in
    /// `ocr_schedule = "window"` umgewandelt.
    #[serde(default, skip_serializing)]
    pub ocr_night: bool,
    /// Wann gescannte Dokumente gelesen werden:
    /// always (sofort) | window (im Zeitraum) | idle (bei wenig Last) | window_or_idle
    #[serde(default = "always")]
    pub ocr_schedule: String,
    /// Zeitraum, volle Stunden in Server-Zeit (über Mitternacht möglich: 22 → 6)
    #[serde(default = "h22")]
    pub ocr_from: u32,
    #[serde(default = "h6")]
    pub ocr_to: u32,
    /// „Wenig Last“: andere Programme brauchen weniger als so viel Prozent der Rechenleistung
    #[serde(default = "p30")]
    pub ocr_idle_percent: u32,
    /// Spätestens nach so vielen Stunden wird trotzdem gelesen (0 = nie erzwingen)
    #[serde(default = "h24")]
    pub ocr_max_wait_hours: u32,
}

fn always() -> String {
    "always".into()
}
fn h22() -> u32 {
    22
}
fn h6() -> u32 {
    6
}
fn p30() -> u32 {
    30
}
fn h24() -> u32 {
    24
}

pub const SCHEDULES: &[&str] = &["always", "window", "idle", "window_or_idle"];

impl Default for Features {
    fn default() -> Self {
        serde_json::from_str("{}").expect("Standardwerte")
    }
}

pub async fn load(state: &AppState) -> Features {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'features'").fetch_optional(&state.db).await.ok().flatten();
    let mut f: Features = raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default();
    // Alte Einstellung „nur nachts“ übernehmen
    if f.ocr_night && f.ocr_schedule == "always" {
        f.ocr_schedule = "window".into();
        f.ocr_night = false;
    }
    f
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

/// Zeitzone des Servers: Name (z. B. „Europe/Berlin“) und ob sie ausdrücklich gesetzt ist.
/// Docker-Container ohne `TZ` laufen auf UTC – dann zeigt die Weboberfläche die Zeit des
/// Browsers, statt alles eine Stunde daneben.
pub fn timezone() -> (String, bool) {
    if let Ok(tz) = std::env::var("TZ") {
        let tz = tz.trim_start_matches(':').trim().to_string();
        if !tz.is_empty() {
            return (tz.trim_start_matches("/usr/share/zoneinfo/").to_string(), true);
        }
    }
    if let Ok(tz) = std::fs::read_to_string("/etc/timezone") {
        let tz = tz.trim().to_string();
        if !tz.is_empty() {
            return (tz, true);
        }
    }
    if let Ok(link) = std::fs::read_link("/etc/localtime") {
        let link = link.display().to_string();
        if let Some((_, name)) = link.split_once("zoneinfo/") {
            return (name.to_string(), true);
        }
    }
    ("UTC".to_string(), false)
}

/// Liegt die Stunde im Zeitraum? `from == to` heißt rund um die Uhr; über Mitternacht geht auch.
pub fn hour_in(h: u32, from: u32, to: u32) -> bool {
    if from == to {
        true
    } else if from < to {
        (from..to).contains(&h)
    } else {
        h >= from || h < to
    }
}

/// Liegt jetzt (Server-Zeit) im eingestellten Zeitraum?
pub fn in_window(f: &Features) -> bool {
    use chrono::Timelike;
    hour_in(chrono::Local::now().hour(), f.ocr_from % 24, f.ocr_to % 24)
}

// ---------------------------------------------------------------- Auslastung

/// Wie stark andere Programme den Prozessor gerade auslasten (0–100), gemessen über die
/// letzten Sekunden aus /proc/stat. Zählt nicht mit: Leerlauf, Warten auf die Festplatte und
/// Prozesse mit niedriger Priorität – also auch unsere eigene Texterkennung nicht. So sieht
/// NexoraVault, ob *andere* den Server brauchen, und bremst sich nicht selbst aus.
pub fn cpu_busy() -> u32 {
    use std::sync::Mutex;
    use std::time::Instant;
    static LAST: Mutex<Option<(Instant, [u64; 2], u32)>> = Mutex::new(None);
    let Some(now) = read_stat() else { return 0 };
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    match *last {
        // Höchstens alle 2 Sekunden neu rechnen, sonst ist der Abstand zu kurz
        Some((at, _, pct)) if at.elapsed().as_secs_f32() < 2.0 => pct,
        Some((_, prev, _)) => {
            let (busy, total) = (now[0].saturating_sub(prev[0]), now[1].saturating_sub(prev[1]));
            let pct = if total == 0 { 0 } else { ((busy * 100) / total).min(100) as u32 };
            *last = Some((Instant::now(), now, pct));
            pct
        }
        None => {
            // Erste Messung: kurz warten für einen Vergleichswert
            drop(last);
            std::thread::sleep(std::time::Duration::from_millis(250));
            let Some(next) = read_stat() else { return 0 };
            let (busy, total) = (next[0].saturating_sub(now[0]), next[1].saturating_sub(now[1]));
            let pct = if total == 0 { 0 } else { ((busy * 100) / total).min(100) as u32 };
            *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), next, pct));
            pct
        }
    }
}

/// (beschäftigt, gesamt) in Ticks: beschäftigt = user + system + irq + softirq + steal
fn read_stat() -> Option<[u64; 2]> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    let line = stat.lines().find(|l| l.starts_with("cpu "))?;
    let v: Vec<u64> = line.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
    if v.len() < 8 {
        return None;
    }
    // user nice system idle iowait irq softirq steal
    let busy = v[0] + v[2] + v[5] + v[6] + v[7];
    let total: u64 = v[..8].iter().sum();
    Some([busy, total])
}

/// Darf die (aufwendige) Texterkennung jetzt laufen?
pub fn ocr_allowed_now(f: &Features) -> bool {
    match f.ocr_schedule.as_str() {
        "window" => in_window(f),
        "idle" => cpu_busy() < f.ocr_idle_percent.clamp(5, 95),
        "window_or_idle" => in_window(f) || cpu_busy() < f.ocr_idle_percent.clamp(5, 95),
        _ => true,
    }
}

pub async fn get(State(state): State<AppState>, user: CurrentUser) -> ApiResult<Json<Value>> {
    let f = load(&state).await;
    // Über alle Bereiche hinweg zählen nur Administratoren, alle anderen nur, was sie sehen dürfen
    let count = |filter: String| {
        let (state, user) = (&state, &user);
        async move {
            sqlx::query_scalar::<_, i64>(&format!("SELECT COUNT(*) FROM documents WHERE {filter} AND (?1 OR space_id IN (SELECT space_id FROM space_members WHERE user_id = ?2))"))
                .bind(user.is_admin)
                .bind(&user.id)
                .fetch_one(&state.db)
                .await
                .unwrap_or(0)
        }
    };
    let mut out = json!({
        "features": f,
        "reread": {
            "total": count(REREAD_ANY.into()).await,
            "queued": count("reread = 1 AND space_id <> 'trash'".into()).await,
        },
        "pdfa": {
            // ocrmypdf fehlt (z. B. schlanke Installation auf kleinen Geräten): kein PDF/A möglich
            "available": crate::process::tools().ocrmypdf,
            "open": count(PDFA_OPEN.into()).await,
            "queued": count(format!("needs_ocr = 1 AND {PDFA_OPEN}")).await,
        },
    });
    if user.is_admin {
        let (mem, cpus) = machine();
        out["machine"] = json!({"memory_mb": mem, "cpus": cpus, "power": effective_power(&f), "workers": workers(&f)});
        // Für die Anzeige „jetzt gerade“ in den Einstellungen
        out["ocr"] = json!({
            "busy_percent": cpu_busy(),
            "allowed_now": ocr_allowed_now(&f),
            "waiting": count("needs_ocr = 1 AND space_id <> 'trash'".into()).await,
        });
    }
    Ok(Json(out))
}

/// Dokumente, die noch keine PDF/A-Fassung haben, aber eine bekommen könnten
const PDFA_OPEN: &str = "pdfa = 0 AND status = 'done' AND space_id <> 'trash' AND (mime = 'application/pdf' OR mime LIKE 'image/%')";

/// Vorhandene Dokumente nachträglich in PDF/A umwandeln: Sie kommen in die Warteschlange und
/// werden im Hintergrund mit niedriger Priorität umgewandelt – neue Uploads gehen vor.
pub async fn pdfa_convert(State(state): State<AppState>, _a: AdminUser) -> ApiResult<Json<Value>> {
    let f = load(&state).await;
    if !f.pdfa {
        return Err(bad("PDF/A ist ausgeschaltet"));
    }
    if !crate::process::tools().ocrmypdf {
        return Err(bad("Für PDF/A fehlt auf dem Server ein Zusatzprogramm (ocrmypdf). Bitte sag dem Administrator Bescheid."));
    }
    let n = sqlx::query(&format!("UPDATE documents SET needs_ocr = 1 WHERE needs_ocr = 0 AND {PDFA_OPEN}")).execute(&state.db).await?.rows_affected();
    state.worker.notify_waiters();
    Ok(Json(json!({"queued": n})))
}

/// Dokumente, die NexoraVault neu lesen kann (PDFs und Bilder)
const REREAD_ANY: &str = "status = 'done' AND space_id <> 'trash' AND (mime = 'application/pdf' OR mime LIKE 'image/%')";

/// Alle vorhandenen PDFs und Bilder neu lesen – im Hintergrund, nach der Einstellung „Wann
/// gescannte Dokumente gelesen werden“; neue Uploads gehen vor.
pub async fn reread_existing(State(state): State<AppState>, _a: AdminUser) -> ApiResult<Json<Value>> {
    let f = load(&state).await;
    if !f.ocr_redo {
        return Err(bad("„Text immer selbst neu lesen“ ist ausgeschaltet"));
    }
    if !crate::process::tools().ocrmypdf {
        return Err(bad("Zum Neulesen fehlt auf dem Server ein Zusatzprogramm (ocrmypdf). Bitte sag dem Administrator Bescheid."));
    }
    let n = sqlx::query(&format!("UPDATE documents SET needs_ocr = 1, reread = 1 WHERE reread = 0 AND {REREAD_ANY}")).execute(&state.db).await?.rows_affected();
    state.worker.notify_waiters();
    Ok(Json(json!({"queued": n})))
}

pub async fn put(State(state): State<AppState>, _a: AdminUser, Json(f): Json<Features>) -> ApiResult<Json<Value>> {
    if !["auto", "eco", "normal"].contains(&f.power.as_str()) {
        return Err(bad("Unbekannter Leistungsmodus"));
    }
    if !SCHEDULES.contains(&f.ocr_schedule.as_str()) {
        return Err(bad("Unbekannte Einstellung für die Texterkennung"));
    }
    if f.ocr_from > 23 || f.ocr_to > 23 {
        return Err(bad("Zeitraum: Stunden von 0 bis 23"));
    }
    if !(5..=95).contains(&f.ocr_idle_percent) {
        return Err(bad("Auslastung: 5 bis 95 %"));
    }
    if f.ocr_max_wait_hours > 24 * 14 {
        return Err(bad("Höchstens 14 Tage warten"));
    }
    sqlx::query("INSERT INTO settings (key, value) VALUES ('features', ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value")
        .bind(serde_json::to_string(&f).map_err(anyhow::Error::from)?)
        .execute(&state.db)
        .await?;
    // Verarbeitung aufwecken (Anzahl gleichzeitiger Dokumente, Nachtmodus)
    state.worker.notify_waiters();
    Ok(Json(json!({"ok": true})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows() {
        assert!(hour_in(23, 22, 6) && hour_in(3, 22, 6) && !hour_in(6, 22, 6) && !hour_in(12, 22, 6));
        assert!(hour_in(13, 12, 14) && !hour_in(14, 12, 14));
        assert!(hour_in(5, 8, 8));
        // Alte Einstellung „nur nachts“ wird zum Zeitraum 22–6
        let f: Features = serde_json::from_str(r#"{"ocr_night": true}"#).unwrap();
        assert!(f.ocr_night && f.ocr_schedule == "always" && f.ocr_from == 22 && f.ocr_to == 6);
        let out = serde_json::to_string(&f).unwrap();
        assert!(!out.contains("ocr_night"));
        assert!(cpu_busy() <= 100);
    }
}
