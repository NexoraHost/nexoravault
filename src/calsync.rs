//! Fristen direkt in den Kalender des Nutzers schreiben.
//!
//! Anders als das Kalender-Abo (`/calendar/<token>.ics`, muss der Anbieter aus dem Internet
//! abholen) verbindet sich NexoraVault hier selbst mit dem Anbieter – es muss also nicht
//! erreichbar sein, kein Port muss offen sein:
//!
//! - **CalDAV**: Apple iCloud, Nextcloud, Synology, mailbox.org, Fastmail, Posteo … (Benutzer + Passwort)
//! - **Microsoft** (Outlook.com, Microsoft 365) über Microsoft Graph, Anmeldung per Gerätecode
//! - **Google** über die Google Calendar API, Anmeldung über Google (Adresse zurückkopieren)
//! - **E-Mail**: Einladung (iMIP) an eine Adresse – für alles andere
//!
//! Bei allen Anbietern legt NexoraVault einen eigenen Kalender „NexoraVault Fristen“ an; Trennen
//! löscht ihn wieder. Neue Fristen kommen dazu, Änderungen werden übernommen, erledigte und
//! gelöschte verschwinden. Vergangene Termine bleiben stehen.

use crate::{
    auth::{AdminUser, CurrentUser},
    contracts::{load_for_user as contracts_for, today},
    crypto::{random_token, sha256_hex},
    deadlines::{contract_events, deadline_events, ics_escape, ics_fold, load_for_user as deadlines_for, Upcoming},
    error::{bad, ApiError, ApiResult},
    state::{new_id, now, AppState},
};
use anyhow::{anyhow, bail, Context};
use axum::{extract::State, Json};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use chrono::NaiveDate;
use reqwest::{Method, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashMap, sync::LazyLock, time::Duration};
use tokio::sync::{Mutex, Notify};

const CAL_NAME: &str = "NexoraVault Fristen";
const ICLOUD: &str = "https://caldav.icloud.com/";
const MS_LOGIN: &str = "https://login.microsoftonline.com/common/oauth2/v2.0";
const MS_SCOPE: &str = "offline_access Calendars.ReadWrite User.Read";
const GRAPH: &str = "https://graph.microsoft.com/v1.0";
const G_AUTH: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const G_TOKEN: &str = "https://oauth2.googleapis.com/token";
const G_API: &str = "https://www.googleapis.com/calendar/v3";
/// Nur Kalender, die NexoraVault selbst anlegt – kein Zugriff auf die übrigen Termine
const G_SCOPE: &str = "openid email https://www.googleapis.com/auth/calendar.app.created";
/// Google lässt bei „Desktop“-Zugangsdaten nur Rücksprung auf den eigenen Rechner zu. Dort läuft
/// nichts – der Browser zeigt eine Fehlerseite, deren Adresse (mit dem Code) man zurückkopiert.
const G_REDIRECT: &str = "http://127.0.0.1:53682/";

static WAKE: LazyLock<Notify> = LazyLock::new(Notify::new);
/// Nie zwei Abgleiche gleichzeitig (Schleife, „Jetzt abgleichen“, Trennen)
static RUNNING: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("NexoraVault/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("HTTP-Client")
});

pub fn wake() {
    WAKE.notify_one();
}

// ---------------------------------------------------------------- Einstellungen & Zustand

/// Zugangsdaten und Kalender des Nutzers (verschlüsselt in `users.cal_config`)
#[derive(Default, Clone, Serialize, Deserialize)]
struct Config {
    #[serde(default)]
    url: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    /// CalDAV: Adresse des Kalenders; Microsoft/Google: Kalender-ID
    #[serde(default)]
    calendar: String,
    #[serde(default)]
    refresh_token: String,
    /// E-Mail: Empfänger
    #[serde(default)]
    to: String,
}

/// Laufende Anmeldung (Microsoft-Gerätecode bzw. Google-PKCE)
#[derive(Default, Serialize, Deserialize)]
struct Pending {
    kind: String,
    #[serde(default)]
    device_code: String,
    #[serde(default)]
    verifier: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    expires: i64,
}

/// App-Zugangsdaten für Microsoft und Google (einmal vom Administrator, oder per Umgebung)
#[derive(Default, Serialize, Deserialize)]
struct Apps {
    #[serde(default)]
    microsoft_client_id: String,
    #[serde(default)]
    google_client_id: String,
    /// verschlüsselt
    #[serde(default)]
    google_client_secret: String,
}

fn env_nonempty(k: &str) -> Option<String> {
    std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

async fn apps(state: &AppState) -> Apps {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'calendar_apps'").fetch_optional(&state.db).await.ok().flatten();
    let mut a: Apps = raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default();
    a.google_client_secret = if a.google_client_secret.is_empty() { String::new() } else { state.vault.decrypt_str(&a.google_client_secret).unwrap_or_default() };
    if let Some(v) = env_nonempty("NV_MICROSOFT_CLIENT_ID") {
        a.microsoft_client_id = v;
    }
    if let Some(v) = env_nonempty("NV_GOOGLE_CLIENT_ID") {
        a.google_client_id = v;
    }
    if let Some(v) = env_nonempty("NV_GOOGLE_CLIENT_SECRET") {
        a.google_client_secret = v;
    }
    a
}

fn seal<T: Serialize>(state: &AppState, v: &T) -> anyhow::Result<String> {
    state.vault.encrypt_str(&serde_json::to_string(v)?)
}

fn unseal<T: for<'a> Deserialize<'a> + Default>(state: &AppState, raw: Option<String>) -> T {
    raw.and_then(|r| state.vault.decrypt_str(&r).ok()).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
}

async fn load_config(state: &AppState, user: &str) -> anyhow::Result<(String, Config)> {
    let (provider, raw): (String, Option<String>) = sqlx::query_as("SELECT cal_provider, cal_config FROM users WHERE id = ?").bind(user).fetch_one(&state.db).await?;
    Ok((provider, unseal(state, raw)))
}

async fn save_config(state: &AppState, user: &str, cfg: &Config) -> anyhow::Result<()> {
    sqlx::query("UPDATE users SET cal_config = ? WHERE id = ?").bind(seal(state, cfg)?).bind(user).execute(&state.db).await?;
    Ok(())
}

// ---------------------------------------------------------------- Fehlerarten

/// Anmeldung abgelaufen oder widerrufen – neu verbinden nötig
#[derive(Debug)]
struct AuthExpired;
impl std::fmt::Display for AuthExpired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Die Anmeldung beim Kalender ist abgelaufen oder wurde widerrufen – bitte „Trennen“ und neu verbinden.")
    }
}
impl std::error::Error for AuthExpired {}

/// Der Kalender wurde beim Anbieter gelöscht – beim nächsten Abgleich neu anlegen
#[derive(Debug)]
struct CalendarGone;
impl std::fmt::Display for CalendarGone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Der Kalender „NexoraVault Fristen“ wurde beim Anbieter gelöscht – er wird neu angelegt.")
    }
}
impl std::error::Error for CalendarGone {}

// ---------------------------------------------------------------- Termine

struct Ev<'a> {
    uid: String,
    e: &'a Upcoming,
}

fn uid_of(e: &Upcoming) -> String {
    format!("{}-{}", e.kind, e.id)
}

fn hash_of(e: &Upcoming) -> String {
    sha256_hex(format!("{}\u{1}{}\u{1}{}\u{1}{}", e.title, e.date, e.detail, e.remind_days).as_bytes())
}

