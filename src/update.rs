//! Updates: neue Version auf GitHub erkennen und – je nach Installation – per Knopfdruck
//! einspielen.
//!
//! - **Installer (systemd):** Die Weboberfläche legt nur eine Anfrage-Datei ins Datenverzeichnis.
//!   Eine systemd-Path-Unit startet daraufhin `nexoravault-update.service` (root), das genau die
//!   angefragte, neuere Version aus den GitHub-Releases holt, Prüfsummen kontrolliert und den
//!   Installer im Update-Modus ausführt. Der Dienst selbst bekommt so keine Root-Rechte.
//! - **Docker mit Watchtower:** `NV_WATCHTOWER_URL` → Knopf stößt Watchtower an, das das Image
//!   neu holt und den Container neu startet. Den geheimen Token legt NexoraVault selbst im
//!   Datenverzeichnis an (`update-token`); Watchtower liest ihn von dort (siehe docker-compose.yml).
//!   Wer ihn selbst setzen will: `NV_WATCHTOWER_TOKEN`.
//! - **Docker ohne Watchtower / manuell:** Hinweis mit den passenden Befehlen.
//!
//! Die Prüfung fragt nur die öffentliche GitHub-API nach der neuesten Version – es werden keine
//! Daten über die Installation übertragen. Abschaltbar unter Einstellungen → Funktionen.

use crate::{
    auth::AdminUser,
    error::{bad, ApiResult},
    state::{now, AppState},
    VERSION,
};
use axum::{extract::State, Json};
use serde::Serialize;
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Mutex, time::Duration};

const API: &str = "https://api.github.com/repos/nexorahost/nexoravault/releases/latest";
const RELEASES: &str = "https://github.com/nexorahost/nexoravault/releases";
const UPDATE_UNIT: &str = "/etc/systemd/system/nexoravault-update.path";

#[derive(Clone, Serialize, Default)]
pub struct Latest {
    version: String,
    name: String,
    notes: String,
    url: String,
    published_at: String,
    checked_at: String,
    error: String,
}

static LATEST: Mutex<Option<Latest>> = Mutex::new(None);

fn latest() -> Option<Latest> {
    LATEST.lock().ok().and_then(|l| l.clone())
}

/// „1.2.3“ → (1, 2, 3); alles andere → None
fn parse(v: &str) -> Option<(u64, u64, u64)> {
    let mut it = v.trim().trim_start_matches('v').split(['.', '-', '+']).map(|p| p.parse::<u64>().ok());
    Some((it.next()??, it.next()??, it.next()??))
}

fn newer(candidate: &str, current: &str) -> bool {
    matches!((parse(candidate), parse(current)), (Some(a), Some(b)) if a > b)
}

/// Wie ist diese Installation eingerichtet?
fn mode() -> &'static str {
    if std::env::var("NV_WATCHTOWER_URL").is_ok_and(|v| !v.trim().is_empty()) {
        "watchtower"
    } else if std::env::var("NV_DOCKER").is_ok() || std::path::Path::new("/.dockerenv").exists() {
        "docker"
    } else if std::path::Path::new(UPDATE_UNIT).exists() {
        "native"
    } else {
        "manual"
    }
}

fn token_file(state: &AppState) -> PathBuf {
    state.cfg.data_dir.join("update-token")
}

/// Docker: Token für Watchtower beim Start anlegen (einmalig, nur für root/den Dienst lesbar),
/// damit der Update-Knopf ohne eigenes Passwort funktioniert.
pub fn ensure_token(state: &AppState) {
    if mode() == "native" || mode() == "manual" {
        return;
    }
    let path = token_file(state);
    if path.exists() {
        return;
    }
    let token = crate::crypto::random_token(32);
    let res = (|| -> std::io::Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
        f.write_all(token.as_bytes())
    })();
    if let Err(e) = res {
        tracing::warn!("Update-Token anlegen: {e}");
    }
}

