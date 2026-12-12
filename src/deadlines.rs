//! Eigene Fristen, Übersicht (anstehende Termine, Kosten) und Kalender-Abo (ICS).

use crate::{
    auth::{require_space, CurrentUser, Role},
    contracts::{self, today, with_status, ContractRow},
    crypto::sha256_hex,
    error::{bad, ApiError, ApiResult},
    state::{new_id, now, AppState},
};
use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderValue},
    response::{IntoResponse, Response},
    Json,
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct DeadlineRow {
    pub id: String,
    pub space_id: String,
    pub title: String,
    pub kind: String,
    pub due_date: String,
    pub remind_days: i64,
    pub done_at: Option<String>,
    pub document_id: Option<String>,
    pub document_title: Option<String>,
    pub contract_id: Option<String>,
    pub notes: String,
    pub in_calendar: bool,
}

const COLS: &str = "f.id, f.space_id, f.title, f.kind, f.due_date, f.remind_days, f.done_at, d.id AS document_id, d.title AS document_title, f.contract_id, f.notes, f.in_calendar";

pub async fn load_for_user(state: &AppState, user_id: &str, space: Option<&str>, include_done: bool) -> ApiResult<Vec<DeadlineRow>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {COLS} FROM deadlines f LEFT JOIN documents d ON d.id = f.document_id AND d.space_id <> 'trash'
         WHERE f.space_id IN (SELECT space_id FROM space_members WHERE user_id = ?) AND (? IS NULL OR f.space_id = ?) AND (? OR f.done_at IS NULL)
         ORDER BY f.due_date"
    ))
    .bind(user_id)
    .bind(space)
    .bind(space)
    .bind(include_done)
    .fetch_all(&state.db)
    .await?)
}

#[derive(Deserialize)]
pub struct ListQuery {
    space: Option<String>,
    #[serde(default)]
    done: bool,
}

pub async fn list(State(state): State<AppState>, user: CurrentUser, Query(q): Query<ListQuery>) -> ApiResult<Json<Vec<DeadlineRow>>> {
    Ok(Json(load_for_user(&state, &user.id, q.space.as_deref(), q.done).await?))
}

#[derive(Deserialize)]
pub struct Body {
    space_id: String,
    title: String,
    kind: String,
    due_date: String,
    #[serde(default = "seven")]
    remind_days: i64,
    document_id: Option<String>,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    done: bool,
    #[serde(default = "yes")]
    in_calendar: bool,
}

fn yes() -> bool {
    true
}

fn seven() -> i64 {
    7
}

async fn validate(state: &AppState, b: &mut Body) -> ApiResult<()> {
    b.title = b.title.trim().to_string();
    if b.title.is_empty() || b.title.chars().count() > 160 || b.notes.len() > 10_000 {
        return Err(bad("Titel: 1–160 Zeichen"));
    }
    if !["payment", "warranty", "renewal", "tax", "other"].contains(&b.kind.as_str()) {
        b.kind = "other".into();
    }
    if !crate::documents::valid_date(&b.due_date) {
        return Err(bad("Ungültiges Datum"));
    }
    if !(0..=365).contains(&b.remind_days) {
        return Err(bad("Erinnerung: 0–365 Tage vorher"));
    }
    if let Some(doc) = b.document_id.clone().filter(|d| !d.is_empty()) {
        let ok: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM documents WHERE id = ? AND space_id = ?)").bind(&doc).bind(&b.space_id).fetch_one(&state.db).await?;
        if !ok {
            return Err(bad("Dokument gehört nicht zu diesem Bereich"));
        }
    } else {
        b.document_id = None;
    }
    Ok(())
}