fn link(public_url: &str, kind: &str, id: &str) -> String {
    format!("{public_url}/{}/{id}", if kind == "contract" { "contracts" } else { "deadlines" })
}

/// Erinnerung um 9 Uhr, so viele Tage vorher wie an der Frist eingestellt (sonst am Vortag) –
/// in Minuten vor Beginn des ganztägigen Termins (Mitternacht).
fn remind_minutes(remind_days: i64) -> i64 {
    let days = if remind_days > 0 { remind_days } else { 1 };
    (days - 1) * 1440 + 900
}

/// Was im Kalender stehen soll: dasselbe wie im Kalender-Abo – nur Kommendes, eigene Fristen nur mit „Im Kalender“.
async fn wanted(state: &AppState, user: &str) -> anyhow::Result<Vec<Upcoming>> {
    let today = today();
    let contracts = contracts_for(state, user, None).await.map_err(|e| anyhow!("{e}"))?;
    let deadlines = deadlines_for(state, user, None, false).await.map_err(|e| anyhow!("{e}"))?;
    let mut events = contract_events(&contracts, today);
    events.extend(deadline_events(&deadlines.into_iter().filter(|d| d.in_calendar).collect::<Vec<_>>()));
    events.retain(|e| e.date >= today);
    events.sort_by_key(|e| e.date); // das Dringendste zuerst
    Ok(events)
}

/// Ganztägiger Termin als iCalendar. Mit `invite` als Einladung (REQUEST) bzw. Absage (CANCEL)
/// per E-Mail, ohne als Datei für CalDAV. Die UID hängt bewusst nicht an der Adresse von
/// NexoraVault – sonst gäbe es nach einem Umzug doppelte Termine.
#[allow(clippy::too_many_arguments)]
fn vcalendar(uid: &str, title: &str, detail: &str, date: NaiveDate, remind_days: i64, sequence: i64, url: &str, invite: Option<(&str, &str, &str)>) -> String {
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
    let d = date.format("%Y%m%d");
    let d2 = date.succ_opt().unwrap_or(date).format("%Y%m%d");
    let mut out = String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//NexoraHost//NexoraVault//DE\r\nCALSCALE:GREGORIAN\r\n");
    if let Some((method, _, _)) = invite {
        out.push_str(&format!("METHOD:{method}\r\n"));
    }
    out.push_str(&format!(
        "BEGIN:VEVENT\r\nUID:{uid}@nexoravault\r\nSEQUENCE:{sequence}\r\nDTSTAMP:{stamp}\r\nDTSTART;VALUE=DATE:{d}\r\nDTEND;VALUE=DATE:{d2}\r\nSUMMARY:{}\r\nTRANSP:TRANSPARENT\r\n",
        ics_escape(title)
    ));
    if let Some((_, organizer, attendee)) = invite {
        out.push_str(&format!(
            "ORGANIZER;CN=NexoraVault:mailto:{organizer}\r\nATTENDEE;CUTYPE=INDIVIDUAL;ROLE=REQ-PARTICIPANT;PARTSTAT=ACCEPTED;RSVP=FALSE:mailto:{attendee}\r\n"
        ));
    }
    if matches!(invite, Some(("CANCEL", _, _))) {
        out.push_str("STATUS:CANCELLED\r\n");
    } else {
        out.push_str(&format!("STATUS:CONFIRMED\r\nDESCRIPTION:{}\r\nURL:{url}\r\n", ics_escape(detail)));
        let m = remind_minutes(remind_days);
        out.push_str(&format!("BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:{}\r\nTRIGGER:-P{}DT{}H\r\nEND:VALARM\r\n", ics_escape(title), m / 1440, (m % 1440) / 60));
    }
    out.push_str("END:VEVENT\r\nEND:VCALENDAR\r\n");
    ics_fold(&out)
}

fn description(e: &Upcoming, url: &str) -> String {
    if e.detail.is_empty() {
        format!("{url}\n\nEingetragen von NexoraVault.")
    } else {
        format!("{}\n\n{url}\n\nEingetragen von NexoraVault.", e.detail)
    }
}

// ---------------------------------------------------------------- HTTP-Hilfen

/// Netzwerkfehler in einfache Worte fassen (statt „error sending request for url …“)
fn net_err(e: reqwest::Error) -> anyhow::Error {
    if e.is_timeout() {
        anyhow!("Der Kalender-Anbieter antwortet gerade nicht – NexoraVault versucht es in ein paar Minuten wieder")
    } else {
        anyhow!("Der Kalender-Anbieter ist nicht erreichbar – hat NexoraVault eine Internetverbindung?")
    }
}

/// Fehler eines Anbieters in einfache Worte fassen – technische Codes (z. B. „AADSTS…“ von
/// Microsoft) sieht niemand.
fn plain_error(status: u16, raw: &str) -> String {
    let ms = |code: &str| raw.contains(code);
    if ms("AADSTS700016") || ms("AADSTS50059") || ms("AADSTS90002") || raw.contains("invalid_client") || raw.contains("unauthorized_client") {
        return "Der Anbieter kennt die eingetragene App nicht – bitte unter Einstellungen → Kalender-Anbieter die Anwendungs- bzw. Client-ID prüfen.".into();
    }
    if ms("AADSTS7000218") || ms("AADSTS70002") {
        return "Bei Microsoft ist „Öffentliche Clientflows zulassen“ noch aus – unter Einstellungen → Kalender-Anbieter steht, wo man das einschaltet (Schritt 3).".into();
    }
    if ms("AADSTS65001") || ms("AADSTS90094") {
        return "Für dieses Microsoft-Konto muss ein Administrator der Firma den Zugriff erst erlauben.".into();
    }
    if raw.contains("accessNotConfigured") || raw.contains("has not been used in project") || raw.contains("SERVICE_DISABLED") {
        return "Bei Google ist die „Google Calendar API“ noch nicht aktiviert – unter Einstellungen → Kalender-Anbieter steht, wo das geht (Schritt 2).".into();
    }
    match status {
        403 => "Der Anbieter verweigert den Zugriff – bitte „Trennen“ und neu verbinden.".into(),
        404 | 410 => "Der Kalender wurde beim Anbieter nicht gefunden – er wird neu angelegt.".into(),
        429 => "Der Anbieter bremst gerade zu viele Anfragen – NexoraVault versucht es in ein paar Minuten wieder.".into(),
        500..=599 => "Der Anbieter hat gerade eine Störung – NexoraVault versucht es in ein paar Minuten wieder.".into(),
        _ => "Der Anbieter hat die Anfrage abgelehnt. Hilft es nicht, später erneut zu versuchen: „Trennen“ und neu verbinden.".into(),
    }
}

async fn read_json(res: reqwest::Response) -> anyhow::Result<Value> {
    let status = res.status();
    let body = res.text().await.unwrap_or_default();
    if status == StatusCode::UNAUTHORIZED {
        return Err(AuthExpired.into());
    }
    if !status.is_success() {
        tracing::warn!("Kalender-Anbieter {status}: {}", body.chars().take(400).collect::<String>());
        bail!("{}", plain_error(status.as_u16(), &body));
    }
    Ok(if body.trim().is_empty() { Value::Null } else { serde_json::from_str(&body).context("Antwort des Anbieters nicht lesbar")? })
}

