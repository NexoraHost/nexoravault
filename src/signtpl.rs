//! Feste Verträge (Vorlagen) des Moduls „Verträge unterschreiben“: einmal anlegen, immer wieder
//! verschicken.
//!
//! Zwei Arten: selbst geschriebener Text mit Feldern wie `{{Kundennummer}}`, die beim Verschicken
//! ausgefüllt werden, oder ein fertiges PDF, das unverändert bleibt. Beim Verschicken entsteht
//! immer eine eigene, eingefrorene Fassung (sign.rs) – spätere Änderungen an der Vorlage betreffen
//! schon Verschicktes nicht.

use crate::{
    auth::{require_space, CurrentUser, Role},
    error::{bad, ApiError, ApiResult},
    sign::{
        cut,
        limit::{self, gate},
        one_line, require_on, MAX_INDEX, MAX_PDF, MAX_SIGNERS,
    },
    signpdf::latin,
    state::{new_id, now, AppState},
};
use axum::{
    extract::{Multipart, Path, Query, State},
    http::header,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    time::Duration,
};

const MAX_TEXT: usize = 100_000;
const MAX_VALUE: usize = 2_000;
const MAX_FIELDS: usize = 40;
const MAX_NAME: usize = 60;
/// Vorlagen je Bereich
const MAX_TEMPLATES: i64 = 200;
/// Vorlagen und Vertragstexte (Bytes) in einer Liste
const LIST_ROWS: i64 = 2_000;
const LIST_BYTES: usize = 20_000_000;
/// Hochladen: höchstens so lange ohne neue Daten bzw. insgesamt
const UPLOAD_STALL: Duration = Duration::from_secs(60);
const UPLOAD_TIME: Duration = Duration::from_secs(1800);

// ---------------------------------------------------------------- Felder

enum Part<'a> {
    Text(&'a str),
    Field(&'a str),
}

/// Text an `{{Feld}}` zerlegen. Was kein gültiges Feld ist, bleibt normaler Text.
fn parts(body: &str) -> Vec<Part<'_>> {
    let mut out = Vec::new();
    let (mut start, mut from) = (0, 0);
    while let Some(i) = body[from..].find("{{").map(|i| i + from) {
        let inner = &body[i + 2..];
        // Nur bis zur nächsten Klammer oder zum Zeilenende suchen: „{{{{{…“ bleibt so linear
        let field = inner.find(['{', '}', '\n']).filter(|e| inner[*e..].starts_with("}}")).map(|e| &inner[..e]).filter(|f| !f.trim().is_empty() && f.chars().count() <= MAX_NAME);
        match field {
            Some(f) => {
                out.push(Part::Text(&body[start..i]));
                out.push(Part::Field(f.trim()));
                start = i + 2 + f.len() + 2;
                from = start;
            }
            // Nur ein Zeichen weiter: In „{{{Name}}“ beginnt das Feld eine Klammer später
            None => from = i + 1,
        }
    }
    out.push(Part::Text(&body[start..]));
    out
}

/// Felder, die sich von selbst ausfüllen
enum Auto {
    Name(usize),
    Email(usize),
    Date,
    Sender,
}

fn auto(field: &str) -> Option<Auto> {
    let f = field.to_lowercase();
    match f.as_str() {
        "datum" => return Some(Auto::Date),
        "absender" => return Some(Auto::Sender),
        _ => {}
    }
    let (word, n) = match f.rsplit_once(' ') {
        Some((w, n)) => (w.trim(), n.parse::<usize>().ok().filter(|n| (1..=MAX_SIGNERS).contains(n))?),
        None => (f.as_str(), 1),
    };
    match word {
        "name" => Some(Auto::Name(n - 1)),
        "e-mail" | "email" => Some(Auto::Email(n - 1)),
        _ => None,
    }
}

