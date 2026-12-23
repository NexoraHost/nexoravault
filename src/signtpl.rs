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
    sign::{one_line, require_on, MAX_PDF, MAX_SIGNERS},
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
use std::collections::{BTreeMap, HashSet};

const MAX_TEXT: usize = 100_000;
const MAX_VALUE: usize = 2_000;
const MAX_FIELDS: usize = 40;
const MAX_NAME: usize = 60;
/// Vorlagen je Bereich
const MAX_TEMPLATES: i64 = 200;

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
        let field = inner.find("}}").map(|e| &inner[..e]).filter(|f| !f.trim().is_empty() && f.chars().count() <= MAX_NAME && !f.contains(['{', '}', '\n']));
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
    let mut out = String::with_capacity(body.len());
    for p in parts(body) {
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
    Ok(Filled { space: t.space_id, title, data: render(&t.title, &content)?, content: format!("{}\n{content}", t.title) })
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
const COLS: &str = "t.id, t.space_id, t.title, t.kind, t.body, t.message, t.days, t.updated_at, (SELECT COUNT(*) FROM sign_requests r WHERE r.template_id = t.id) AS sent";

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

pub async fn list(State(state): State<AppState>, user: CurrentUser, Query(q): Query<ListQuery>) -> ApiResult<Json<Vec<Value>>> {
    require_on(&state).await?;
    let rows: Vec<Template> = sqlx::query_as(&format!(
        "SELECT {COLS} FROM sign_templates t WHERE t.space_id IN (SELECT space_id FROM space_members WHERE user_id = ?1 AND role IN ('owner', 'editor')) AND (?2 IS NULL OR t.space_id = ?2) ORDER BY t.title COLLATE NOCASE"
    ))
    .bind(&user.id)
    .bind(q.space.as_deref().filter(|s| !s.is_empty()))
    .fetch_all(&state.db)
    .await?;
    let words: Vec<String> = q.q.unwrap_or_default().to_lowercase().split_whitespace().take(16).map(String::from).collect();
    Ok(Json(
        rows.into_iter()
            .filter(|t| {
                let hay = if words.is_empty() { String::new() } else { format!("{} {}", t.title, t.body).to_lowercase() };
                words.iter().all(|w| hay.contains(w))
            })
            .map(view)
            .collect(),
    ))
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

fn check_text(title: &str, body: &str) -> ApiResult<()> {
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
    render(title, body).map(|_| ())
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
    check_text(&title, &b.body)?;
    room(&state, &b.space_id).await?;
    insert(&state, &user, &b.space_id, &title, "text", &b.body, None, &b.message, b.days).await
}

/// Fertiges PDF als Vorlage hochladen
pub async fn upload(State(state): State<AppState>, user: CurrentUser, mut mp: Multipart) -> ApiResult<Json<Value>> {
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    require_on(&state).await?;
    let broken = |_| bad("Das Hochladen wurde unterbrochen, oder die Datei ist zu groß (höchstens 20 MB).");
    let (mut space, mut title, mut message, mut days) = (None, String::new(), String::new(), 14);
    while let Some(field) = mp.next_field().await.map_err(broken)? {
        match field.name() {
            Some("space_id") => {
                let s = field.text().await.map_err(broken)?;
                require_space(&state, &user, &s, Role::Editor).await?;
                space = Some(s);
            }
            Some("title") => title = field.text().await.map_err(broken)?,
            Some("message") => message = field.text().await.map_err(broken)?,
            Some("days") => days = field.text().await.map_err(broken)?.parse().unwrap_or(0),
            // Die Datei kommt zuletzt: Bis hierhin ist alles andere geprüft
            Some("file") => {
                let space = space.ok_or_else(|| bad("Bitte wähle zuerst einen Bereich aus."))?;
                let title = check(&title, &message, days)?;
                room(&state, &space).await?;
                let _slot = SLOTS.acquire().await.map_err(anyhow::Error::from)?;
                let data = field.bytes().await.map_err(broken)?;
                if !data.starts_with(b"%PDF") {
                    return Err(bad("Bitte ein PDF wählen. Word-Dateien vorher als PDF speichern."));
                }
                if data.len() > MAX_PDF {
                    return Err(bad("Das PDF ist zu groß (höchstens 20 MB)"));
                }
                // Gleich prüfen, ob es sich unterschreiben lässt
                crate::process::pdf_helper("prepare", &data, &[]).await.map_err(bad)?;
                let text = crate::process::pdf_text(&data).await;
                return insert(&state, &user, &space, &title, "pdf", &text, Some(data.to_vec()), &message, days).await;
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
        check_text(&title, &b.body)?;
        &b.body
    } else {
        &t.body
    };
    sqlx::query("UPDATE sign_templates SET title = ?, body = ?, message = ?, days = ?, updated_at = ? WHERE id = ?").bind(&title).bind(body).bind(b.message.trim()).bind(b.days).bind(now()).bind(&id).execute(&state.db).await?;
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

fn pdf(data: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, "application/pdf"),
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
    Ok(pdf(file_of(&state, &id).await?))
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
    let text = fill(&b.body, &b.values, &b.people, &crate::sign::sender_name(&user), false)?;
    Ok(pdf(render(title, &text)?))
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
    fn zeichen() {
        assert_eq!(tidy("a\r\nb\tc\u{200B}d\u{2011}e ł"), "a\nb cd-e l");
        assert!(render("Vertrag", "Preis: 5 € – „gut“ …").is_ok());
        assert!(render("Vertrag", "Привет").is_err());
    }
}