/// OAuth-Token holen; `invalid_grant` heißt: Anmeldung widerrufen oder abgelaufen.
async fn token_request(url: &str, form: &[(&str, &str)]) -> anyhow::Result<Value> {
    let res = HTTP.post(url).form(form).send().await.map_err(net_err)?;
    let status = res.status();
    let v: Value = res.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        if v["error"].as_str() == Some("invalid_grant") {
            return Err(AuthExpired.into());
        }
        tracing::warn!("Anmeldung beim Kalender-Anbieter {status}: {v}");
        bail!("{}", plain_error(status.as_u16(), &v.to_string()));
    }
    Ok(v)
}

// ---------------------------------------------------------------- CalDAV

fn re_href(prop: &str) -> regex::Regex {
    regex::Regex::new(&format!(r"(?is)<(?:[\w-]+:)?{prop}\b[^>]*>\s*<(?:[\w-]+:)?href\b[^>]*>\s*([^<\s]+)\s*<")).expect("Regex")
}

/// CalDAV-Anfrage mit Basic-Auth; Weiterleitungen werden selbst verfolgt, damit PROPFIND & Co.
/// nicht wie bei Browsern zu GET werden.
async fn dav(method: &str, url: &Url, cfg: &Config, depth: Option<&str>, body: Option<(&str, String)>) -> anyhow::Result<(StatusCode, Url, String)> {
    let mut url = url.clone();
    for _ in 0..5 {
        let mut req = HTTP.request(Method::from_bytes(method.as_bytes())?, url.clone()).basic_auth(&cfg.username, Some(&cfg.password));
        if let Some(d) = depth {
            req = req.header("Depth", d);
        }
        if let Some((ct, b)) = &body {
            req = req.header("Content-Type", *ct).body(b.clone());
        }
        let res = req.send().await.map_err(|e| if e.is_timeout() { anyhow!("Der Kalender-Server antwortet nicht") } else { anyhow!("Der Kalender-Server {} ist nicht erreichbar – stimmt die Adresse?", url.host_str().unwrap_or("")) })?;
        let status = res.status();
        if status.is_redirection() {
            let loc = res.headers().get("location").and_then(|v| v.to_str().ok()).ok_or_else(|| anyhow!("Weiterleitung ohne Ziel"))?;
            url = url.join(loc)?;
            continue;
        }
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(AuthExpired.into());
        }
        let text = res.text().await.unwrap_or_default();
        return Ok((status, url, text));
    }
    bail!("Zu viele Weiterleitungen beim Kalender-Server")
}

const PROPFIND: &str = r#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:prop><d:current-user-principal/><c:calendar-home-set/></d:prop></d:propfind>"#;

/// Wo liegen die Kalender des Nutzers? (calendar-home-set, notfalls über current-user-principal
/// oder /.well-known/caldav)
async fn caldav_home(cfg: &Config) -> anyhow::Result<Url> {
    let start = Url::parse(cfg.url.trim()).context("Die Server-Adresse ist ungültig – sie muss mit https:// beginnen")?;
    let mut tries = vec![start.clone()];
    if let Ok(w) = start.join("/.well-known/caldav") {
        tries.push(w);
    }
    let home_re = re_href("calendar-home-set");
    let principal_re = re_href("current-user-principal");
    for url in tries {
        let (status, at, body) = match dav("PROPFIND", &url, cfg, Some("0"), Some(("application/xml; charset=utf-8", PROPFIND.into()))).await {
            Ok(r) => r,
            Err(e) if e.is::<AuthExpired>() => return Err(e),
            Err(_) => continue,
        };
        if status.as_u16() != 207 {
            continue;
        }
        if let Some(h) = home_re.captures(&body) {
            return Ok(at.join(&h[1])?);
        }
        if let Some(p) = principal_re.captures(&body) {
            let principal = at.join(&p[1])?;
            let (st, at2, body2) = dav("PROPFIND", &principal, cfg, Some("0"), Some(("application/xml; charset=utf-8", PROPFIND.into()))).await?;
            if st.as_u16() == 207 {
                if let Some(h) = home_re.captures(&body2) {
                    return Ok(at2.join(&h[1])?);
                }
            }
        }
    }
    bail!("Unter dieser Adresse wurde kein Kalender-Server (CalDAV) gefunden – bitte die Adresse prüfen")
}

/// Fehler bei der ersten Prüfung verständlich machen (falsches Passwort vs. Server nicht gefunden)
fn caldav_login_error(e: anyhow::Error, icloud: bool) -> ApiError {
    if e.is::<AuthExpired>() {
        bad(if icloud {
            "Apple-ID oder Passwort stimmt nicht. Wichtig: Hier gehört ein app-spezifisches Passwort hin, nicht dein normales Apple-Passwort (appleid.apple.com → Anmelden und Sicherheit → App-spezifische Passwörter)."
        } else {
            "Benutzer oder Passwort stimmt nicht"
        })
    } else {
        bad(format!("{e:#}"))
    }
}

async fn caldav_create(cfg: &Config) -> anyhow::Result<String> {
    let home = caldav_home(cfg).await?;
    let home = if home.path().ends_with('/') { home } else { Url::parse(&format!("{home}/"))? };
    let cal = home.join(&format!("{}/", new_id()))?;
    let body = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><c:mkcalendar xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav" xmlns:a="http://apple.com/ns/ical/"><d:set><d:prop><d:displayname>{CAL_NAME}</d:displayname><a:calendar-color>#7C3AEDFF</a:calendar-color><c:supported-calendar-component-set><c:comp name="VEVENT"/></c:supported-calendar-component-set></d:prop></d:set></c:mkcalendar>"#
    );
    let (status, _, text) = dav("MKCALENDAR", &cal, cfg, None, Some(("application/xml; charset=utf-8", body))).await?;
    if !status.is_success() {
        tracing::debug!("MKCALENDAR {status}: {text}");
        bail!("Der Kalender-Server lässt keinen neuen Kalender anlegen. Bitte prüfen, ob dein Konto dort Kalender anlegen darf.");
    }
    Ok(cal.to_string())
}

// ---------------------------------------------------------------- Anbieter

/// Ein verbundenes Konto während eines Abgleichs (mit frischem Zugangs-Token)
struct Conn {
    provider: String,
    cfg: Config,
    token: String,
}

impl Conn {
    async fn open(state: &AppState, provider: &str, mut cfg: Config) -> anyhow::Result<Conn> {
        let token = match provider {
            "microsoft" => {
                let a = apps(state).await;
                let v = token_request(&format!("{MS_LOGIN}/token"), &[("grant_type", "refresh_token"), ("client_id", &a.microsoft_client_id), ("refresh_token", &cfg.refresh_token), ("scope", MS_SCOPE)]).await?;
                if let Some(r) = v["refresh_token"].as_str() {
                    cfg.refresh_token = r.to_string(); // Microsoft tauscht den Refresh-Token mit aus
                }
                v["access_token"].as_str().unwrap_or("").to_string()
            }
            "google" => {
                let a = apps(state).await;
                let v = token_request(
                    G_TOKEN,
                    &[("grant_type", "refresh_token"), ("client_id", &a.google_client_id), ("client_secret", &a.google_client_secret), ("refresh_token", &cfg.refresh_token)],
                )
                .await?;
                v["access_token"].as_str().unwrap_or("").to_string()
            }
            _ => String::new(),
        };
        Ok(Conn { provider: provider.to_string(), cfg, token })
    }