/// Felder zum Ausfüllen (jedes einmal, in Reihenfolge) und wie viele Personen der Text vorsieht
fn fields(body: &str) -> (Vec<String>, usize) {
    let (mut out, mut seen, mut people) = (Vec::new(), HashSet::new(), 1);
    for p in parts(body) {
        let Part::Field(f) = p else { continue };
        match auto(f) {
            Some(Auto::Name(n) | Auto::Email(n)) => people = people.max(n + 1),
            Some(_) => {}
            None if seen.insert(f.to_lowercase()) => out.push(f.to_string()),
            None => {}
        }
    }
    (out, people)
}

#[derive(Deserialize, Default)]
pub struct Person {
    pub name: String,
    #[serde(default)]
    pub email: String,
}

/// Felder ausfüllen. In einem Durchgang: Eingesetzte Werte werden nicht noch einmal ausgewertet.
/// `strict`: Fehlendes ist ein Fehler, sonst (Vorschau) steht der Feldname in eckigen Klammern da.
fn fill(body: &str, values: &BTreeMap<String, String>, people: &[Person], sender: &str, strict: bool) -> ApiResult<String> {
    let values: BTreeMap<String, &str> = values.iter().map(|(k, v)| (k.trim().to_lowercase(), v.trim())).collect();
    if values.values().any(|v| v.chars().count() > MAX_VALUE) {
        return Err(bad(format!("Ein Feld ist zu lang (höchstens {MAX_VALUE} Zeichen)")));
    }
    if people.len() > MAX_SIGNERS || people.iter().any(|p| p.name.chars().count() > 200 || p.email.chars().count() > 200) || sender.chars().count() > 200 {
        return Err(bad(format!("Höchstens {MAX_SIGNERS} Personen, Name und E-Mail-Adresse höchstens 200 Zeichen")));
    }
    let mut out = String::with_capacity(body.len());
    for p in parts(body) {
        // Schon beim Zusammensetzen prüfen: Ein kurzes Feld kann tausendfach lang werden
        if out.len() > MAX_TEXT * 8 {
            return Err(bad("Der Vertrag ist zu lang"));
        }
        let f = match p {
            Part::Text(t) => {
                out.push_str(t);
                continue;
            }
            Part::Field(f) => f,
        };
        let v = match auto(f) {
            Some(Auto::Date) => crate::contracts::today().format("%d.%m.%Y").to_string(),
            Some(Auto::Sender) => sender.to_string(),
            Some(Auto::Name(n)) => people.get(n).map_or(String::new(), |p| one_line(&p.name)),
            Some(Auto::Email(n)) => people.get(n).map_or(String::new(), |p| one_line(&p.email)),
            None => values.get(&f.to_lowercase()).map_or(String::new(), |v| v.to_string()),
        };
        if v.is_empty() {
            if strict {
                return Err(bad(match auto(f) {
                    Some(Auto::Name(n)) => format!("Diese Vorlage braucht mindestens {} Personen", n + 1),
                    Some(Auto::Email(n)) => format!("Diese Vorlage braucht die E-Mail-Adresse von Person {}", n + 1),
                    _ => format!("Bitte „{f}“ ausfüllen"),
                }));
            }
            out.push_str(&format!("[{f}]"));
        } else {
            out.push_str(&v);
        }
    }
    if out.chars().count() > MAX_TEXT * 2 {
        return Err(bad("Der Vertrag ist zu lang"));
    }
    Ok(out)
}