pub async fn create(State(state): State<AppState>, user: CurrentUser, Json(mut b): Json<Body>) -> ApiResult<Json<Value>> {
    require_space(&state, &user, &b.space_id, Role::Editor).await?;
    validate(&state, &mut b).await?;
    let id = new_id();
    sqlx::query("INSERT INTO deadlines (id, space_id, title, kind, due_date, remind_days, document_id, notes, done_at, in_calendar, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(&id)
        .bind(&b.space_id)
        .bind(&b.title)
        .bind(&b.kind)
        .bind(&b.due_date)
        .bind(b.remind_days)
        .bind(&b.document_id)
        .bind(&b.notes)
        .bind(b.done.then(now))
        .bind(b.in_calendar)
        .bind(now())
        .execute(&state.db)
        .await?;
    Ok(Json(json!({"id": id})))
}

async fn space_of(state: &AppState, id: &str) -> ApiResult<String> {
    sqlx::query_scalar("SELECT space_id FROM deadlines WHERE id = ?").bind(id).fetch_optional(&state.db).await?.ok_or(ApiError::NotFound)
}

pub async fn update(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>, Json(mut b): Json<Body>) -> ApiResult<Json<Value>> {
    let space = space_of(&state, &id).await?;
    require_space(&state, &user, &space, Role::Editor).await?;
    if b.space_id != space {
        require_space(&state, &user, &b.space_id, Role::Editor).await?;
    }
    validate(&state, &mut b).await?;
    sqlx::query(
        "UPDATE deadlines SET space_id = ?, title = ?, kind = ?, due_date = ?, remind_days = ?, document_id = ?, notes = ?, in_calendar = ?,
         done_at = CASE WHEN ? THEN COALESCE(done_at, ?) ELSE NULL END WHERE id = ?",
    )
    .bind(&b.space_id)
    .bind(&b.title)
    .bind(&b.kind)
    .bind(&b.due_date)
    .bind(b.remind_days)
    .bind(&b.document_id)
    .bind(&b.notes)
    .bind(b.in_calendar)
    .bind(b.done)
    .bind(now())
    .bind(&id)
    .execute(&state.db)
    .await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct DoneBody {
    done: bool,
}

/// Abhaken (oder wieder öffnen) – ohne das ganze Formular zu schicken
pub async fn done(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>, Json(b): Json<DoneBody>) -> ApiResult<Json<Value>> {
    let space = space_of(&state, &id).await?;
    require_space(&state, &user, &space, Role::Editor).await?;
    sqlx::query("UPDATE deadlines SET done_at = CASE WHEN ? THEN COALESCE(done_at, ?) ELSE NULL END WHERE id = ?").bind(b.done).bind(now()).bind(&id).execute(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn delete(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let space = space_of(&state, &id).await?;
    require_space(&state, &user, &space, Role::Editor).await?;
    sqlx::query("DELETE FROM deadlines WHERE id = ?").bind(&id).execute(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

/// Ein Termin für Übersicht, Kalender und Erinnerungen – eigene Frist oder Kündigungsfrist.
#[derive(Debug, Clone, Serialize)]
pub struct Upcoming {
    pub kind: &'static str, // deadline | contract
    pub id: String,
    pub space_id: String,
    pub title: String,
    pub date: NaiveDate,
    pub remind_days: i64,
    pub detail: String,
}

pub fn contract_events(contracts: &[ContractRow], today: NaiveDate) -> Vec<Upcoming> {
    let mut out = Vec::new();
    for c in contracts {
        let s = c.status(today);
        if s.anytime {
            continue;
        }
        if let (Some(by), "active") = (s.cancel_by, s.state) {
            let end = s.earliest_end.map(|e| e.format("%d.%m.%Y").to_string()).unwrap_or_default();
            let detail = if c.renewal_mode == "none" { format!("Vertrag endet am {end}") } else { format!("Letzter Tag zum Kündigen – sonst läuft der Vertrag weiter (Ende bei Kündigung: {end})") };
            out.push(Upcoming { kind: "contract", id: c.id.clone(), space_id: c.space_id.clone(), title: format!("Kündigungsfrist: {}", c.title), date: by, remind_days: c.remind_days, detail });
        } else if let (Some(end), "active", "none") = (s.earliest_end, s.state, c.renewal_mode.as_str()) {
            out.push(Upcoming { kind: "contract", id: c.id.clone(), space_id: c.space_id.clone(), title: format!("Vertragsende: {}", c.title), date: end, remind_days: c.remind_days, detail: String::new() });
        }
    }
    out
}

pub fn deadline_events(rows: &[DeadlineRow]) -> Vec<Upcoming> {
    rows.iter()
        .filter(|f| f.done_at.is_none())
        .filter_map(|f| {
            let date = NaiveDate::parse_from_str(&f.due_date, "%Y-%m-%d").ok()?;
            Some(Upcoming { kind: "deadline", id: f.id.clone(), space_id: f.space_id.clone(), title: f.title.clone(), date, remind_days: f.remind_days, detail: f.notes.clone() })
        })
        .collect()
}

#[derive(Deserialize)]
pub struct OverviewQuery {
    space: Option<String>,
}

pub async fn overview(State(state): State<AppState>, user: CurrentUser, Query(q): Query<OverviewQuery>) -> ApiResult<Json<Value>> {
    if let Some(s) = &q.space {
        require_space(&state, &user, s, Role::Viewer).await?;
    }
    let today = today();
    let space = q.space.as_deref();
    let contracts = contracts::load_for_user(&state, &user.id, space).await?;
    let deadlines = self::load_for_user(&state, &user.id, space, false).await?;
    let mut upcoming = contract_events(&contracts, today);
    upcoming.extend(deadline_events(&deadlines));
    upcoming.retain(|u| (u.date - today).num_days() <= 120);
    upcoming.sort_by_key(|u| u.date);

    let mut by_category: BTreeMap<String, i64> = BTreeMap::new();
    let mut monthly = 0i64;
    let mut active = 0;
    for c in &contracts {
        let v = with_status(c.clone(), today);
        let m = v["monthly_cents"].as_i64().unwrap_or(0);
        if v["status"]["state"] != "ended" {
            active += 1;
        }
        monthly += m;
        *by_category.entry(c.category.clone()).or_default() += m;
    }
    let mut categories: Vec<_> = by_category.into_iter().filter(|(_, v)| *v > 0).map(|(k, v)| json!({"category": k, "monthly_cents": v})).collect();
    categories.sort_by_key(|v| -v["monthly_cents"].as_i64().unwrap_or(0));

    let counts: (i64, i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COALESCE(SUM(status IN ('pending', 'processing')), 0), COALESCE(SUM(status = 'failed'), 0) FROM documents
         WHERE space_id IN (SELECT space_id FROM space_members WHERE user_id = ?) AND (? IS NULL OR space_id = ?)",
    )
    .bind(&user.id)
    .bind(space)
    .bind(space)
    .fetch_one(&state.db)
    .await?;
    let recent: Vec<(String, String, Option<String>, bool, String)> = sqlx::query_as(
        "SELECT id, title, doc_date, has_thumb, mime FROM documents WHERE space_id IN (SELECT space_id FROM space_members WHERE user_id = ?) AND (? IS NULL OR space_id = ?)
         ORDER BY added_at DESC LIMIT 8",
    )
    .bind(&user.id)
    .bind(space)
    .bind(space)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({
        "today": today,
        "upcoming": upcoming,
        "costs": {"monthly_cents": monthly, "yearly_cents": monthly * 12, "categories": categories},
        "contracts_active": active,
        "documents": {"total": counts.0, "processing": counts.1, "failed": counts.2},
        "recent": recent.into_iter().map(|(id, title, date, thumb, mime)| json!({"id": id, "title": title, "doc_date": date, "has_thumb": thumb, "mime": mime})).collect::<Vec<_>>(),
    })))
}

/// Zeilen nach RFC 5545 auf 75 Bytes falten (Fortsetzung mit Leerzeichen).
pub(crate) fn ics_fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 70);
    for line in text.split("\r\n").filter(|l| !l.is_empty()) {
        let mut len = 0;
        for ch in line.chars() {
            let w = ch.len_utf8();
            if len + w > 75 {
                out.push_str("\r\n ");
                len = 1;
            }
            out.push(ch);
            len += w;
        }
        out.push_str("\r\n");
    }
    out
}

pub(crate) fn ics_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace(';', "\\;").replace(',', "\\,").replace('\n', "\\n").replace('\r', "")
}

/// Welche Kalender-App holt das Abo ab? (nur zur Anzeige)
pub fn calendar_client(agent: &str) -> &'static str {
    let a = agent.to_ascii_lowercase();
    [
        ("google", "Google Kalender"),
        ("outlook", "Outlook"),
        ("microsoft", "Outlook"),
        ("thunderbird", "Thunderbird"),
        ("davx5", "DAVx⁵ (Android)"),
        ("icsx5", "ICSx⁵ (Android)"),
        ("dataaccessd", "iPhone/iPad"),
        ("ios/", "iPhone/iPad"),
        ("iphone", "iPhone/iPad"),
        ("calendaragent", "Apple Kalender (Mac)"),
        ("macos", "Apple Kalender (Mac)"),
        ("mac os x", "Apple Kalender (Mac)"),
        ("android", "Android"),
        ("mozilla", "Browser"),
    ]
    .iter()
    .find(|(k, _)| a.contains(k))
    .map_or("Kalender-App", |(_, v)| v)
}