    async fn ensure_calendar(&mut self) -> anyhow::Result<bool> {
        if !self.cfg.calendar.is_empty() {
            return Ok(false);
        }
        self.cfg.calendar = match self.provider.as_str() {
            "caldav" => caldav_create(&self.cfg).await?,
            "microsoft" => {
                let v = read_json(HTTP.post(format!("{GRAPH}/me/calendars")).bearer_auth(&self.token).json(&json!({"name": CAL_NAME, "color": "lightPurple"})).send().await.map_err(net_err)?).await;
                match v {
                    Ok(v) => v["id"].as_str().unwrap_or("").to_string(),
                    Err(_) => {
                        // Gibt es ihn schon (Name vergeben)? Dann den vorhandenen nehmen.
                        let list = read_json(HTTP.get(format!("{GRAPH}/me/calendars?$top=100")).bearer_auth(&self.token).send().await.map_err(net_err)?).await?;
                        list["value"].as_array().into_iter().flatten().find(|c| c["name"] == CAL_NAME).and_then(|c| c["id"].as_str()).map(str::to_string).ok_or_else(|| anyhow!("Kalender konnte bei Microsoft nicht angelegt werden"))?
                    }
                }
            }
            "google" => {
                let tz = std::env::var("TZ").ok().filter(|t| t.contains('/')).unwrap_or_else(|| "Europe/Berlin".into());
                let v = read_json(HTTP.post(format!("{G_API}/calendars")).bearer_auth(&self.token).json(&json!({"summary": CAL_NAME, "timeZone": tz})).send().await.map_err(net_err)?).await?;
                v["id"].as_str().unwrap_or("").to_string()
            }
            _ => return Ok(false),
        };
        if self.cfg.calendar.is_empty() {
            bail!("Kalender konnte nicht angelegt werden");
        }
        Ok(true)
    }

    /// Termin eintragen oder ändern; liefert die ID beim Anbieter
    async fn upsert(&self, ev: &Ev<'_>, sequence: i64, remote: &str, public_url: &str) -> anyhow::Result<String> {
        let e = ev.e;
        let url = link(public_url, e.kind, &e.id);
        let date = e.date.format("%Y-%m-%d").to_string();
        let next = e.date.succ_opt().unwrap_or(e.date).format("%Y-%m-%d").to_string();
        match self.provider.as_str() {
            "caldav" => {
                let href = if remote.is_empty() { Url::parse(&self.cfg.calendar)?.join(&format!("{}.ics", ev.uid))?.to_string() } else { remote.to_string() };
                let ics = vcalendar(&ev.uid, &e.title, &e.detail, e.date, e.remind_days, sequence, &url, None);
                let (status, _, _) = dav("PUT", &Url::parse(&href)?, &self.cfg, None, Some(("text/calendar; charset=utf-8", ics))).await?;
                match status.as_u16() {
                    200..=299 => Ok(href),
                    404 | 409 => Err(CalendarGone.into()),
                    s => {
                        tracing::warn!("CalDAV PUT {s}");
                        bail!("Der Kalender-Server hat einen Termin nicht angenommen – NexoraVault versucht es in ein paar Minuten wieder")
                    }
                }
            }
            "microsoft" => {
                let body = json!({
                    "subject": e.title,
                    "body": {"contentType": "text", "content": description(e, &url)},
                    "start": {"dateTime": format!("{date}T00:00:00"), "timeZone": "UTC"},
                    "end": {"dateTime": format!("{next}T00:00:00"), "timeZone": "UTC"},
                    "isAllDay": true,
                    "showAs": "free",
                    "isReminderOn": true,
                    "reminderMinutesBeforeStart": remind_minutes(e.remind_days),
                });
                let req = if remote.is_empty() {
                    HTTP.post(format!("{GRAPH}/me/calendars/{}/events", self.cfg.calendar))
                } else {
                    HTTP.patch(format!("{GRAPH}/me/events/{remote}"))
                };
                let res = req.bearer_auth(&self.token).json(&body).send().await.map_err(net_err)?;
                if res.status() == StatusCode::NOT_FOUND {
                    return Err(CalendarGone.into());
                }
                let v = read_json(res).await?;
                Ok(v["id"].as_str().unwrap_or(remote).to_string())
            }
            "google" => {
                let body = json!({
                    "summary": e.title,
                    "description": description(e, &url),
                    "start": {"date": date},
                    "end": {"date": next},
                    "transparency": "transparent",
                    "status": "confirmed",
                    "reminders": {"useDefault": false, "overrides": [{"method": "popup", "minutes": remind_minutes(e.remind_days).min(40320)}]},
                    "source": {"title": "NexoraVault", "url": url},
                });
                let cal = &self.cfg.calendar;
                let req = if remote.is_empty() { HTTP.post(format!("{G_API}/calendars/{cal}/events")) } else { HTTP.put(format!("{G_API}/calendars/{cal}/events/{remote}")) };
                let res = req.bearer_auth(&self.token).json(&body).send().await.map_err(net_err)?;
                if res.status() == StatusCode::NOT_FOUND {
                    return Err(CalendarGone.into());
                }
                let v = read_json(res).await?;
                Ok(v["id"].as_str().unwrap_or(remote).to_string())
            }
            p => bail!("Unbekannter Kalender-Anbieter {p}"),
        }
    }

    async fn delete(&self, remote: &str) -> anyhow::Result<()> {
        if remote.is_empty() {
            return Ok(());
        }
        let status = match self.provider.as_str() {
            "caldav" => dav("DELETE", &Url::parse(remote)?, &self.cfg, None, None).await?.0,
            "microsoft" => HTTP.delete(format!("{GRAPH}/me/events/{remote}")).bearer_auth(&self.token).send().await.map_err(net_err)?.status(),
            "google" => HTTP.delete(format!("{G_API}/calendars/{}/events/{remote}", self.cfg.calendar)).bearer_auth(&self.token).send().await.map_err(net_err)?.status(),
            _ => return Ok(()),
        };
        match status.as_u16() {
            200..=299 | 404 | 410 => Ok(()),
            401 => Err(AuthExpired.into()),
            s => {
                tracing::warn!("Kalender DELETE {s}");
                bail!("Ein erledigter Termin konnte nicht aus dem Kalender gelöscht werden – NexoraVault versucht es in ein paar Minuten wieder")
            }
        }
    }