/// Eingefügter Text aus Word & Co.: gleichbedeutende Zeichen, die die PDF-Schrift kennt
fn tidy(s: &str) -> String {
    let s: String = s
        .replace("\r\n", "\n")
        .chars()
        .filter_map(|c| match c {
            '\n' => Some('\n'),
            '\r' | '\u{2028}' | '\u{2029}' => Some('\n'),
            '\t' | '\u{2002}'..='\u{200A}' | '\u{202F}' => Some(' '),
            '\u{AD}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' => None,
            '\u{2010}' | '\u{2011}' => Some('-'),
            '\u{2212}' => Some('–'),
            '\u{25CF}' | '\u{25AA}' | '\u{F0B7}' => Some('•'),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect();
    latin(&s)
}

fn render(title: &str, text: &str) -> ApiResult<Vec<u8>> {
    let (title, text) = (tidy(title), tidy(text));
    if let Some(c) = title.chars().chain(text.chars()).find(|c| !crate::pdf::printable(*c)) {
        return Err(bad(format!("Das Zeichen „{c}“ kann im Vertrag nicht gedruckt werden. Bitte ersetze es – oder lade den Vertrag als fertiges PDF hoch.")));
    }
    Ok(crate::pdf::contract_pdf(&title, &text))
}

/// Wie [`render`], aber neben dem Webserver und höchstens zweimal gleichzeitig. Der Platz bleibt
/// belegt, bis die Arbeit wirklich fertig ist – auch wenn der Browser nicht mehr wartet.
async fn render_slot(title: &str, text: String) -> ApiResult<Vec<u8>> {
    let slot = gate("render", 2).await?;
    let title = title.to_string();
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        render(&title, &text)
    })
    .await
    .map_err(anyhow::Error::from)?
}

/// Was aus einer Vorlage verschickt wird
pub struct Filled {
    pub space: String,
    pub title: String,
    pub data: Vec<u8>,
    pub content: String,
}

/// Vorlage für diese Empfänger ausfüllen (prüft die Rechte).
pub async fn fill_for(state: &AppState, user: &CurrentUser, id: &str, values: &BTreeMap<String, String>, people: &[Person], sender: &str) -> ApiResult<Filled> {
    let t = load(state, user, id).await?;
    let who = people.first().map(|p| one_line(&p.name)).unwrap_or_default();
    let title = format!("{} – {who}", t.title);
    if t.kind == "pdf" {
        return Ok(Filled { space: t.space_id, title, data: file_of(state, id).await?, content: t.body });
    }
    let content = fill(&t.body, values, people, sender, true)?;
    Ok(Filled { space: t.space_id, title, data: render_slot(&t.title, content.clone()).await?, content: format!("{}\n{content}", t.title) })
}

// ---------------------------------------------------------------- Verwalten

#[derive(sqlx::FromRow, Serialize)]
struct Template {
    id: String,
    space_id: String,
    title: String,
    kind: String,
    body: String,
    message: String,
    days: i64,
    updated_at: String,
    sent: i64,
}
// Ausgelesener Text eines PDFs nur, so weit er für die Suche gebraucht wird
const COLS: &str = "t.id, t.space_id, t.title, t.kind, CASE WHEN t.kind = 'pdf' THEN substr(t.body, 1, 600000) ELSE t.body END AS body, t.message, t.days, t.updated_at, (SELECT COUNT(*) FROM sign_requests r WHERE r.template_id = t.id) AS sent";

const COLS_NO_TEXT: &str = "t.id, t.space_id, t.title, t.kind, '' AS body, t.message, t.days, t.updated_at, (SELECT COUNT(*) FROM sign_requests r WHERE r.template_id = t.id) AS sent";

/// Vorlagen sieht und benutzt, wer im Bereich bearbeiten darf.
async fn load(state: &AppState, user: &CurrentUser, id: &str) -> ApiResult<Template> {
    let t: Template = sqlx::query_as(&format!("SELECT {COLS} FROM sign_templates t WHERE t.id = ?")).bind(id).fetch_optional(&state.db).await?.ok_or(ApiError::NotFound)?;
    require_space(state, user, &t.space_id, Role::Editor).await?;
    Ok(t)
}

async fn file_of(state: &AppState, id: &str) -> ApiResult<Vec<u8>> {
    sqlx::query_scalar::<_, Option<Vec<u8>>>("SELECT file FROM sign_templates WHERE id = ?").bind(id).fetch_optional(&state.db).await?.flatten().ok_or(ApiError::NotFound)
}