/// Kalender-Abo: `/calendar/<token>.ics` – für Handy, Outlook, Thunderbird.
pub async fn ics(State(state): State<AppState>, Path(file): Path<String>, headers: header::HeaderMap) -> ApiResult<Response> {
    let token = file.strip_suffix(".ics").ok_or(ApiError::NotFound)?;
    let user: Option<String> = sqlx::query_scalar("SELECT id FROM users WHERE ics_token_hash = ? AND disabled = 0").bind(sha256_hex(token.as_bytes())).fetch_optional(&state.db).await?;
    let user = user.ok_or(ApiError::NotFound)?;
    // Für die Anzeige „verbunden · zuletzt abgerufen von Google Kalender“
    let agent = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
    let _ = sqlx::query("UPDATE users SET ics_last_fetch = ?, ics_client = ? WHERE id = ?").bind(now()).bind(calendar_client(agent)).bind(&user).execute(&state.db).await;
    let today = today();
    let contracts = contracts::load_for_user(&state, &user, None).await?;
    let deadlines = self::load_for_user(&state, &user, None, false).await?;
    // Nur, was noch kommt – und bei eigenen Fristen nur die mit „Im Kalender“
    let mut events = contract_events(&contracts, today);
    events.extend(deadline_events(&deadlines.into_iter().filter(|d| d.in_calendar).collect::<Vec<_>>()));
    events.retain(|e| e.date >= today);
    Ok(calendar_response(&state, &events, "NexoraVault Fristen", None))
}