    async fn delete_calendar(&self) -> anyhow::Result<()> {
        if self.cfg.calendar.is_empty() {
            return Ok(());
        }
        let status = match self.provider.as_str() {
            "caldav" => dav("DELETE", &Url::parse(&self.cfg.calendar)?, &self.cfg, None, None).await?.0,
            "microsoft" => HTTP.delete(format!("{GRAPH}/me/calendars/{}", self.cfg.calendar)).bearer_auth(&self.token).send().await.map_err(net_err)?.status(),
            "google" => HTTP.delete(format!("{G_API}/calendars/{}", self.cfg.calendar)).bearer_auth(&self.token).send().await.map_err(net_err)?.status(),
            _ => return Ok(()),
        };
        if !(status.is_success() || status.as_u16() == 404 || status.as_u16() == 410) {
            bail!("Kalender konnte beim Anbieter nicht gelöscht werden");
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- Abgleich

pub async fn run(state: AppState) {
    tokio::time::sleep(Duration::from_secs(45)).await;
    loop {
        if let Err(e) = sync_all(&state).await {
            tracing::warn!("Kalender-Abgleich: {e:#}");
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(300)) => {}
            _ = WAKE.notified() => {}
        }
    }
}

async fn sync_all(state: &AppState) -> anyhow::Result<()> {
    let _guard = RUNNING.lock().await;
    // Verbunden – oder E-Mail ausgeschaltet, aber Termine stehen noch aus, die abgesagt werden müssen
    let users: Vec<(String, String, bool)> = sqlx::query_as(
        "SELECT id, cal_provider, disabled = 0 FROM users
         WHERE cal_provider <> '' OR EXISTS (SELECT 1 FROM cal_events c WHERE c.user_id = users.id)",
    )
    .fetch_all(&state.db)
    .await?;
    for (user, provider, active) in users {
        let res = sync_user(state, &user, if active { &provider } else { "" }).await;
        let error = match &res {
            Ok(()) => String::new(),
            Err(e) => format!("{e:#}"),
        };
        sqlx::query("UPDATE users SET cal_error = ?, cal_synced_at = CASE WHEN ? = '' THEN ? ELSE cal_synced_at END WHERE id = ?")
            .bind(&error)
            .bind(&error)
            .bind(now())
            .bind(&user)
            .execute(&state.db)
            .await?;
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Stored {
    uid: String,
    target: String,
    remote_id: String,
    title: String,
    date: String,
    hash: String,
    sequence: i64,
}

async fn sync_user(state: &AppState, user: &str, provider: &str) -> anyhow::Result<()> {
    let (_, cfg) = load_config(state, user).await?;
    let res = if provider.is_empty() || provider == "mail" { sync_mail(state, user, provider == "mail", &cfg).await } else { sync_api(state, user, provider, cfg).await };
    if let Err(e) = &res {
        if e.is::<CalendarGone>() {
            // Kalender beim Anbieter gelöscht: neu anlegen und alles neu eintragen
            let (_, mut cfg) = load_config(state, user).await?;
            cfg.calendar.clear();
            save_config(state, user, &cfg).await?;
            sqlx::query("DELETE FROM cal_events WHERE user_id = ?").bind(user).execute(&state.db).await?;
            wake();
        }
    }
    res
}

async fn stored(state: &AppState, user: &str) -> anyhow::Result<Vec<Stored>> {
    Ok(sqlx::query_as("SELECT uid, target, remote_id, title, date, hash, sequence FROM cal_events WHERE user_id = ?").bind(user).fetch_all(&state.db).await?)
}

async fn remember(state: &AppState, user: &str, uid: &str, target: &str, remote: &str, e: &Upcoming, sequence: i64) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO cal_events (user_id, uid, target, remote_id, title, date, hash, sequence) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (user_id, uid) DO UPDATE SET target = excluded.target, remote_id = excluded.remote_id, title = excluded.title,
           date = excluded.date, hash = excluded.hash, sequence = excluded.sequence",
    )
    .bind(user)
    .bind(uid)
    .bind(target)
    .bind(remote)
    .bind(&e.title)
    .bind(e.date.format("%Y-%m-%d").to_string())
    .bind(hash_of(e))
    .bind(sequence)
    .execute(&state.db)
    .await?;
    Ok(())
}

async fn forget(state: &AppState, user: &str, uid: &str) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM cal_events WHERE user_id = ? AND uid = ?").bind(user).bind(uid).execute(&state.db).await?;
    Ok(())
}

/// Über einen Anbieter (CalDAV, Microsoft, Google)
async fn sync_api(state: &AppState, user: &str, provider: &str, cfg: Config) -> anyhow::Result<()> {
    let events = wanted(state, user).await?;
    let rows = stored(state, user).await?;
    let by_uid: HashMap<String, &Upcoming> = events.iter().map(|e| (uid_of(e), e)).collect();
    let today = today();
    let work = cfg.calendar.is_empty()
        || events.iter().any(|e| rows.iter().find(|r| r.uid == uid_of(e)).is_none_or(|r| r.hash != hash_of(e)))
        || rows.iter().any(|r| !by_uid.contains_key(&r.uid));
    if !work {
        return Ok(()); // nichts zu tun – keine Anmeldung beim Anbieter nötig
    }
    let mut conn = Conn::open(state, provider, cfg).await?;
    if conn.ensure_calendar().await? {
        sqlx::query("DELETE FROM cal_events WHERE user_id = ?").bind(user).execute(&state.db).await?;
    }
    save_config(state, user, &conn.cfg).await?; // neuer Kalender bzw. neuer Refresh-Token
    let rows = stored(state, user).await?;
    let mut budget = 60;
    // Nicht mehr gewünscht: kommende Termine löschen, vergangene stehen lassen
    for r in &rows {
        if by_uid.contains_key(&r.uid) {
            continue;
        }
        let date = NaiveDate::parse_from_str(&r.date, "%Y-%m-%d").unwrap_or(today);
        if date >= today {
            if budget == 0 {
                return Ok(());
            }
            budget -= 1;
            conn.delete(&r.remote_id).await?;
        }
        forget(state, user, &r.uid).await?;
    }
    let known: HashMap<&str, &Stored> = rows.iter().map(|r| (r.uid.as_str(), r)).collect();
    for e in &events {
        let uid = uid_of(e);
        let (remote, sequence) = match known.get(uid.as_str()) {
            Some(r) if r.hash == hash_of(e) => continue,
            Some(r) => (r.remote_id.as_str(), r.sequence + 1),
            None => ("", 0),
        };
        if budget == 0 {
            return Ok(());
        }
        budget -= 1;
        let id = conn.upsert(&Ev { uid: uid.clone(), e }, sequence, remote, &state.cfg.public_url).await?;
        remember(state, user, &uid, provider, &id, e, sequence).await?;
    }
    Ok(())
}

/// Als Einladung per E-Mail (iMIP): Änderungen mit höherer SEQUENCE, Absagen mit METHOD:CANCEL
async fn sync_mail(state: &AppState, user: &str, enabled: bool, cfg: &Config) -> anyhow::Result<()> {
    let Some(organizer) = crate::mail::sender_address(state).await else {
        bail!("Der E-Mail-Versand ist nicht eingerichtet (Einstellungen → E-Mail-Versand)")
    };
    let to = cfg.to.trim();
    if enabled && to.parse::<lettre::Address>().is_err() {
        bail!("Keine gültige E-Mail-Adresse für die Einladungen");
    }
    let today = today();
    let events = if enabled { wanted(state, user).await? } else { Vec::new() };
    let by_uid: HashMap<String, &Upcoming> = events.iter().map(|e| (uid_of(e), e)).collect();
    let mut budget = 10; // je 5 Minuten – verteilt den Versand beim Einschalten
    let mut kept: HashMap<String, Stored> = HashMap::new();
    for s in stored(state, user).await? {
        if by_uid.contains_key(&s.uid) && s.target.eq_ignore_ascii_case(to) {
            kept.insert(s.uid.clone(), s);
            continue;
        }
        let date = NaiveDate::parse_from_str(&s.date, "%Y-%m-%d").unwrap_or(today);
        if date >= today && s.target.contains('@') {
            if budget == 0 {
                return Ok(());
            }
            budget -= 1;
            let ics = vcalendar(&s.uid, &s.title, "", date, 0, s.sequence + 1, "", Some(("CANCEL", &organizer, &s.target)));
            let body = format!("Dieser Termin wurde in NexoraVault erledigt, gelöscht oder aus dem Kalender genommen:\n\n{} – {}\n", s.title, date.format("%d.%m.%Y"));
            crate::mail::send_invite(state, &s.target, &format!("Abgesagt: {}", s.title), body, ics, "CANCEL").await.map_err(|e| anyhow!(crate::mail::smtp_plain(&e)))?;
        }
        forget(state, user, &s.uid).await?;
    }
    for e in &events {
        let uid = uid_of(e);
        let sequence = match kept.get(&uid) {
            Some(s) if s.hash == hash_of(e) => continue,
            Some(s) => s.sequence + 1,
            None => 0,
        };
        if budget == 0 {
            return Ok(());
        }
        budget -= 1;
        let url = link(&state.cfg.public_url, e.kind, &e.id);
        let ics = vcalendar(&uid, &e.title, &e.detail, e.date, e.remind_days, sequence, &url, Some(("REQUEST", &organizer, to)));
        let body = format!("{}\n{}\n\n{}\n\nDiesen Termin hat NexoraVault in deinen Kalender eingetragen.\n", e.title, e.date.format("%d.%m.%Y"), description(e, &url));
        let subject = format!("{}{} – {}", if sequence > 0 { "Geändert: " } else { "" }, e.title, e.date.format("%d.%m.%Y"));
        crate::mail::send_invite(state, to, &subject, body, ics, "REQUEST").await.map_err(|e| anyhow!(crate::mail::smtp_plain(&e)))?;
        remember(state, user, &uid, to, "", e, sequence).await?;
    }
    Ok(())
}

// ---------------------------------------------------------------- API: Status

pub async fn status_json(state: &AppState, user: &str) -> anyhow::Result<Value> {
    let (provider, account, error, synced_at, raw): (String, String, String, Option<String>, Option<String>) =
        sqlx::query_as("SELECT cal_provider, cal_account, cal_error, cal_synced_at, cal_config FROM users WHERE id = ?").bind(user).fetch_one(&state.db).await?;
    let cfg: Config = unseal(state, raw);
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM cal_events WHERE user_id = ? AND target = ?")
        .bind(user)
        .bind(if provider == "mail" { cfg.to.as_str() } else { provider.as_str() })
        .fetch_one(&state.db)
        .await?;
    let pending = if provider.is_empty() {
        0
    } else {
        let events = wanted(state, user).await.unwrap_or_default();
        let sent: HashMap<String, String> = sqlx::query_as::<_, (String, String)>("SELECT uid, hash FROM cal_events WHERE user_id = ?").bind(user).fetch_all(&state.db).await?.into_iter().collect();
        events.iter().filter(|e| sent.get(&uid_of(e)) != Some(&hash_of(e))).count()
    };
    let a = apps(state).await;
    Ok(json!({
        "provider": provider,
        "account": account,
        "error": error,
        "synced_at": synced_at,
        "count": count,
        "pending": pending,
        "available": {
            "microsoft": !a.microsoft_client_id.is_empty(),
            "google": !a.google_client_id.is_empty() && !a.google_client_secret.is_empty(),
            "mail": crate::mail::configured(state).await,
        },
    }))
}

pub async fn status(State(state): State<AppState>, user: CurrentUser) -> ApiResult<Json<Value>> {
    Ok(Json(status_json(&state, &user.id).await?))
}

async fn ensure_free(state: &AppState, user: &str) -> ApiResult<()> {
    let p: String = sqlx::query_scalar("SELECT cal_provider FROM users WHERE id = ?").bind(user).fetch_one(&state.db).await?;
    if !p.is_empty() {
        return Err(bad("Es ist schon ein Kalender verbunden – erst trennen, dann neu verbinden"));
    }
    Ok(())
}

async fn connect(state: &AppState, user: &str, provider: &str, account: &str, cfg: &Config) -> ApiResult<Json<Value>> {
    sqlx::query("UPDATE users SET cal_provider = ?, cal_account = ?, cal_config = ?, cal_pending = NULL, cal_error = '', cal_synced_at = NULL WHERE id = ?")
        .bind(provider)
        .bind(account)
        .bind(seal(state, cfg)?)
        .bind(user)
        .execute(&state.db)
        .await?;
    // Reste einer früheren Verbindung zu einem Anbieter gehören nicht zu diesem Kalender
    sqlx::query("DELETE FROM cal_events WHERE user_id = ? AND target NOT LIKE '%@%'").bind(user).execute(&state.db).await?;
    crate::audit::log(&state.db, Some(user), None, "calendar.connect", provider, account).await;
    wake();
    Ok(Json(status_json(state, user).await?))
}

// ---------------------------------------------------------------- API: CalDAV / Apple

#[derive(Deserialize)]
pub struct CaldavBody {
    /// "icloud" oder "custom"
    preset: String,
    #[serde(default)]
    url: String,
    username: String,
    password: String,
}

pub async fn connect_caldav(State(state): State<AppState>, user: CurrentUser, Json(b): Json<CaldavBody>) -> ApiResult<Json<Value>> {
    ensure_free(&state, &user.id).await?;
    let icloud = b.preset == "icloud";
    let url = if icloud { ICLOUD.to_string() } else { b.url.trim().to_string() };
    if !icloud && !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(bad("Bitte die Adresse des Kalender-Servers angeben, z. B. https://cloud.example.com/remote.php/dav"));
    }
    if b.username.trim().is_empty() || b.password.is_empty() {
        return Err(bad("Bitte Benutzer und Passwort eintragen"));
    }
    // App-spezifische Passwörter von Apple werden oft mit Leerzeichen kopiert
    let password = if icloud { b.password.replace(' ', "") } else { b.password.clone() };
    let mut cfg = Config { url, username: b.username.trim().into(), password, ..Default::default() };
    // Gleich prüfen und den Kalender anlegen – Fehler sieht man sofort, nicht erst im Hintergrund
    cfg.calendar = caldav_create(&cfg).await.map_err(|e| caldav_login_error(e, icloud))?;
    let host = if icloud { "iCloud".to_string() } else { Url::parse(&cfg.url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default() };
    let account = format!("{} ({host})", cfg.username);
    connect(&state, &user.id, "caldav", &account, &cfg).await
}

// ---------------------------------------------------------------- API: Microsoft (Gerätecode)

pub async fn microsoft_start(State(state): State<AppState>, user: CurrentUser) -> ApiResult<Json<Value>> {
    ensure_free(&state, &user.id).await?;
    let a = apps(&state).await;
    if a.microsoft_client_id.is_empty() {
        return Err(bad("Microsoft ist noch nicht eingerichtet – der Administrator kann das unter Einstellungen → Kalender-Anbieter tun"));
    }
    let res = HTTP.post(format!("{MS_LOGIN}/devicecode")).form(&[("client_id", a.microsoft_client_id.as_str()), ("scope", MS_SCOPE)]).send().await.map_err(net_err)?;
    let v = read_json(res).await.map_err(|e| bad(format!("{e:#}")))?;
    let p = Pending {
        kind: "microsoft".into(),
        device_code: v["device_code"].as_str().unwrap_or("").into(),
        expires: chrono::Utc::now().timestamp() + v["expires_in"].as_i64().unwrap_or(900),
        ..Default::default()
    };
    sqlx::query("UPDATE users SET cal_pending = ? WHERE id = ?").bind(seal(&state, &p)?).bind(&user.id).execute(&state.db).await?;
    Ok(Json(json!({
        "user_code": v["user_code"],
        "verification_uri": v["verification_uri"].as_str().unwrap_or("https://microsoft.com/devicelogin"),
        "interval": v["interval"].as_i64().unwrap_or(5),
        "expires_in": v["expires_in"].as_i64().unwrap_or(900),
    })))
}

/// Vom Browser alle paar Sekunden gefragt: Hat der Nutzer den Code schon bestätigt?
pub async fn microsoft_poll(State(state): State<AppState>, user: CurrentUser) -> ApiResult<Json<Value>> {
    let raw: Option<String> = sqlx::query_scalar("SELECT cal_pending FROM users WHERE id = ?").bind(&user.id).fetch_one(&state.db).await?;
    let p: Pending = unseal(&state, raw);
    if p.kind != "microsoft" || p.device_code.is_empty() {
        return Ok(Json(json!({"state": "expired"})));
    }
    if chrono::Utc::now().timestamp() > p.expires {
        return Ok(Json(json!({"state": "expired"})));
    }
    let a = apps(&state).await;
    let res = HTTP
        .post(format!("{MS_LOGIN}/token"))
        .form(&[("grant_type", "urn:ietf:params:oauth:grant-type:device_code"), ("client_id", a.microsoft_client_id.as_str()), ("device_code", p.device_code.as_str())])
        .send()
        .await
        .map_err(anyhow::Error::from)?;
    let v: Value = res.json().await.unwrap_or(Value::Null);
    match v["error"].as_str() {
        Some("authorization_pending") | Some("slow_down") => return Ok(Json(json!({"state": "pending"}))),
        Some("expired_token") | Some("code_expired") => return Ok(Json(json!({"state": "expired"}))),
        Some("authorization_declined") | Some("access_denied") => return Ok(Json(json!({"state": "declined"}))),
        Some(_) => return Err(bad(plain_error(400, &v.to_string()))),
        None => {}
    }
    let token = v["access_token"].as_str().unwrap_or("");
    let me = read_json(HTTP.get(format!("{GRAPH}/me")).bearer_auth(token).send().await.map_err(net_err)?).await.unwrap_or(Value::Null);
    let account = me["mail"].as_str().or(me["userPrincipalName"].as_str()).unwrap_or("Microsoft-Konto").to_string();
    let cfg = Config { refresh_token: v["refresh_token"].as_str().unwrap_or("").into(), ..Default::default() };
    let mut s = connect(&state, &user.id, "microsoft", &account, &cfg).await?;
    s.0["state"] = json!("done");
    Ok(s)
}

// ---------------------------------------------------------------- API: Google

pub async fn google_start(State(state): State<AppState>, user: CurrentUser) -> ApiResult<Json<Value>> {
    ensure_free(&state, &user.id).await?;
    let a = apps(&state).await;
    if a.google_client_id.is_empty() || a.google_client_secret.is_empty() {
        return Err(bad("Google ist noch nicht eingerichtet – der Administrator kann das unter Einstellungen → Kalender-Anbieter tun"));
    }
    let verifier = random_token(48);
    let challenge = B64.encode(<sha2::Sha256 as sha2::Digest>::digest(verifier.as_bytes()));
    let st = random_token(16);
    let p = Pending { kind: "google".into(), verifier, state: st.clone(), expires: chrono::Utc::now().timestamp() + 1800, ..Default::default() };
    sqlx::query("UPDATE users SET cal_pending = ? WHERE id = ?").bind(seal(&state, &p)?).bind(&user.id).execute(&state.db).await?;
    let mut url = Url::parse(G_AUTH).map_err(anyhow::Error::from)?;
    url.query_pairs_mut()
        .append_pair("client_id", &a.google_client_id)
        .append_pair("redirect_uri", G_REDIRECT)
        .append_pair("response_type", "code")
        .append_pair("scope", G_SCOPE)
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent")
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", &st);
    Ok(Json(json!({"url": url.to_string()})))
}

#[derive(Deserialize)]
pub struct GoogleFinish {
    /// Die Adresse aus der Browserzeile nach der Anmeldung (oder nur der Code)
    response: String,
}

pub async fn google_finish(State(state): State<AppState>, user: CurrentUser, Json(b): Json<GoogleFinish>) -> ApiResult<Json<Value>> {
    ensure_free(&state, &user.id).await?;
    let raw: Option<String> = sqlx::query_scalar("SELECT cal_pending FROM users WHERE id = ?").bind(&user.id).fetch_one(&state.db).await?;
    let p: Pending = unseal(&state, raw);
    if p.kind != "google" || chrono::Utc::now().timestamp() > p.expires {
        return Err(bad("Die Anmeldung ist abgelaufen – bitte noch einmal „Mit Google anmelden“ klicken"));
    }
    let input = b.response.trim();
    let (code, got_state, error) = match Url::parse(input) {
        Ok(u) => {
            let q: HashMap<String, String> = u.query_pairs().into_owned().collect();
            (q.get("code").cloned().unwrap_or_default(), q.get("state").cloned(), q.get("error").cloned())
        }
        Err(_) => (input.to_string(), None, None),
    };
    if let Some(e) = error {
        return Err(bad(if e == "access_denied" { "Die Anmeldung wurde bei Google abgebrochen".to_string() } else { format!("Google meldet: {e}") }));
    }
    if code.is_empty() {
        return Err(bad("In der eingefügten Adresse steht kein Anmelde-Code – bitte die komplette Adresse aus der Browserzeile kopieren"));
    }
    if got_state.is_some_and(|s| s != p.state) {
        return Err(bad("Diese Adresse gehört zu einer älteren Anmeldung – bitte noch einmal „Mit Google anmelden“ klicken"));
    }
    let a = apps(&state).await;
    let v = token_request(
        G_TOKEN,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("client_id", &a.google_client_id),
            ("client_secret", &a.google_client_secret),
            ("redirect_uri", G_REDIRECT),
            ("code_verifier", &p.verifier),
        ],
    )
    .await
    .map_err(|e| bad(if e.is::<AuthExpired>() { "Der Anmelde-Code ist abgelaufen oder wurde schon benutzt – bitte noch einmal anmelden".to_string() } else { format!("{e:#}") }))?;
    let refresh = v["refresh_token"].as_str().unwrap_or("");
    if refresh.is_empty() {
        return Err(bad("Google hat keinen dauerhaften Zugang erteilt – bitte noch einmal anmelden"));
    }
    if !v["scope"].as_str().unwrap_or("").contains("calendar") {
        return Err(bad("Bei der Google-Anmeldung wurde der Zugriff auf den Kalender nicht erlaubt – bitte noch einmal anmelden und das Häkchen beim Kalender setzen"));
    }
    // E-Mail-Adresse nur zur Anzeige aus dem ID-Token (kommt direkt von Google über HTTPS)
    let account = v["id_token"]
        .as_str()
        .and_then(|t| t.split('.').nth(1))
        .and_then(|p| B64.decode(p.trim_end_matches('=')).ok())
        .and_then(|j| serde_json::from_slice::<Value>(&j).ok())
        .and_then(|c| c["email"].as_str().map(str::to_string))
        .unwrap_or_else(|| "Google-Konto".into());
    let cfg = Config { refresh_token: refresh.into(), ..Default::default() };
    connect(&state, &user.id, "google", &account, &cfg).await
}