fn view(t: Template) -> Value {
    let (f, people) = if t.kind == "text" { fields(&t.body) } else { (Vec::new(), 1) };
    let mut v = json!(t);
    if t.kind == "pdf" {
        v["body"] = json!("");
    }
    v["fields"] = json!(f);
    v["people"] = json!(people);
    v
}

#[derive(Deserialize)]
pub struct ListQuery {
    space: Option<String>,
    q: Option<String>,
}

pub async fn list(State(state): State<AppState>, user: CurrentUser, Query(q): Query<ListQuery>) -> ApiResult<Response> {
    require_on(&state).await?;
    let _own = gate(format!("templates:{}", user.id), 2).await?;
    let slot = gate("templates", 2).await?;
    let ids: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT t.id, t.title, t.kind FROM sign_templates t WHERE t.space_id IN (SELECT space_id FROM space_members WHERE user_id = ?1 AND role IN ('owner', 'editor')) AND (?2 IS NULL OR t.space_id = ?2) ORDER BY t.title COLLATE NOCASE LIMIT ?3",
    )
    .bind(&user.id)
    .bind(q.space.as_deref().filter(|s| !s.is_empty()))
    .bind(LIST_ROWS)
    .fetch_all(&state.db)
    .await?;
    let words: Vec<String> = q.q.unwrap_or_default().to_lowercase().split_whitespace().take(16).map(|w| cut(w, 100).to_string()).collect();
    // Texte einzeln laden: So liegt immer nur einer im Speicher, nicht alle zugleich
    let (mut out, mut bytes) = (Vec::new(), 0);
    for (id, title, kind) in ids {
        if !words.is_empty() {
            // Nur den Text holen, wenn der Titel allein nicht reicht
            let title = title.to_lowercase();
            let missing: Vec<&String> = words.iter().filter(|w| !title.contains(w.as_str())).collect();
            if !missing.is_empty() {
                let body: Option<String> = sqlx::query_scalar("SELECT substr(body, 1, ?) FROM sign_templates WHERE id = ?").bind(MAX_INDEX as i64).bind(&id).fetch_optional(&state.db).await?;
                let body = body.unwrap_or_default().to_lowercase();
                if !missing.iter().all(|w| body.contains(w.as_str())) {
                    continue;
                }
            }
        }
        let cols = if kind == "pdf" { COLS_NO_TEXT } else { COLS };
        let Some(t) = sqlx::query_as::<_, Template>(&format!("SELECT {cols} FROM sign_templates t WHERE t.id = ?")).bind(&id).fetch_optional(&state.db).await? else { continue };
        bytes += t.body.len() + t.message.len();
        if bytes > LIST_BYTES {
            tracing::warn!("Vorlagen: Liste gekürzt – sehr viel Text, bitte Bereich wählen oder suchen");
            break;
        }
        out.push(view(t));
    }
    let data = serde_json::to_vec(&out).map_err(anyhow::Error::from)?;
    drop((out, slot));
    Ok(([(header::CONTENT_TYPE, "application/json")], limit::owned(&user.id, data).await?).into_response())
}

#[derive(Deserialize)]
pub struct Body {
    /// nur beim Anlegen
    #[serde(default)]
    space_id: String,
    title: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    message: String,
    days: i64,
}

/// Gemeinsame Angaben prüfen; liefert den bereinigten Titel
fn check(title: &str, message: &str, days: i64) -> ApiResult<String> {
    let title = one_line(title);
    if !(2..=120).contains(&title.chars().count()) {
        return Err(bad("Bitte einen Namen für die Vorlage eintragen (höchstens 120 Zeichen)"));
    }
    if message.chars().count() > 2000 {
        return Err(bad("Die Nachricht ist zu lang (höchstens 2000 Zeichen)"));
    }
    if !(1..=90).contains(&days) {
        return Err(bad("Gültigkeit: 1 bis 90 Tage"));
    }
    Ok(title)
}