fn watchtower_token(state: &AppState) -> String {
    match std::env::var("NV_WATCHTOWER_TOKEN") {
        Ok(t) if !t.trim().is_empty() => t.trim().to_string(),
        _ => std::fs::read_to_string(token_file(state)).unwrap_or_default().trim().to_string(),
    }
}

fn request_file(state: &AppState) -> PathBuf {
    state.cfg.data_dir.join("update-request")
}

/// Hier schreibt das Update-Skript (root) seine Rückmeldung hin – nicht in den Datenordner.
const ROOT_OUT: &str = "/var/lib/nexoravault-update";

/// Die neuere von zwei Dateien lesen (eigene „queued“-Meldung oder die des Update-Skripts;
/// ältere Update-Skripte schreiben noch in den Datenordner).
fn newest(a: PathBuf, b: PathBuf) -> String {
    let age = |p: &PathBuf| std::fs::symlink_metadata(p).ok().filter(|m| m.is_file()).and_then(|m| m.modified().ok());
    let pick = match (age(&a), age(&b)) {
        (Some(x), Some(y)) => if x >= y { a } else { b },
        (Some(_), None) => a,
        (None, Some(_)) => b,
        (None, None) => return String::new(),
    };
    std::fs::read_to_string(pick).unwrap_or_default()
}

/// Rückmeldung des Update-Dienstes: „running 0.3.0“, „done 0.3.0“, „failed <Grund>“
fn job(state: &AppState) -> Value {
    let raw = newest(PathBuf::from(ROOT_OUT).join("status"), state.cfg.data_dir.join("update-status"));
    let (status, detail) = raw.trim().split_once(' ').unwrap_or((raw.trim(), ""));
    if status.is_empty() {
        return Value::Null;
    }
    let pending = request_file(state).exists();
    let log = newest(PathBuf::from(ROOT_OUT).join("update.log"), state.cfg.data_dir.join("update.log"));
    let tail: Vec<&str> = log.lines().rev().take(15).collect();
    json!({
        "status": if pending { "queued" } else { status },
        "detail": detail.chars().take(300).collect::<String>(),
        "log": tail.into_iter().rev().collect::<Vec<_>>().join("\n"),
    })
}

async fn check() -> Latest {
    let mut out = Latest { checked_at: now(), ..Default::default() };
    let res = async {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(20)).user_agent(format!("NexoraVault/{VERSION}")).build()?;
        let v: Value = http.get(API).header("Accept", "application/vnd.github+json").send().await?.error_for_status()?.json().await?;
        anyhow::Ok(v)
    }
    .await;
    match res {
        Ok(v) => {
            let tag = v["tag_name"].as_str().unwrap_or("").trim_start_matches('v').to_string();
            if parse(&tag).is_some() {
                out.version = tag;
                out.name = v["name"].as_str().unwrap_or("").chars().take(200).collect();
                out.notes = v["body"].as_str().unwrap_or("").chars().take(20_000).collect();
                out.published_at = v["published_at"].as_str().unwrap_or("").to_string();
                out.url = v["html_url"].as_str().filter(|u| u.starts_with(RELEASES)).unwrap_or(RELEASES).to_string();
            } else {
                out.error = "Keine gültige Version gefunden".into();
            }
        }
        Err(e) => {
            tracing::warn!("Update-Suche: {e:#}");
            out.error = "Konnte nicht nach Updates suchen – GitHub ist gerade nicht erreichbar. Versuche es später noch einmal.".into()
        }
    }
    out
}

async fn refresh() -> Latest {
    let mut l = check().await;
    // Bei einem Fehler die zuletzt bekannte Version behalten
    if !l.error.is_empty() {
        if let Some(old) = latest() {
            l = Latest { error: l.error, checked_at: l.checked_at, ..old };
        }
    }
    if let Ok(mut g) = LATEST.lock() {
        *g = Some(l.clone());
    }
    l
}