// ---------------------------------------------------------------- API: E-Mail, Abgleich, Trennen

#[derive(Deserialize)]
pub struct MailBody {
    to: String,
}

pub async fn connect_mail(State(state): State<AppState>, user: CurrentUser, Json(b): Json<MailBody>) -> ApiResult<Json<Value>> {
    ensure_free(&state, &user.id).await?;
    if !crate::mail::configured(&state).await {
        return Err(bad("Dafür muss der E-Mail-Versand eingerichtet sein (Einstellungen → E-Mail-Versand)"));
    }
    let to = if b.to.trim().is_empty() { user.email.trim().to_string() } else { b.to.trim().to_string() };
    if to.parse::<lettre::Address>().is_err() {
        return Err(bad("Bitte eine gültige E-Mail-Adresse eintragen"));
    }
    connect(&state, &user.id, "mail", &to.clone(), &Config { to, ..Default::default() }).await
}

pub async fn sync_now(State(state): State<AppState>, user: CurrentUser) -> ApiResult<Json<Value>> {
    wake();
    Ok(Json(status_json(&state, &user.id).await?))
}

/// Alle Termine noch einmal eintragen (z. B. nach versehentlichem Löschen im Kalender)
pub async fn resend(State(state): State<AppState>, user: CurrentUser) -> ApiResult<Json<Value>> {
    sqlx::query("UPDATE cal_events SET hash = '' WHERE user_id = ?").bind(&user.id).execute(&state.db).await?;
    wake();
    Ok(Json(status_json(&state, &user.id).await?))
}