async fn check_text(title: &str, body: &str) -> ApiResult<()> {
    if body.trim().is_empty() {
        return Err(bad("Der Vertragstext fehlt"));
    }
    if body.chars().count() > MAX_TEXT {
        return Err(bad("Der Vertragstext ist zu lang (höchstens 100.000 Zeichen)"));
    }
    if fields(body).0.len() > MAX_FIELDS {
        return Err(bad(format!("Höchstens {MAX_FIELDS} Felder zum Ausfüllen")));
    }
    // Nicht druckbare Zeichen gleich melden, nicht erst beim Verschicken
    render_slot(title, body.to_string()).await.map(|_| ())
}

async fn room(state: &AppState, space: &str) -> ApiResult<()> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sign_templates WHERE space_id = ?").bind(space).fetch_one(&state.db).await?;
    if n >= MAX_TEMPLATES {
        return Err(bad(format!("Höchstens {MAX_TEMPLATES} Vorlagen je Bereich")));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn insert(state: &AppState, user: &CurrentUser, space: &str, title: &str, kind: &str, body: &str, file: Option<Vec<u8>>, message: &str, days: i64) -> ApiResult<Json<Value>> {
    let id = new_id();
    sqlx::query("INSERT INTO sign_templates (id, space_id, title, kind, body, file, message, days, created_by, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)")
        .bind(&id)
        .bind(space)
        .bind(title)
        .bind(kind)
        .bind(body)
        .bind(file)
        .bind(message.trim())
        .bind(days)
        .bind(&user.id)
        .bind(now())
        .execute(&state.db)
        .await?;
    crate::audit::log(&state.db, Some(&user.id), Some(space), "sign.template_create", &id, title).await;
    Ok(Json(json!({"id": id})))
}

pub async fn create(State(state): State<AppState>, user: CurrentUser, Json(b): Json<Body>) -> ApiResult<Json<Value>> {
    require_on(&state).await?;
    require_space(&state, &user, &b.space_id, Role::Editor).await?;
    let title = check(&b.title, &b.message, b.days)?;
    check_text(&title, &b.body).await?;
    room(&state, &b.space_id).await?;
    insert(&state, &user, &b.space_id, &title, "text", &b.body, None, &b.message, b.days).await
}

/// Fertiges PDF als Vorlage hochladen
pub async fn upload(State(state): State<AppState>, user: CurrentUser, mut mp: Multipart) -> ApiResult<Json<Value>> {
    require_on(&state).await?;
    // Je Nutzer zwei gleichzeitig: Wer beim Hochladen stockt, hält niemand anderen auf
    let _own = gate(format!("upload:{}", user.id), 2).await?;
    let until = tokio::time::Instant::now() + UPLOAD_TIME;
    let broken = |_| bad("Das Hochladen wurde unterbrochen, oder die Datei ist zu groß (höchstens 20 MB).");
    let (mut space, mut title, mut message, mut days) = (None, String::new(), String::new(), 14);
    let slow = |_| bad("Das Hochladen hat zu lange gedauert. Bitte versuche es mit einer besseren Verbindung noch einmal.");
    while let Some(field) = tokio::time::timeout(UPLOAD_STALL, mp.next_field()).await.map_err(slow)?.map_err(broken)? {
        match field.name() {
            Some("space_id") => {
                let s = tokio::time::timeout(UPLOAD_STALL, field.text()).await.map_err(slow)?.map_err(broken)?;
                require_space(&state, &user, &s, Role::Editor).await?;
                space = Some(s);
            }
            Some("title") => title = tokio::time::timeout(UPLOAD_STALL, field.text()).await.map_err(slow)?.map_err(broken)?,
            Some("message") => message = tokio::time::timeout(UPLOAD_STALL, field.text()).await.map_err(slow)?.map_err(broken)?,
            Some("days") => days = tokio::time::timeout(UPLOAD_STALL, field.text()).await.map_err(slow)?.map_err(broken)?.parse().unwrap_or(0),
            // Die Datei kommt zuletzt: Bis hierhin ist alles andere geprüft
            Some("file") => {
                let mut field = field;
                let space = space.ok_or_else(|| bad("Bitte wähle zuerst einen Bereich aus."))?;
                let title = check(&title, &message, days)?;
                room(&state, &space).await?;
                let mut data = Vec::new();
                loop {
                    let wait = UPLOAD_STALL.min(until.saturating_duration_since(tokio::time::Instant::now()));
                    let Some(part) = tokio::time::timeout(wait, field.chunk()).await.map_err(slow)?.map_err(broken)? else { break };
                    data.extend_from_slice(&part);
                }
                if !data.starts_with(b"%PDF") {
                    return Err(bad("Bitte ein PDF wählen. Word-Dateien vorher als PDF speichern."));
                }
                if data.len() > MAX_PDF {
                    return Err(bad("Das PDF ist zu groß (höchstens 20 MB)"));
                }
                // Erst jetzt ein gemeinsamer Platz: Die Datei ist vollständig da
                let _slot = gate("upload", 2).await?;
                // Gleich prüfen, ob es sich unterschreiben lässt
                crate::process::pdf_helper_for(&user.id, "prepare", &data, &[]).await.map_err(bad)?;
                let text = crate::process::pdf_text(&data).await;
                return insert(&state, &user, &space, &title, "pdf", cut(&text, MAX_INDEX), Some(data), &message, days).await;
            }
            _ => {}
        }
    }
    Err(bad("Keine Datei erhalten"))
}

/// Ändern; bei PDF-Vorlagen bleibt die Datei, wie sie ist.
pub async fn update(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>, Json(b): Json<Body>) -> ApiResult<Json<Value>> {
    require_on(&state).await?;
    let t = load(&state, &user, &id).await?;
    let title = check(&b.title, &b.message, b.days)?;
    let body = if t.kind == "text" {
        check_text(&title, &b.body).await?;
        Some(&b.body)
    } else {
        None
    };
    sqlx::query("UPDATE sign_templates SET title = ?, body = COALESCE(?, body), message = ?, days = ?, updated_at = ? WHERE id = ?").bind(&title).bind(body).bind(b.message.trim()).bind(b.days).bind(now()).bind(&id).execute(&state.db).await?;
    crate::audit::log(&state.db, Some(&user.id), Some(&t.space_id), "sign.template_update", &id, &title).await;
    Ok(Json(json!({"ok": true})))
}

/// Löschen: Verschicktes und Unterschriebenes bleibt.
pub async fn delete(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let t = load(&state, &user, &id).await?;
    sqlx::query("DELETE FROM sign_templates WHERE id = ?").bind(&id).execute(&state.db).await?;
    crate::audit::log(&state.db, Some(&user.id), Some(&t.space_id), "sign.template_delete", &id, &t.title).await;
    Ok(Json(json!({"ok": true})))
}

fn pdf(size: usize, data: axum::body::Body) -> Response {
    (
        [
            (header::CONTENT_TYPE, "application/pdf"),
            (header::CONTENT_LENGTH, size.to_string().as_str()),
            (header::CONTENT_DISPOSITION, "inline; filename=\"Vorlage.pdf\""),
            (header::CACHE_CONTROL, "private, no-store"),
            (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; object-src 'self'"),
        ],
        data,
    )
        .into_response()
}

pub async fn file(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Response> {
    load(&state, &user, &id).await?;
    let size: i64 = sqlx::query_scalar::<_, Option<i64>>("SELECT length(file) FROM sign_templates WHERE id = ?").bind(&id).fetch_optional(&state.db).await?.flatten().ok_or(ApiError::NotFound)?;
    Ok(pdf(size as usize, limit::shared(format!("template:{id}"), &user.id, &user.id, size as usize, file_of(&state, &id)).await?))
}

#[derive(Deserialize)]
pub struct PreviewBody {
    title: String,
    body: String,
    #[serde(default)]
    values: BTreeMap<String, String>,
    #[serde(default)]
    people: Vec<Person>,
}

/// So sieht der Vertrag aus. Greift auf keine gespeicherten Daten zu.
pub async fn preview(State(state): State<AppState>, user: CurrentUser, Json(b): Json<PreviewBody>) -> ApiResult<Response> {
    require_on(&state).await?;
    let title = one_line(&b.title);
    let title = if title.is_empty() { "Vertrag" } else { &title };
    if b.body.chars().count() > MAX_TEXT || title.chars().count() > 200 {
        return Err(bad("Der Vertragstext ist zu lang (höchstens 100.000 Zeichen)"));
    }
    let _own = gate(format!("preview:{}", user.id), 2).await?;
    let text = fill(&b.body, &b.values, &b.people, &crate::sign::sender_name(&user), false)?;
    let data = render_slot(title, text).await?;
    Ok(pdf(data.len(), limit::owned(&user.id, data).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn felder() {
        let body = "Kunde {{Name}} ({{ E-Mail }}), {{Preis}} € ab {{Beginn}}, nochmal {{preis}}. {{}} {{offen {{Name 2}} {{{Ort}} {{Paket 3}} {{Datum}}";
        let (f, people) = fields(body);
        assert_eq!(f, ["Preis", "Beginn", "Ort", "Paket 3"]);
        assert_eq!(people, 2);

        let p = |n: &str| Person { name: n.into(), email: format!("{n}@x.de") };
        let v: BTreeMap<_, _> = [("Preis", "{{Beginn}}"), ("beginn", "1.1."), ("Ort", "Köln"), ("Paket 3", "XL")].map(|(k, v)| (k.to_string(), v.to_string())).into();
        let out = fill(body, &v, &[p("A"), p("B")], "Ich", true).unwrap();
        // Ein Wert, der wie ein Feld aussieht, wird nicht ausgewertet
        assert!(out.starts_with("Kunde A (A@x.de), {{Beginn}} € ab 1.1., nochmal {{Beginn}}. {{}} {{offen B {Köln XL "), "{out}");
        // Fehlendes: beim Verschicken ein Fehler, in der Vorschau sichtbar
        assert!(fill(body, &v, &[p("A")], "Ich", true).is_err());
        assert!(fill("{{X}}", &BTreeMap::new(), &[], "", true).is_err());
        assert_eq!(fill("{{X}}", &BTreeMap::new(), &[], "", false).unwrap(), "[X]");
    }

    #[test]
    fn vorschau_bleibt_klein_und_schnell() {
        let start = std::time::Instant::now();
        let p = |n: usize| Person { name: "A".repeat(n), email: String::new() };
        // Ein langer Name, tausendfach eingesetzt; danach ein erlaubter Name und ein langer Wert
        let body = "{{Name}}".repeat(12_500);
        assert!(fill(&body, &BTreeMap::new(), &[p(1_900_000)], "", false).is_err());
        assert!(fill(&body, &BTreeMap::new(), &[p(200)], "", false).is_err());
        assert!(fill(&"{{X}}".repeat(20_000), &[("x".to_string(), "ä".repeat(2000))].into(), &[], "", false).is_err());
        assert!(fill("x", &BTreeMap::new(), &(0..11).map(|_| p(3)).collect::<Vec<_>>(), "", false).is_err());
        // Nur öffnende Klammern: Zeit wächst nicht quadratisch
        for body in ["{".repeat(100_000), "{{a ".repeat(25_000), "ä{{".repeat(33_000)] {
            for _ in 0..20 {
                assert!(fields(&body).0.is_empty());
            }
        }
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
        // Feldnamen bis zur Höchstlänge gehen weiter
        let long = "ä".repeat(MAX_NAME);
        assert_eq!(fields(&format!("{{{{{long}}}}} {{{{{long}ä}}}}")).0, [long]);
    }

    #[test]
    fn zeichen() {
        assert_eq!(tidy("a\r\nb\tc\u{200B}d\u{2011}e ł"), "a\nb cd-e l");
        assert!(render("Vertrag", "Preis: 5 € – „gut“ …").is_ok());
        assert!(render("Vertrag", "Привет").is_err());
    }
}