/// Eine einzelne Frist als .ics-Datei – zum direkten Eintragen, auch ohne Kalender-Abo.
pub async fn ics_one(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Response> {
    let space = space_of(&state, &id).await?;
    require_space(&state, &user, &space, Role::Viewer).await?;
    let row: DeadlineRow = sqlx::query_as(&format!("SELECT {COLS} FROM deadlines f LEFT JOIN documents d ON d.id = f.document_id AND d.space_id <> 'trash' WHERE f.id = ?")).bind(&id).fetch_one(&state.db).await?;
    let events = deadline_events(std::slice::from_ref(&row));
    let name: String = row.title.chars().filter(|c| c.is_ascii_alphanumeric() || *c == ' ' || *c == '-').collect::<String>().trim().replace(' ', "-");
    Ok(calendar_response(&state, &events, &row.title, Some(&format!("{}.ics", if name.is_empty() { "frist" } else { &name }))))
}

fn calendar_response(state: &AppState, events: &[Upcoming], name: &str, download: Option<&str>) -> Response {
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
    let host = state.cfg.public_url.split("://").nth(1).unwrap_or("nexoravault").split('/').next().unwrap_or("nexoravault").to_string();
    let mut out = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//NexoraHost//NexoraVault//DE\r\nCALSCALE:GREGORIAN\r\n{}",
        if download.is_some() { "METHOD:PUBLISH\r\n".to_string() } else { format!("X-WR-CALNAME:{}\r\nX-PUBLISHED-TTL:PT1H\r\nREFRESH-INTERVAL;VALUE=DURATION:PT1H\r\n", ics_escape(name)) }
    );
    for e in events {
        let link = format!("{}/{}/{}", state.cfg.public_url, if e.kind == "contract" { "contracts" } else { "deadlines" }, e.id);
        out.push_str(&format!(
            "BEGIN:VEVENT\r\nUID:{kind}-{id}-{date}@{host}\r\nDTSTAMP:{stamp}\r\nDTSTART;VALUE=DATE:{d}\r\nDTEND;VALUE=DATE:{d2}\r\nSUMMARY:{title}\r\nDESCRIPTION:{desc}\r\nURL:{link}\r\nTRANSP:TRANSPARENT\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:{title}\r\nTRIGGER:-P{rd}D\r\nEND:VALARM\r\nEND:VEVENT\r\n",
            kind = e.kind,
            id = e.id,
            date = e.date.format("%Y%m%d"),
            d = e.date.format("%Y%m%d"),
            d2 = e.date.succ_opt().unwrap_or(e.date).format("%Y%m%d"),
            title = ics_escape(&e.title),
            desc = ics_escape(&e.detail),
            rd = e.remind_days.max(0),
        ));
    }
    out.push_str("END:VCALENDAR\r\n");
    let mut res = ([(header::CONTENT_TYPE, HeaderValue::from_static("text/calendar; charset=utf-8")), (header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=900"))], ics_fold(&out)).into_response();
    if let Some(file) = download {
        if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{file}\"")) {
            res.headers_mut().insert(header::CONTENT_DISPOSITION, v);
        }
    }
    res
}

#[cfg(test)]
mod tests {
    #[test]
    fn calendar_apps() {
        use super::calendar_client as c;
        assert_eq!(c("Google-Calendar-Importer"), "Google Kalender");
        assert_eq!(c("iOS/17.4 (21E219) dataaccessd/1.0"), "iPhone/iPad");
        assert_eq!(c("macOS/14.4 (23E214) CalendarAgent/1000"), "Apple Kalender (Mac)");
        assert_eq!(c("Microsoft Office/16.0 (Windows NT 10.0; Microsoft Outlook 16.0.17328)"), "Outlook");
        assert_eq!(c(""), "Kalender-App");
    }

    #[test]
    fn ics_lines_are_folded() {
        let long = format!("SUMMARY:{}\r\nEND:VEVENT\r\n", "Kündigungsfrist ".repeat(10));
        let folded = super::ics_fold(&long);
        assert!(folded.split("\r\n").all(|l| l.len() <= 75));
        assert_eq!(folded.replace("\r\n ", ""), long);
    }
}