/// Trennen: Bei Anbietern den Kalender „NexoraVault Fristen“ dort löschen; bei E-Mail gehen
/// Absagen raus (im Hintergrund).
pub async fn disconnect(State(state): State<AppState>, user: CurrentUser) -> ApiResult<Json<Value>> {
    let _guard = RUNNING.lock().await;
    let (provider, cfg) = load_config(&state, &user.id).await?;
    let mut warning = String::new();
    if matches!(provider.as_str(), "caldav" | "microsoft" | "google") {
        let removed = async {
            let conn = Conn::open(&state, &provider, cfg).await?;
            conn.delete_calendar().await
        }
        .await;
        if let Err(e) = removed {
            tracing::warn!("Kalender trennen: {e:#}");
            warning = format!("Getrennt. Den Kalender „{CAL_NAME}“ konnte NexoraVault beim Anbieter nicht löschen – du kannst ihn dort selbst entfernen.");
        }
        sqlx::query("DELETE FROM cal_events WHERE user_id = ?").bind(&user.id).execute(&state.db).await?;
        if provider == "google" {
            // Zugang bei Google widerrufen (bei Microsoft geht das nur im Konto selbst)
            let (_, cfg) = load_config(&state, &user.id).await?;
            let _ = HTTP.post("https://oauth2.googleapis.com/revoke").form(&[("token", cfg.refresh_token.as_str())]).send().await.map_err(net_err);
        }
    }
    sqlx::query("UPDATE users SET cal_provider = '', cal_account = '', cal_config = NULL, cal_pending = NULL, cal_error = '' WHERE id = ?").bind(&user.id).execute(&state.db).await?;
    crate::audit::log(&state.db, Some(&user.id), None, "calendar.disconnect", &provider, "").await;
    drop(_guard);
    wake();
    let mut s = status_json(&state, &user.id).await?;
    s["warning"] = json!(warning);
    Ok(Json(s))
}