/// Hintergrund: kurz nach dem Start und dann alle 12 Stunden nachsehen.
pub async fn run(state: AppState) {
    tokio::time::sleep(Duration::from_secs(90)).await;
    loop {
        if crate::features::load(&state).await.update_check {
            let l = refresh().await;
            if newer(&l.version, VERSION) {
                tracing::info!("Neue Version verfügbar: {} (installiert: {VERSION})", l.version);
            }
        }
        tokio::time::sleep(Duration::from_secs(12 * 3600)).await;
    }
}

fn info(state: &AppState) -> Value {
    let l = latest();
    let available = l.as_ref().is_some_and(|l| newer(&l.version, VERSION));
    json!({
        "current": VERSION,
        "latest": l,
        "available": available,
        "mode": mode(),
        "job": job(state),
        "releases": RELEASES,
    })
}

pub async fn get(State(state): State<AppState>, _a: AdminUser) -> ApiResult<Json<Value>> {
    Ok(Json(info(&state)))
}

pub async fn check_now(State(state): State<AppState>, _a: AdminUser) -> ApiResult<Json<Value>> {
    refresh().await;
    Ok(Json(info(&state)))
}

pub async fn install(State(state): State<AppState>, admin: AdminUser) -> ApiResult<Json<Value>> {
    let l = latest().ok_or_else(|| bad("Erst nach Updates suchen"))?;
    if !newer(&l.version, VERSION) {
        return Err(bad("Es gibt keine neuere Version"));
    }
    match mode() {
        "native" => {
            let _ = std::fs::remove_file(state.cfg.data_dir.join("update-status"));
            std::fs::write(request_file(&state), &l.version).map_err(|e| {
                tracing::warn!("Update anstoßen: {e}");
                bad("Das Update konnte nicht gestartet werden: NexoraVault darf im Datenordner nicht schreiben. Bitte die Rechte prüfen.")
            })?;
            let _ = std::fs::write(state.cfg.data_dir.join("update-status"), format!("queued {}", l.version));
        }
        "watchtower" => {
            let url = std::env::var("NV_WATCHTOWER_URL").unwrap_or_default();
            let token = watchtower_token(&state);
            let http = reqwest::Client::builder().timeout(Duration::from_secs(30)).build().map_err(anyhow::Error::from)?;
            // async=true: Watchtower antwortet sofort und arbeitet im Hintergrund (ältere Versionen
            // ignorieren das und antworten erst am Ende – dann gilt eine Zeitüberschreitung als „läuft“).
            let res = http.post(format!("{}/v1/update?async=true", url.trim_end_matches('/'))).bearer_auth(token).send().await;
            match res {
                Ok(r) if r.status().is_success() => {}
                Ok(r) if r.status() == reqwest::StatusCode::UNAUTHORIZED => {
                    return Err(bad("Der Update-Dienst lehnt die Anfrage ab. Starte ihn einmal neu: „docker compose restart updater“ – danach klappt es."))
                }
                Ok(r) => {
                    tracing::warn!("Watchtower: {}", r.status());
                    return Err(bad("Das Update konnte nicht gestartet werden – der Update-Dienst meldet einen Fehler. Versuche es später noch einmal."));
                }
                Err(e) if e.is_timeout() => {}
                Err(e) => {
                    tracing::warn!("Watchtower: {e:#}");
                    return Err(bad("Der Update-Dienst ist nicht erreichbar. Läuft der Container „updater“?"));
                }
            }
        }
        _ => return Err(bad("Diese Installation kann sich nicht selbst aktualisieren – bitte die angezeigten Befehle ausführen")),
    }
    crate::audit::log(&state.db, Some(&admin.0.id), None, "system.update", &l.version, VERSION).await;
    Ok(Json(info(&state)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("0.3.0", "0.2.0"));
        assert!(newer("v1.0.0", "0.9.9"));
        assert!(newer("0.2.10", "0.2.9"));
        assert!(!newer("0.2.0", "0.2.0"));
        assert!(!newer("0.1.9", "0.2.0"));
        assert!(!newer("kaputt", "0.2.0"));
        assert!(!newer("", "0.2.0"));
    }
}