// ---------------------------------------------------------------- API: Administrator

pub async fn get_apps(State(state): State<AppState>, _a: AdminUser) -> ApiResult<Json<Value>> {
    let a = apps(&state).await;
    Ok(Json(json!({
        "microsoft_client_id": a.microsoft_client_id,
        "google_client_id": a.google_client_id,
        "has_google_secret": !a.google_client_secret.is_empty(),
        "from_env": {
            "microsoft": env_nonempty("NV_MICROSOFT_CLIENT_ID").is_some(),
            "google": env_nonempty("NV_GOOGLE_CLIENT_ID").is_some(),
        },
        "google_redirect": G_REDIRECT,
    })))
}

#[derive(Deserialize)]
pub struct AppsBody {
    #[serde(default)]
    microsoft_client_id: String,
    #[serde(default)]
    google_client_id: String,
    /// leer = unverändert
    #[serde(default)]
    google_client_secret: String,
}

pub async fn put_apps(State(state): State<AppState>, AdminUser(admin): AdminUser, Json(b): Json<AppsBody>) -> ApiResult<Json<Value>> {
    let ms = b.microsoft_client_id.trim();
    if !ms.is_empty() && uuid::Uuid::parse_str(ms).is_err() {
        return Err(bad("Die Microsoft-Anwendungs-ID sieht so aus: 12345678-abcd-… (Anwendungs-ID (Client) aus der App-Registrierung)"));
    }
    let gid = b.google_client_id.trim();
    if !gid.is_empty() && !gid.ends_with(".apps.googleusercontent.com") {
        return Err(bad("Die Google-Client-ID endet auf .apps.googleusercontent.com"));
    }
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'calendar_apps'").fetch_optional(&state.db).await?;
    let old: Apps = raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default();
    let secret = match b.google_client_secret.trim() {
        "" if !gid.is_empty() => old.google_client_secret,
        "" => String::new(),
        s => state.vault.encrypt_str(s)?,
    };
    let a = Apps { microsoft_client_id: ms.into(), google_client_id: gid.into(), google_client_secret: secret };
    sqlx::query("INSERT INTO settings (key, value) VALUES ('calendar_apps', ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value")
        .bind(serde_json::to_string(&a).map_err(anyhow::Error::from)?)
        .execute(&state.db)
        .await?;
    crate::audit::log(&state.db, Some(&admin.id), None, "settings.calendar_apps", "", "").await;
    get_apps(State(state), AdminUser(admin)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invite_has_what_calendars_need() {
        let d = NaiveDate::from_ymd_opt(2027, 1, 15).unwrap();
        let ics = vcalendar("deadline-abc", "Kfz-Steuer, Auto", "Zahlen", d, 3, 2, "https://v.example/deadlines/abc", Some(("REQUEST", "vault@example.com", "me@gmail.com")));
        for want in ["METHOD:REQUEST", "UID:deadline-abc@nexoravault", "SEQUENCE:2", "DTSTART;VALUE=DATE:20270115", "DTEND;VALUE=DATE:20270116", "SUMMARY:Kfz-Steuer\\, Auto", "mailto:vault@example.com", "mailto:me@gmail.com", "TRIGGER:-P2DT15H", "URL:https://v.example/deadlines/abc"] {
            assert!(ics.contains(want), "{want} fehlt in\n{ics}");
        }
        let cancel = vcalendar("contract-x", "Vertrag", "", d, 0, 3, "", Some(("CANCEL", "vault@example.com", "me@gmail.com")));
        assert!(cancel.contains("METHOD:CANCEL") && cancel.contains("STATUS:CANCELLED") && !cancel.contains("VALARM"));
        // Für CalDAV: reine Datei ohne METHOD/Organisator
        let file = vcalendar("deadline-abc", "X", "", d, 0, 0, "u", None);
        assert!(!file.contains("METHOD:") && !file.contains("ORGANIZER") && file.contains("TRIGGER:-P0DT15H"));
    }

    #[test]
    fn reminder_at_nine() {
        assert_eq!(remind_minutes(0), 900); // Vortag 9 Uhr
        assert_eq!(remind_minutes(1), 900);
        assert_eq!(remind_minutes(7), 6 * 1440 + 900);
    }

    #[test]
    fn finds_hrefs_with_any_prefix() {
        let xml = r#"<d:multistatus xmlns:d="DAV:"><d:response><d:propstat><d:prop><cal:calendar-home-set xmlns:cal="urn:ietf:params:xml:ns:caldav"><d:href>/123/calendars/</d:href></cal:calendar-home-set></d:prop></d:propstat></d:response></d:multistatus>"#;
        assert_eq!(&re_href("calendar-home-set").captures(xml).unwrap()[1], "/123/calendars/");
        let xml2 = r#"<multistatus xmlns="DAV:"><response><propstat><prop><current-user-principal><href>https://p42-caldav.icloud.com/123/principal/</href></current-user-principal></prop></propstat></response></multistatus>"#;
        assert_eq!(&re_href("current-user-principal").captures(xml2).unwrap()[1], "https://p42-caldav.icloud.com/123/principal/");
    }
}
