//! Zusatzmodul „Verträge unterschreiben“ (Einstellungen → Funktionen, anfangs aus).
//!
//! Ablauf: PDF auswählen → Empfänger eintragen → jeder bekommt einen eigenen Link → er weist sich
//! mit einem Code aus (an seine E-Mail oder vom Absender getrennt übermittelt) → liest das Dokument →
//! unterschreibt mit dem Finger. Haben alle unterschrieben, entsteht das versiegelte PDF mit
//! Unterschriftenblatt und Ablaufprotokoll (signpdf.rs) und liegt als Dokument im selben Bereich.
//!
//! Sicherheit:
//! - Unterschrieben wird eine eingefrorene Kopie; ihr SHA-256 muss beim Unterschreiben mitkommen.
//! - Der Link (192 Bit Zufall) steht hinter `#` – er landet nie in Server- oder Proxy-Protokollen.
//! - Ohne bestätigten Code gibt es weder Titel noch Inhalt zu sehen.
//! - Codes: höchstens 5 Eingaben je Code, höchstens 8 Codes am Tag; Zugangscodes sperren nach 10.
//! - Danach gilt ein eigenes Cookie (2 Stunden, HttpOnly, nur für /api/sign) – kein NexoraVault-Konto.

use crate::{
    auth::{client_ip, require_space, CurrentUser, Role},
    crypto::{random_token, sha256_hex},
    documents::{ingest, Ingested, NewDoc},
    error::{bad, ApiError, ApiResult},
    signpdf::{self, Proof, SignerInfo, Strokes, SIGN_H, SIGN_W},
    state::{new_id, now, AppState},
    storage::{self, Variant},
};
use axum::{
    body::Body,
    extract::{ConnectInfo, Path, Query, State},
    http::{header, HeaderMap, HeaderValue},
    response::{IntoResponse, Response},
    Json,
};
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{QueryBuilder, Sqlite};
use std::{collections::BTreeMap, net::SocketAddr};

const COOKIE: &str = "nv_sign";
const SESSION_MINUTES: i64 = 120;
const CODE_MINUTES: i64 = 10;
const CODE_TRIES: i64 = 5;
const CODES_PER_DAY: i64 = 8;
const ACCESS_TRIES: i64 = 10;
pub const MAX_PDF: usize = 20 * 1024 * 1024;
pub const MAX_SIGNERS: usize = 10;
/// So lange können Empfänger das fertige Dokument über ihren Link abholen
const DOWNLOAD_DAYS: i64 = 30;

/// Erklärung, die der Empfänger ankreuzt – steht im Ablaufprotokoll
const CONSENT: &str = "Ich habe das Dokument gelesen, bin mit dem Inhalt einverstanden und unterschreibe es elektronisch.";

const GONE: &str = "Diesen Link gibt es nicht (mehr). Bitte frag beim Absender nach.";

/// Eingaben einzeilig machen (keine Zeilenumbrüche in Protokoll, E-Mails und Betreff)
pub fn one_line(s: &str) -> String {
    s.chars().map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

fn stamp(d: chrono::DateTime<chrono::Utc>) -> String {
    d.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}
fn ago(d: chrono::Duration) -> String {
    stamp(chrono::Utc::now() - d)
}
fn local(ts: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(ts).map(|d| d.with_timezone(&chrono::Local).format("%d.%m.%Y, %H:%M:%S Uhr (UTC%:z)").to_string()).unwrap_or_else(|_| ts.to_string())
}

async fn on(state: &AppState) -> bool {
    crate::features::load(state).await.sign
}
pub async fn require_on(state: &AppState) -> ApiResult<()> {
    if on(state).await {
        Ok(())
    } else {
        Err(bad("Das Modul „Verträge unterschreiben“ ist nicht eingeschaltet (Einstellungen → Funktionen)"))
    }
}

async fn event(state: &AppState, request: &str, signer: Option<&str>, kind: &str, ip: &str, detail: &str) -> ApiResult<()> {
    sqlx::query("INSERT INTO sign_events (request_id, signer_id, at, kind, ip, detail) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(request)
        .bind(signer)
        .bind(now())
        .bind(kind)
        .bind(ip)
        .bind(detail)
        .execute(&state.db)
        .await?;
    Ok(())
}

/// Ereignis eintragen, aber höchstens `max`-mal am Tag; `false` = Grenze erreicht.
async fn event_max(state: &AppState, request: &str, signer: &str, kind: &str, ip: &str, max: i64) -> ApiResult<bool> {
    let n = sqlx::query(
        "INSERT INTO sign_events (request_id, signer_id, at, kind, ip) SELECT ?1, ?2, ?3, ?4, ?5
         WHERE (SELECT COUNT(*) FROM sign_events WHERE request_id = ?1 AND signer_id = ?2 AND kind = ?4 AND at > ?6) < ?7",
    )
    .bind(request)
    .bind(signer)
    .bind(now())
    .bind(kind)
    .bind(ip)
    .bind(ago(chrono::Duration::days(1)))
    .bind(max)
    .execute(&state.db)
    .await?
    .rows_affected();
    Ok(n == 1)
}

/// Dokumente wurden gelöscht: offene Vorgänge dazu beenden – die Empfänger kommen nicht mehr heran.
pub async fn cancel_for_documents(state: &AppState, docs: &[String]) {
    for d in docs {
        let ids: Vec<String> = sqlx::query_scalar("UPDATE sign_requests SET status = 'cancelled', finished_at = ? WHERE document_id = ? AND status = 'open' RETURNING id").bind(now()).bind(d).fetch_all(&state.db).await.unwrap_or_default();
        for id in ids {
            let _ = event(state, &id, None, "cancelled", "", "Dokument gelöscht").await;
        }
    }
}

// ---------------------------------------------------------------- Absender (angemeldet)

/// Suchindex eines Vorgangs neu schreiben (gleiche Suche wie bei den Dokumenten).
async fn index(c: &mut sqlx::SqliteConnection, id: &str) -> Result<(), sqlx::Error> {
    for t in ["sign_fts", "sign_tri"] {
        sqlx::query(&format!("DELETE FROM {t} WHERE request_id = ?")).bind(id).execute(&mut *c).await?;
        sqlx::query(&format!(
            "INSERT INTO {t} (request_id, title, people, message, content)
             SELECT r.id, r.title, (SELECT group_concat(s.name || ' ' || s.signed_name || ' ' || s.email, ' ') FROM sign_signers s WHERE s.request_id = r.id), r.message, r.content FROM sign_requests r WHERE r.id = ?"
        ))
        .bind(id)
        .execute(&mut *c)
        .await?;
    }
    Ok(())
}

/// Ein Dokument wurde gelesen: Wurde es schon vorher verschickt, ist der Vorgang jetzt auch über
/// seinen Text zu finden.
pub async fn document_read(c: &mut sqlx::SqliteConnection, document: &str, text: &str) -> Result<(), sqlx::Error> {
    if text.trim().is_empty() {
        return Ok(());
    }
    let ids: Vec<String> = sqlx::query_scalar("UPDATE sign_requests SET content = ? WHERE document_id = ? AND content = '' RETURNING id").bind(text).bind(document).fetch_all(&mut *c).await?;
    for id in ids {
        index(c, &id).await?;
    }
    Ok(())
}

pub fn sender_name(user: &CurrentUser) -> String {
    one_line([&user.full_name, &user.display_name, &user.username].into_iter().find(|n| !n.trim().is_empty()).map_or("", |s| s.as_str()))
}

#[derive(Deserialize)]
pub struct SignerBody {
    name: String,
    #[serde(default)]
    email: String,
    /// email | code
    verify: String,
}

#[derive(Deserialize)]
pub struct CreateBody {
    /// entweder ein Dokument …
    #[serde(default)]
    document_id: Option<String>,
    /// … oder eine Vorlage mit den Werten für ihre Felder
    #[serde(default)]
    template_id: Option<String>,
    #[serde(default)]
    values: BTreeMap<String, String>,
    #[serde(default)]
    message: String,
    days: i64,
    signers: Vec<SignerBody>,
}

fn valid_email(e: &str) -> bool {
    e.len() <= 200 && e.parse::<lettre::Address>().is_ok()
}

fn access_code() -> String {
    format!("{:08}", rand::rngs::OsRng.gen_range(0..100_000_000u32))
}

/// Einladungen begrenzen, damit niemand die Installation zum Massenversand nutzt.
async fn invite_quota(state: &AppState, user: &str, more: usize) -> ApiResult<()> {
    let count = |since: String| {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM audit_log WHERE user_id = ? AND action = 'sign.invite' AND at >= ?").bind(user.to_string()).bind(since).fetch_one(&state.db)
    };
    let more = more as i64;
    if count(ago(chrono::Duration::hours(1))).await? + more > 20 || count(ago(chrono::Duration::days(1))).await? + more > 60 {
        return Err(bad("Du hast gerade sehr viele Verträge verschickt – bitte später noch einmal versuchen"));
    }
    Ok(())
}

pub async fn create(State(state): State<AppState>, user: CurrentUser, Json(b): Json<CreateBody>) -> ApiResult<Json<Value>> {
    require_on(&state).await?;
    if b.document_id.is_some() == b.template_id.is_some() {
        return Err(bad("Bitte ein Dokument oder eine Vorlage wählen"));
    }
    if let Some(d) = &b.document_id {
        crate::documents::access(&state, &user, d, Role::Editor).await?;
    }
    if b.signers.is_empty() || b.signers.len() > MAX_SIGNERS {
        return Err(bad(format!("1 bis {MAX_SIGNERS} Personen eintragen")));
    }
    if !(1..=90).contains(&b.days) {
        return Err(bad("Gültigkeit: 1 bis 90 Tage"));
    }
    if b.message.chars().count() > 2000 {
        return Err(bad("Die Nachricht ist zu lang (höchstens 2000 Zeichen)"));
    }
    let mail = crate::mail::configured(&state).await;
    let mut seen = std::collections::HashSet::new();
    for s in &b.signers {
        let n = s.name.trim();
        if !(2..=100).contains(&n.chars().count()) || n.chars().any(char::is_control) {
            return Err(bad("Bitte für jede Person den vollen Namen eintragen"));
        }
        if !matches!(s.verify.as_str(), "email" | "code") {
            return Err(bad("Unbekannte Bestätigungsart"));
        }
        let e = s.email.trim();
        if (s.verify == "email" || !e.is_empty()) && !valid_email(e) {
            return Err(bad(format!("Die E-Mail-Adresse von {n} ist ungültig")));
        }
        if s.verify == "email" && !mail {
            return Err(bad("Für die Bestätigung per E-Mail muss der E-Mail-Versand eingerichtet sein (Einstellungen → E-Mail-Versand). Sonst „Zugangscode“ wählen."));
        }
        if !e.is_empty() && !seen.insert(e.to_lowercase()) {
            return Err(bad("Jede Person braucht eine eigene E-Mail-Adresse"));
        }
    }
    let sender = sender_name(&user);
    let (space, title, data, content) = match (&b.document_id, &b.template_id) {
        (Some(d), _) => {
            let (space, title, mime, content): (String, String, String, String) = sqlx::query_as("SELECT space_id, title, mime, content FROM documents WHERE id = ?").bind(d).fetch_one(&state.db).await?;
            if mime != "application/pdf" {
                return Err(bad("Unterschreiben geht nur bei PDFs. Speichere das Dokument als PDF und lade es hoch."));
            }
            (space, title, storage::read(&state, d, Variant::Original).await?, content)
        }
        (None, Some(t)) => {
            let people: Vec<_> = b.signers.iter().map(|s| crate::signtpl::Person { name: s.name.clone(), email: s.email.clone() }).collect();
            let f = crate::signtpl::fill_for(&state, &user, t, &b.values, &people, &sender).await?;
            (f.space, f.title, f.data, f.content)
        }
        (None, None) => return Err(ApiError::NotFound),
    };
    if data.len() > MAX_PDF {
        return Err(bad("Das PDF ist zu groß (höchstens 20 MB)"));
    }
    // Neu aufgebaute, saubere Fassung: Genau sie sieht der Empfänger, genau sie wird versiegelt
    let out = crate::process::pdf_helper("prepare", &data, &[]).await.map_err(bad)?;
    let (n, data) = out.split_first_chunk::<4>().ok_or_else(|| ApiError::Internal(anyhow::anyhow!("leeres Ergebnis")))?;
    let (pages, data) = (u32::from_le_bytes(*n), data.to_vec());
    if data.len() > MAX_PDF + MAX_PDF / 4 {
        return Err(bad("Das PDF ist zu groß (höchstens 20 MB)"));
    }
    let sha = sha256_hex(&data);
    let title = one_line(&title);
    invite_quota(&state, &user.id, b.signers.iter().filter(|s| !s.email.trim().is_empty()).count()).await?;

    let id = new_id();
    let mut ids = Vec::new();
    {
        let _write = state.write_lock.lock().await;
        let mut tx = state.db.begin().await?;
        sqlx::query("INSERT INTO sign_requests (id, space_id, document_id, title, message, created_by, sender_name, created_at, expires_at, pages, sha256, template_id, content) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")
            .bind(&id)
            .bind(&space)
            .bind(&b.document_id)
            .bind(&title)
            .bind(b.message.trim())
            .bind(&user.id)
            .bind(&sender)
            .bind(now())
            .bind(stamp(chrono::Utc::now() + chrono::Duration::days(b.days)))
            .bind(pages as i64)
            .bind(&sha)
            .bind(&b.template_id)
            .bind(&content)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO sign_files (request_id, kind, data) VALUES (?, 'original', ?)").bind(&id).bind(&data).execute(&mut *tx).await?;
        for (n, s) in b.signers.iter().enumerate() {
            let (sid, token) = (new_id(), random_token(24));
            let code = if s.verify == "code" { state.vault.encrypt_str(&access_code())? } else { String::new() };
            sqlx::query("INSERT INTO sign_signers (id, request_id, position, name, email, verify, access_code, token_hash, token_enc) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)")
                .bind(&sid)
                .bind(&id)
                .bind(n as i64)
                .bind(s.name.trim())
                .bind(s.email.trim())
                .bind(&s.verify)
                .bind(code)
                .bind(sha256_hex(token.as_bytes()))
                .bind(state.vault.encrypt_str(&token)?)
                .execute(&mut *tx)
                .await?;
            ids.push(sid);
        }
        index(&mut tx, &id).await?;
        tx.commit().await?;
    }
    event(&state, &id, None, "created", "", &format!("von {sender}, Fingerabdruck {sha}")).await?;
    crate::audit::log(&state.db, Some(&user.id), Some(&space), "sign.create", &id, &title).await;
    // Eigene Aufgabe: Schließt jemand gerade jetzt die Seite, gehen trotzdem alle Einladungen raus
    let problems = tokio::spawn(async move {
        let mut problems = Vec::new();
        for sid in ids {
            if let Err(e) = invite(&state, &user.id, &sid).await {
                problems.push(e);
            }
        }
        problems
    })
    .await
    .map_err(anyhow::Error::from)?;
    Ok(Json(json!({"id": id, "problems": problems})))
}

#[derive(sqlx::FromRow)]
struct Signer {
    id: String,
    request_id: String,
    name: String,
    email: String,
    verify: String,
    access_code: String,
    token_enc: String,
    status: String,
    code_sent_at: String,
    code_day: String,
    code_count: i64,
    fails: i64,
    viewed_at: Option<String>,
    signed_at: Option<String>,
    signed_name: String,
    strokes: String,
    ip: String,
    decline_reason: String,
}
const SIGNER: &str = "id, request_id, name, email, verify, access_code, token_enc, status, code_sent_at, code_day, code_count, fails, viewed_at, signed_at, signed_name, strokes, ip, decline_reason";

#[derive(sqlx::FromRow, Serialize, Clone)]
struct Request {
    id: String,
    space_id: String,
    document_id: Option<String>,
    title: String,
    message: String,
    status: String,
    created_by: Option<String>,
    sender_name: String,
    created_at: String,
    expires_at: String,
    finished_at: Option<String>,
    pages: i64,
    sha256: String,
    signed_sha256: Option<String>,
    result_document_id: Option<String>,
}
const REQUEST: &str = "id, space_id, document_id, title, message, status, created_by, sender_name, created_at, expires_at, finished_at, pages, sha256, signed_sha256, result_document_id";

impl Request {
    /// Zustand inklusive „abgelaufen“
    fn state(&self) -> &str {
        if self.status == "open" && self.expires_at < now() {
            "expired"
        } else {
            &self.status
        }
    }
}

async fn request(state: &AppState, id: &str) -> ApiResult<Request> {
    sqlx::query_as(&format!("SELECT {REQUEST} FROM sign_requests WHERE id = ?")).bind(id).fetch_optional(&state.db).await?.ok_or(ApiError::NotFound)
}
async fn signers(state: &AppState, request: &str) -> ApiResult<Vec<Signer>> {
    Ok(sqlx::query_as(&format!("SELECT {SIGNER} FROM sign_signers WHERE request_id = ? ORDER BY position")).bind(request).fetch_all(&state.db).await?)
}
async fn signer(state: &AppState, id: &str) -> ApiResult<Signer> {
    sqlx::query_as(&format!("SELECT {SIGNER} FROM sign_signers WHERE id = ?")).bind(id).fetch_optional(&state.db).await?.ok_or(ApiError::NotFound)
}

fn link(state: &AppState, token: &str) -> String {
    format!("{}/sign#{token}", state.cfg.public_url)
}

/// Einladung per E-Mail (falls Adresse und Mailserver da sind). Fehler in einfachen Worten.
async fn invite(state: &AppState, user: &str, signer_id: &str) -> Result<(), String> {
    let plain = |e: ApiError| e.to_string();
    let s = signer(state, signer_id).await.map_err(plain)?;
    if s.email.is_empty() || !crate::mail::configured(state).await {
        return Ok(());
    }
    let r = request(state, &s.request_id).await.map_err(plain)?;
    let token = state.vault.decrypt_str(&s.token_enc).map_err(|_| "Link nicht lesbar".to_string())?;
    let how = if s.verify == "email" { "Beim Öffnen schicken wir dir zur Sicherheit einen Code an diese E-Mail-Adresse." } else { "Zum Öffnen brauchst du den Zugangscode, den dir der Absender getrennt mitteilt." };
    let message = if r.message.is_empty() { String::new() } else { format!("\nNachricht von {}:\n{}\n", r.sender_name, r.message) };
    let body = format!(
        "Guten Tag {},\n\n{} bittet dich, ein Dokument zu unterschreiben.\n{message}\nAnsehen und unterschreiben (geht direkt am Handy):\n{}\n\n{how}\nGültig bis {}.\n\nDer Link ist nur für dich – bitte nicht weiterleiten. Du kennst den Absender nicht? Dann ignoriere diese E-Mail.",
        s.name,
        r.sender_name,
        link(state, &token),
        local(&r.expires_at)
    );
    let subject = format!("{} bittet um deine Unterschrift", r.sender_name.chars().filter(|c| !c.is_control()).collect::<String>());
    match crate::mail::send(state, &s.email, &subject, body).await {
        Ok(()) => {
            event(state, &r.id, Some(&s.id), "invited", "", &s.email).await.map_err(plain)?;
            crate::audit::log(&state.db, Some(user), Some(&r.space_id), "sign.invite", &r.id, &s.email).await;
            Ok(())
        }
        Err(e) => Err(format!("Die E-Mail an {} ging nicht raus: {}", s.email, crate::mail::smtp_plain(&e))),
    }
}

#[derive(Deserialize)]
pub struct ListQuery {
    q: Option<String>,
    space: Option<String>,
    /// open | done | other (abgelehnt, zurückgezogen, abgelaufen); leer = alle
    state: Option<String>,
    page: Option<i64>,
    per_page: Option<i64>,
}

/// Vorgänge aller Bereiche, in denen man bearbeiten darf (nur dort sind Links und Codes sichtbar).
/// Gesucht wird wie bei den Dokumenten: Titel, Personen, Nachricht und Vertragstext.
pub async fn list(State(state): State<AppState>, user: CurrentUser, Query(q): Query<ListQuery>) -> ApiResult<Json<Value>> {
    let per_page = q.per_page.unwrap_or(50).clamp(1, 100);
    let page = q.page.unwrap_or(1).clamp(1, 1_000_000);
    let search = q.q.as_deref().map(crate::documents::parse_search).unwrap_or_default();
    let now = now();
    let base = |select: &str| {
        let mut b: QueryBuilder<Sqlite> = QueryBuilder::new(select);
        b.push(" FROM sign_requests WHERE space_id IN (SELECT space_id FROM space_members WHERE role IN ('owner', 'editor') AND user_id = ").push_bind(user.id.clone()).push(")");
        if let Some(s) = q.space.as_deref().filter(|s| !s.is_empty()) {
            b.push(" AND space_id = ").push_bind(s.to_string());
        }
        b
    };
    // Zustand inklusive „abgelaufen“, wie Request::state
    let group = |b: &mut QueryBuilder<Sqlite>| {
        b.push("(CASE WHEN status = 'done' THEN 'done' WHEN status = 'finishing' OR (status = 'open' AND expires_at >= ").push_bind(now.clone()).push(") THEN 'open' ELSE 'other' END)");
    };
    let filtered = |select: &str| {
        let mut b = base(select);
        for (table, expr) in [("sign_tri", &search.tri), ("sign_fts", &search.word)] {
            if let Some(e) = expr {
                b.push(format!(" AND id IN (SELECT request_id FROM {table} WHERE {table} MATCH ")).push_bind(e.clone()).push(")");
            }
        }
        if let Some(s) = q.state.as_deref().filter(|s| !s.is_empty()) {
            b.push(" AND ");
            group(&mut b);
            b.push(" = ").push_bind(s.to_string());
        }
        b
    };
    let count = |name: &'static str| {
        let mut b = base("SELECT COUNT(*)");
        b.push(" AND ");
        group(&mut b);
        b.push(" = ").push_bind(name);
        b
    };
    let total: i64 = filtered("SELECT COUNT(*)").build_query_scalar().fetch_one(&state.db).await?;
    let mut b = filtered(&format!("SELECT {REQUEST}"));
    b.push(" ORDER BY created_at DESC, id LIMIT ").push_bind(per_page).push(" OFFSET ").push_bind((page - 1) * per_page);
    let rows: Vec<Request> = b.build_query_as().fetch_all(&state.db).await?;
    let mut items = Vec::with_capacity(rows.len());
    for r in rows {
        let id = r.id.clone();
        let mut v = view(&state, r).await?;
        // Fundstelle im Vertragstext
        for term in &search.terms {
            let s: Option<String> = sqlx::query_scalar("SELECT substr(content, max(1, instr(lower(content), lower(?1)) - 70), 220) FROM sign_requests WHERE id = ?2 AND instr(lower(content), lower(?1)) > 0")
                .bind(term)
                .bind(&id)
                .fetch_optional(&state.db)
                .await?;
            if let Some(s) = s {
                v["snippet"] = json!(crate::documents::snippet(&s, &search.terms));
                break;
            }
        }
        items.push(v);
    }
    let open: i64 = count("open").build_query_scalar().fetch_one(&state.db).await?;
    let done: i64 = count("done").build_query_scalar().fetch_one(&state.db).await?;
    let other: i64 = count("other").build_query_scalar().fetch_one(&state.db).await?;
    Ok(Json(json!({"total": total, "page": page, "per_page": per_page, "items": items, "counts": {"open": open, "done": done, "other": other}})))
}

async fn view(state: &AppState, r: Request) -> ApiResult<Value> {
    let open = r.state() == "open";
    let people: Vec<Value> = signers(state, &r.id)
        .await?
        .into_iter()
        .map(|s| {
            json!({
                "id": s.id, "name": s.name, "email": s.email, "verify": s.verify, "status": s.status, "viewed_at": s.viewed_at, "signed_at": s.signed_at,
                "signed_name": s.signed_name, "decline_reason": s.decline_reason,
                "locked": s.verify == "code" && s.fails >= ACCESS_TRIES,
                "token": if open && s.status == "open" { state.vault.decrypt_str(&s.token_enc).ok() } else { None },
                "access_code": if open && s.status == "open" && !s.access_code.is_empty() { state.vault.decrypt_str(&s.access_code).ok() } else { None },
            })
        })
        .collect();
    let mut v = serde_json::to_value(&r).map_err(anyhow::Error::from)?;
    v["status"] = json!(r.state());
    v["signers"] = json!(people);
    Ok(v)
}

async fn mine(state: &AppState, user: &CurrentUser, id: &str, min: Role) -> ApiResult<Request> {
    let r = request(state, id).await?;
    require_space(state, user, &r.space_id, min).await?;
    Ok(r)
}

pub async fn get(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let r = mine(&state, &user, &id, Role::Editor).await?;
    let events = protocol(&state, &r.id).await?;
    let mut v = view(&state, r).await?;
    v["events"] = json!(events);
    Ok(Json(v))
}

/// Einladung noch einmal schicken; beim Zugangscode gibt es einen neuen (und die Sperre ist weg).
pub async fn resend(State(state): State<AppState>, user: CurrentUser, Path((id, signer_id)): Path<(String, String)>) -> ApiResult<Json<Value>> {
    require_on(&state).await?;
    let r = mine(&state, &user, &id, Role::Editor).await?;
    let s = signer(&state, &signer_id).await?;
    if s.request_id != r.id {
        return Err(ApiError::NotFound);
    }
    if r.state() != "open" || s.status != "open" {
        return Err(bad("Dieser Vorgang ist schon abgeschlossen"));
    }
    if s.verify == "code" {
        sqlx::query("UPDATE sign_signers SET access_code = ?, fails = 0 WHERE id = ?").bind(state.vault.encrypt_str(&access_code())?).bind(&s.id).execute(&state.db).await?;
        // Wer mit dem alten Code hineinkam, ist damit draußen
        sqlx::query("DELETE FROM sign_sessions WHERE signer_id = ?").bind(&s.id).execute(&state.db).await?;
        event(&state, &r.id, Some(&s.id), "new_access_code", "", "").await?;
    }
    if !s.email.is_empty() {
        invite_quota(&state, &user.id, 1).await?;
        invite(&state, &user.id, &s.id).await.map_err(bad)?;
    }
    Ok(Json(json!({"ok": true})))
}

/// Zurückziehen: Links sind sofort tot.
pub async fn cancel(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let r = mine(&state, &user, &id, Role::Editor).await?;
    let n = sqlx::query("UPDATE sign_requests SET status = 'cancelled', finished_at = ? WHERE id = ? AND status = 'open'").bind(now()).bind(&id).execute(&state.db).await?.rows_affected();
    if n == 0 {
        return Err(bad("Dieser Vorgang ist schon abgeschlossen"));
    }
    event(&state, &id, None, "cancelled", "", "").await?;
    crate::audit::log(&state.db, Some(&user.id), Some(&r.space_id), "sign.cancel", &id, &r.title).await;
    Ok(Json(json!({"ok": true})))
}

/// Vorgang samt Nachweis löschen – nur Besitzer, nur wenn er nicht mehr läuft.
pub async fn delete(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let r = mine(&state, &user, &id, Role::Owner).await?;
    if matches!(r.state(), "open" | "finishing") {
        return Err(bad("Bitte zuerst zurückziehen"));
    }
    sqlx::query("DELETE FROM sign_requests WHERE id = ?").bind(&id).execute(&state.db).await?;
    crate::audit::log(&state.db, Some(&user.id), Some(&r.space_id), "sign.delete", &id, &r.title).await;
    Ok(Json(json!({"ok": true})))
}

async fn pdf_response(state: &AppState, r: &Request, kind: &str, download: bool) -> ApiResult<Response> {
    let data: Vec<u8> = sqlx::query_scalar("SELECT data FROM sign_files WHERE request_id = ? AND kind = ?").bind(&r.id).bind(kind).fetch_optional(&state.db).await?.ok_or(ApiError::NotFound)?;
    let name = format!("{}{}.pdf", crate::export::safe_name(&r.title, "Vertrag"), if kind == "signed" { " – unterschrieben" } else { "" });
    let mut res = Response::new(Body::from(data));
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/pdf"));
    h.insert(header::CONTENT_DISPOSITION, HeaderValue::from_str(&crate::documents::disposition(if download { "attachment" } else { "inline" }, &name)).unwrap_or(HeaderValue::from_static("attachment")));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    h.insert("content-security-policy", HeaderValue::from_static("default-src 'none'; img-src 'self' data:; style-src 'unsafe-inline'; object-src 'self'"));
    Ok(res)
}

pub async fn signed_file(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Response> {
    let r = mine(&state, &user, &id, Role::Editor).await?;
    pdf_response(&state, &r, "signed", true).await
}

// ---------------------------------------------------------------- Empfänger (ohne Konto)

#[derive(Deserialize)]
pub struct TokenBody {
    token: String,
}

/// Link prüfen. Bei falschem Link immer dieselbe Antwort.
async fn by_token(state: &AppState, token: &str) -> ApiResult<(Signer, Request)> {
    if !on(state).await || token.len() > 64 {
        return Err(bad(GONE));
    }
    let id: Option<String> = sqlx::query_scalar("SELECT id FROM sign_signers WHERE token_hash = ?").bind(sha256_hex(token.as_bytes())).fetch_optional(&state.db).await?;
    let s = signer(state, &id.ok_or_else(|| bad(GONE))?).await?;
    let r = request(state, &s.request_id).await?;
    Ok((s, r))
}

/// Kann mit dem Link (noch) etwas gemacht werden?
fn usable(r: &Request) -> ApiResult<()> {
    match r.state() {
        "open" | "finishing" => Ok(()),
        "done" if r.finished_at.as_deref().unwrap_or("") > ago(chrono::Duration::days(DOWNLOAD_DAYS)).as_str() => Ok(()),
        "done" => Err(bad("Alle haben unterschrieben. Der Abruf über diesen Link ist abgelaufen – bitte frag beim Absender nach dem Dokument.")),
        "cancelled" => Err(bad("Der Absender hat dieses Dokument zurückgezogen.")),
        "declined" => Err(bad("Dieses Dokument wurde abgelehnt und kann nicht mehr unterschrieben werden.")),
        _ => Err(bad("Die Frist zum Unterschreiben ist abgelaufen. Bitte frag beim Absender nach einem neuen Link.")),
    }
}

fn masked(email: &str) -> String {
    match email.split_once('@') {
        Some((u, d)) => format!("{}•••@{d}", u.chars().take(1).collect::<String>()),
        None => String::new(),
    }
}

/// Startseite: Wer bittet um die Unterschrift, wie weist man sich aus? Noch ohne Titel und Inhalt.
pub async fn open(State(state): State<AppState>, Json(b): Json<TokenBody>) -> ApiResult<Json<Value>> {
    let (s, r) = by_token(&state, &b.token).await?;
    usable(&r)?;
    Ok(Json(json!({"sender": r.sender_name, "name": s.name, "verify": s.verify, "email": masked(&s.email), "expires_at": r.expires_at, "status": r.state(), "signed": s.status == "signed"})))
}

pub async fn send_code(State(state): State<AppState>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(b): Json<TokenBody>) -> ApiResult<Json<Value>> {
    let (s, r) = by_token(&state, &b.token).await?;
    usable(&r)?;
    if s.verify != "email" {
        return Err(bad("Hier brauchst du den Zugangscode vom Absender"));
    }
    let (day, minute_ago) = (now()[..10].to_string(), ago(chrono::Duration::seconds(45)));
    let used = if s.code_day == day { s.code_count } else { 0 };
    if used >= CODES_PER_DAY {
        return Err(bad("Für heute wurden zu viele Codes angefordert. Bitte versuche es morgen wieder oder melde dich beim Absender."));
    }
    let code = format!("{:06}", rand::rngs::OsRng.gen_range(0..1_000_000u32));
    // Belegen, bevor verschickt wird; der alte Zeitstempel in der Bedingung verhindert Doppelversand
    let n = sqlx::query(
        "UPDATE sign_signers SET code_hash = ?, code_expires = ?, code_sent_at = ?, code_day = ?, code_count = ?, fails = 0
         WHERE id = ? AND code_sent_at = ? AND code_sent_at < ?",
    )
    .bind(sha256_hex(format!("{}|{code}", s.id).as_bytes()))
    .bind(stamp(chrono::Utc::now() + chrono::Duration::minutes(CODE_MINUTES)))
    .bind(now())
    .bind(&day)
    .bind(used + 1)
    .bind(&s.id)
    .bind(&s.code_sent_at)
    .bind(minute_ago)
    .execute(&state.db)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(bad("Der Code ist gerade erst unterwegs. Warte kurz und sieh auch im Spam-Ordner nach."));
    }
    let body = format!("Dein Code: {code}\n\nEr gilt {CODE_MINUTES} Minuten und bestätigt, dass du das Dokument von {} öffnest.\nGib ihn an niemanden weiter – auch nicht an den Absender. Hast du keinen Code angefordert, ignoriere diese E-Mail.", r.sender_name);
    crate::mail::send(&state, &s.email, &format!("{code} ist dein Code"), body).await.map_err(|e| {
        let _ = crate::mail::smtp_plain(&e);
        bad("Der Code konnte nicht verschickt werden. Versuche es gleich noch einmal oder melde dich beim Absender.")
    })?;
    event(&state, &r.id, Some(&s.id), "code_sent", &client_ip(&state, &addr, &headers), &s.email).await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct VerifyBody {
    token: String,
    code: String,
}

pub async fn verify(State(state): State<AppState>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(b): Json<VerifyBody>) -> ApiResult<Response> {
    let (s, r) = by_token(&state, &b.token).await?;
    usable(&r)?;
    let ip = client_ip(&state, &addr, &headers);
    let given: String = b.code.chars().filter(char::is_ascii_digit).take(12).collect();
    let same = |a: &str, b: &str| bool::from(subtle::ConstantTimeEq::ct_eq(a.as_bytes(), b.as_bytes()));
    if s.verify == "email" {
        // Versuch zuerst zählen, dann vergleichen
        let hash: Option<String> = sqlx::query_scalar("UPDATE sign_signers SET fails = fails + 1 WHERE id = ? AND code_hash <> '' AND code_expires > ? AND fails < ? RETURNING code_hash")
            .bind(&s.id)
            .bind(now())
            .bind(CODE_TRIES)
            .fetch_optional(&state.db)
            .await?;
        let hash = hash.ok_or_else(|| bad("Der Code ist abgelaufen oder zu oft falsch eingegeben worden. Bitte fordere einen neuen an."))?;
        if !same(&hash, &sha256_hex(format!("{}|{given}", s.id).as_bytes())) {
            event(&state, &r.id, Some(&s.id), "code_wrong", &ip, "").await?;
            return Err(bad("Der Code stimmt nicht."));
        }
        // Nur einmal gültig
        if sqlx::query("UPDATE sign_signers SET code_hash = '', fails = 0 WHERE id = ? AND code_hash = ?").bind(&s.id).bind(&hash).execute(&state.db).await?.rows_affected() == 0 {
            return Err(bad("Der Code wurde schon benutzt. Bitte fordere einen neuen an."));
        }
    } else {
        let enc: Option<String> = sqlx::query_scalar("UPDATE sign_signers SET fails = fails + 1 WHERE id = ? AND fails < ? RETURNING access_code").bind(&s.id).bind(ACCESS_TRIES).fetch_optional(&state.db).await?;
        let enc = enc.ok_or_else(|| bad("Zu oft falsch eingegeben – der Zugang ist gesperrt. Bitte den Absender um einen neuen Zugangscode."))?;
        if !same(&state.vault.decrypt_str(&enc)?, &given) {
            event(&state, &r.id, Some(&s.id), "code_wrong", &ip, "").await?;
            return Err(bad("Der Zugangscode stimmt nicht."));
        }
        sqlx::query("UPDATE sign_signers SET fails = 0 WHERE id = ?").bind(&s.id).execute(&state.db).await?;
    }
    // Begrenzt, damit niemand das Ablaufprotokoll fluten kann (Zählen und Eintragen in einem Schritt)
    if !event_max(&state, &r.id, &s.id, "verified", &ip, 20).await? {
        return Err(bad("Heute wurde dieser Zugang schon sehr oft geöffnet. Bitte versuche es morgen wieder."));
    }
    let token = random_token(32);
    // Je Empfänger gilt nur die jüngste Bestätigung
    sqlx::query("DELETE FROM sign_sessions WHERE signer_id = ?").bind(&s.id).execute(&state.db).await?;
    sqlx::query("INSERT INTO sign_sessions (id, signer_id, expires_at) VALUES (?, ?, ?)")
        .bind(sha256_hex(token.as_bytes()))
        .bind(&s.id)
        .bind(stamp(chrono::Utc::now() + chrono::Duration::minutes(SESSION_MINUTES)))
        .execute(&state.db)
        .await?;
    let secure = if state.cfg.secure_cookie { "; Secure" } else { "" };
    let cookie = format!("{COOKIE}={token}; Path=/api/sign; HttpOnly; SameSite=Strict; Max-Age={}{secure}", SESSION_MINUTES * 60);
    Ok(([(header::SET_COOKIE, cookie)], Json(json!({"ok": true}))).into_response())
}

/// Bestätigter Empfänger aus dem Cookie
async fn session(state: &AppState, headers: &HeaderMap) -> ApiResult<(Signer, Request)> {
    let expired = || bad("Deine Bestätigung ist abgelaufen. Öffne den Link aus der E-Mail noch einmal.");
    if !on(state).await {
        return Err(bad(GONE));
    }
    let token = headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).find_map(|c| c.trim().strip_prefix("nv_sign=")).ok_or_else(expired)?;
    let id: Option<String> = sqlx::query_scalar("SELECT signer_id FROM sign_sessions WHERE id = ? AND expires_at > ?").bind(sha256_hex(token.as_bytes())).bind(now()).fetch_optional(&state.db).await?;
    let s = signer(state, &id.ok_or_else(expired)?).await?;
    let r = request(state, &s.request_id).await?;
    usable(&r)?;
    Ok((s, r))
}

pub async fn details(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let (s, r) = session(&state, &headers).await?;
    let people: Vec<Value> = signers(&state, &r.id).await?.iter().map(|x| json!({"name": x.name, "status": x.status, "me": x.id == s.id})).collect();
    Ok(Json(json!({
        "title": r.title, "message": r.message, "sender": r.sender_name, "status": r.state(), "pages": r.pages, "sha256": r.sha256, "expires_at": r.expires_at,
        "me": {"id": s.id, "name": s.name, "status": s.status}, "signers": people, "consent": CONSENT, "width": SIGN_W, "height": SIGN_H,
    })))
}

/// Das Dokument zum Lesen – sobald alle unterschrieben haben, die fertige Fassung.
pub async fn file(State(state): State<AppState>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap) -> ApiResult<Response> {
    let (s, r) = session(&state, &headers).await?;
    if r.status == "done" {
        event_max(&state, &r.id, &s.id, "downloaded", &client_ip(&state, &addr, &headers), 20).await?;
        return pdf_response(&state, &r, "signed", true).await;
    }
    let n = sqlx::query("UPDATE sign_signers SET viewed_at = ? WHERE id = ? AND viewed_at IS NULL").bind(now()).bind(&s.id).execute(&state.db).await?.rows_affected();
    if n == 1 {
        event(&state, &r.id, Some(&s.id), "viewed", &client_ip(&state, &addr, &headers), "").await?;
    }
    pdf_response(&state, &r, "original", false).await
}

fn check_strokes(s: &Strokes) -> ApiResult<()> {
    let points: usize = s.iter().map(Vec::len).sum();
    if s.len() > 300 || points > 20_000 || s.iter().any(Vec::is_empty) || s.iter().flatten().any(|(x, y)| !(0..=SIGN_W).contains(x) || !(0..=SIGN_H).contains(y)) {
        return Err(bad("Die Unterschrift konnte nicht übernommen werden. Bitte lösche sie und unterschreibe noch einmal."));
    }
    // Ein Punkt oder Strichlein ist keine Unterschrift
    let length: f64 = s.iter().flat_map(|l| l.windows(2)).map(|w| f64::from((w[0].0 - w[1].0).pow(2) + (w[0].1 - w[1].1).pow(2)).sqrt()).sum();
    if length < 200.0 {
        return Err(bad("Bitte unterschreibe im Feld mit deinem Namen."));
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct SubmitBody {
    /// Empfänger, für den die Seite geladen wurde (schützt vor Verwechslung bei mehreren offenen Links)
    signer: String,
    name: String,
    strokes: Strokes,
    consent: bool,
    sha256: String,
}

pub async fn submit(State(state): State<AppState>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(b): Json<SubmitBody>) -> ApiResult<Json<Value>> {
    let (s, r) = session(&state, &headers).await?;
    if s.id != b.signer || b.sha256 != r.sha256 {
        return Err(bad("Es ist noch ein anderes Dokument geöffnet. Bitte öffne den Link aus der E-Mail neu."));
    }
    if s.status != "open" || r.state() != "open" {
        return Err(bad("Du hast schon unterschrieben oder der Vorgang ist abgeschlossen."));
    }
    if s.viewed_at.is_none() {
        return Err(bad("Bitte sieh dir zuerst das Dokument an."));
    }
    if !b.consent {
        return Err(bad("Bitte bestätige, dass du das Dokument gelesen hast und unterschreiben möchtest."));
    }
    let name = b.name.split_whitespace().collect::<Vec<_>>().join(" ");
    if !(2..=100).contains(&name.chars().count()) || name.chars().any(char::is_control) {
        return Err(bad("Bitte gib deinen vollen Namen ein."));
    }
    check_strokes(&b.strokes)?;
    let ip = client_ip(&state, &addr, &headers);
    let ua: String = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("").chars().filter(|c| !c.is_control()).take(300).collect();
    {
        let _write = state.write_lock.lock().await;
        let mut tx = state.db.begin().await?;
        // Alle Bedingungen noch einmal im selben Schritt: nicht zweimal, nicht nach Rückzug oder Ablauf
        let n = sqlx::query(
            "UPDATE sign_signers SET status = 'signed', signed_at = ?1, signed_name = ?2, strokes = ?3, ip = ?4, user_agent = ?5
             WHERE id = ?6 AND status = 'open' AND EXISTS (SELECT 1 FROM sign_requests q WHERE q.id = request_id AND q.status = 'open' AND q.expires_at > ?1)",
        )
        .bind(now())
        .bind(&name)
        .bind(serde_json::to_string(&b.strokes).map_err(anyhow::Error::from)?)
        .bind(&ip)
        .bind(&ua)
        .bind(&s.id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if n == 0 {
            return Err(bad("Du hast schon unterschrieben oder der Vorgang ist abgeschlossen."));
        }
        sqlx::query("INSERT INTO sign_events (request_id, signer_id, at, kind, ip, detail) VALUES (?, ?, ?, 'signed', ?, ?)")
            .bind(&r.id)
            .bind(&s.id)
            .bind(now())
            .bind(&ip)
            .bind(format!("als „{name}“ mit der Erklärung: „{CONSENT}“ Gerät: {ua}"))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
    }
    crate::audit::log(&state.db, None, Some(&r.space_id), "sign.signed", &r.id, &name).await;
    // Fertigstellen im Hintergrund: Der Empfänger wartet nicht auf Versiegelung und E-Mails
    let (st, id) = (state.clone(), r.id.clone());
    tokio::spawn(async move { finish(&st, &id).await });
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct DeclineBody {
    signer: String,
    #[serde(default)]
    reason: String,
}

pub async fn decline(State(state): State<AppState>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(b): Json<DeclineBody>) -> ApiResult<Json<Value>> {
    let (s, r) = session(&state, &headers).await?;
    if s.id != b.signer {
        return Err(bad("Es ist noch ein anderes Dokument geöffnet. Bitte öffne den Link aus der E-Mail neu."));
    }
    let reason: String = b.reason.trim().chars().take(500).collect();
    let mut tx = state.db.begin().await?;
    let n = sqlx::query("UPDATE sign_requests SET status = 'declined', finished_at = ?1 WHERE id = ?2 AND status = 'open' AND expires_at > ?1 AND EXISTS (SELECT 1 FROM sign_signers x WHERE x.id = ?3 AND x.status = 'open')")
        .bind(now())
        .bind(&r.id)
        .bind(&s.id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(bad("Du hast schon unterschrieben oder der Vorgang ist abgeschlossen."));
    }
    sqlx::query("UPDATE sign_signers SET status = 'declined', decline_reason = ? WHERE id = ?").bind(&reason).bind(&s.id).execute(&mut *tx).await?;
    tx.commit().await?;
    event(&state, &r.id, Some(&s.id), "declined", &client_ip(&state, &addr, &headers), &reason).await?;
    let st = state.clone();
    tokio::spawn(async move {
        let why = if reason.is_empty() { String::new() } else { format!("\n\nBegründung: {reason}") };
        notify_sender(&st, &r, &format!("{} hat abgelehnt", s.name), &format!("{} hat die Unterschrift unter „{}“ abgelehnt.{why}", s.name, r.title)).await;
    });
    Ok(Json(json!({"ok": true})))
}

async fn notify_sender(state: &AppState, r: &Request, subject: &str, text: &str) {
    let Some(user) = &r.created_by else { return };
    let email: Option<String> = sqlx::query_scalar("SELECT email FROM users WHERE id = ? AND disabled = 0 AND email <> ''").bind(user).fetch_optional(&state.db).await.ok().flatten();
    if let Some(email) = email {
        if crate::mail::configured(state).await {
            if let Err(e) = crate::mail::send(state, &email, subject, format!("{text}\n\n{}/contracts/signatures\n\n– NexoraVault", state.cfg.public_url)).await {
                tracing::warn!("Nachricht an Absender: {e:#}");
            }
        }
    }
}

// ---------------------------------------------------------------- Fertigstellen

fn event_text(kind: &str) -> &'static str {
    match kind {
        "created" => "Vorgang angelegt",
        "invited" => "Einladung verschickt",
        "code_sent" => "Bestätigungscode verschickt",
        "code_wrong" => "Falscher Code eingegeben",
        "new_access_code" => "Neuer Zugangscode vergeben",
        "verified" => "Mit Code bestätigt",
        "viewed" => "Dokument geöffnet",
        "signed" => "Unterschrieben",
        "declined" => "Abgelehnt",
        "cancelled" => "Vom Absender zurückgezogen",
        "completed" => "Fertiges Dokument versiegelt",
        "downloaded" => "Fertiges Dokument heruntergeladen",
        _ => "Ereignis",
    }
}

async fn protocol(state: &AppState, id: &str) -> ApiResult<Vec<String>> {
    let rows: Vec<(String, String, String, String, Option<String>)> =
        sqlx::query_as("SELECT e.at, e.kind, e.ip, e.detail, s.name FROM sign_events e LEFT JOIN sign_signers s ON s.id = e.signer_id WHERE e.request_id = ? ORDER BY e.id").bind(id).fetch_all(&state.db).await?;
    // Alles Wesentliche steht immer im Protokoll. Nur Nebensächliches (Codes, Öffnen) ist gedeckelt –
    // und dann steht dabei, wie viel fehlt.
    const MINOR: &[&str] = &["code_sent", "code_wrong", "verified", "downloaded"];
    let (mut minor, mut omitted) = (0, 0);
    let rows: Vec<_> = rows
        .into_iter()
        .filter(|r| {
            let m = MINOR.contains(&r.1.as_str());
            minor += usize::from(m);
            let keep = !m || minor <= 200;
            omitted += usize::from(!keep);
            keep
        })
        .collect();
    let mut out: Vec<String> = rows
        .into_iter()
        .map(|(at, kind, ip, detail, name)| {
            let mut t = format!("{} – {}", local(&at), event_text(&kind));
            if let Some(n) = name {
                t.push_str(&format!(" – {n}"));
            }
            if !detail.is_empty() {
                t.push_str(&format!(" ({detail})"));
            }
            if !ip.is_empty() {
                t.push_str(&format!(", IP {ip}"));
            }
            t
        })
        .collect();
    if omitted > 0 {
        out.push(format!("{omitted} weitere Ereignisse (Code-Eingaben, Öffnen) sind hier nicht einzeln aufgeführt"));
    }
    Ok(out)
}

/// Haben alle unterschrieben, das versiegelte PDF erzeugen. Darf beliebig oft aufgerufen werden.
pub async fn finish(state: &AppState, id: &str) {
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard = ONE.lock().await;
    if let Err(e) = finish_inner(state, id).await {
        // Bleibt auf „finishing“ und wird vom Hintergrundlauf erneut versucht
        tracing::error!("Unterschriebenes Dokument {id} fertigstellen: {e}");
    }
}

async fn finish_inner(state: &AppState, id: &str) -> ApiResult<()> {
    sqlx::query("UPDATE sign_requests SET status = 'finishing' WHERE id = ? AND status = 'open' AND NOT EXISTS (SELECT 1 FROM sign_signers WHERE request_id = sign_requests.id AND status <> 'signed')").bind(id).execute(&state.db).await?;
    let r = request(state, id).await?;
    if r.status != "finishing" {
        return Ok(());
    }
    let people = signers(state, id).await?;
    let original: Vec<u8> = sqlx::query_scalar("SELECT data FROM sign_files WHERE request_id = ? AND kind = 'original'").bind(id).fetch_one(&state.db).await?;
    if sha256_hex(&original) != r.sha256 {
        return Err(ApiError::Internal(anyhow::anyhow!("eingefrorene Fassung passt nicht zum Fingerabdruck")));
    }
    let mut infos = Vec::new();
    let mut raw = Vec::new();
    for s in &people {
        let strokes: Strokes = serde_json::from_str(&s.strokes).map_err(anyhow::Error::from)?;
        raw.push(json!({"name": s.name, "signed_name": s.signed_name, "email": s.email, "verify": s.verify, "signed_at": s.signed_at, "ip": s.ip, "strokes": strokes}));
        infos.push(SignerInfo {
            name: s.name.clone(),
            signed_name: s.signed_name.clone(),
            email: s.email.clone(),
            verified: if s.verify == "email" { "Einmalcode an die E-Mail-Adresse" } else { "Zugangscode, vom Absender getrennt mitgeteilt" }.into(),
            signed_at: local(s.signed_at.as_deref().unwrap_or("")),
            ip: s.ip.clone(),
            strokes,
        });
    }
    let events = protocol(state, id).await?;
    let proof = Proof {
        request_id: r.id.clone(),
        title: r.title.clone(),
        sender: r.sender_name.clone(),
        sha256: r.sha256.clone(),
        pages: r.pages,
        json: json!({"request": r.id, "title": r.title, "sender": r.sender_name, "created_at": r.created_at, "sha256": r.sha256, "signers": raw, "events": events}).to_string(),
        signers: infos,
        events,
    };
    let seal = signpdf::seal(state).await?;
    let mut marker = vec![0u8; signpdf::MARKER_BYTES];
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut marker);
    let extra = [marker.clone(), serde_json::to_vec(&proof).map_err(anyhow::Error::from)?].concat();
    let open = crate::process::pdf_helper("sheet", &original, &extra).await.map_err(|e| ApiError::Internal(anyhow::anyhow!("{e}")))?;
    let pdf = tokio::task::spawn_blocking(move || signpdf::seal_bytes(open, &marker, &seal)).await.map_err(anyhow::Error::from)??;

    // Als Dokument ablegen (Text vom Original übernehmen – das versiegelte PDF bleibt unangetastet)
    let source: Option<(String, Option<String>, Option<String>)> = match &r.document_id {
        Some(d) => sqlx::query_as("SELECT content, correspondent_id, doc_type_id FROM documents WHERE id = ? AND space_id = ?").bind(d).bind(&r.space_id).fetch_optional(&state.db).await?,
        None => None,
    };
    let (mut content, correspondent_id, doc_type_id) = source.unwrap_or_default();
    if content.is_empty() {
        content = sqlx::query_scalar("SELECT content FROM sign_requests WHERE id = ?").bind(id).fetch_one(&state.db).await?;
    }
    let title = format!("{} – unterschrieben", r.title.chars().take(180).collect::<String>());
    let notes = format!("Digital unterschrieben von {}", people.iter().map(|s| s.signed_name.as_str()).collect::<Vec<_>>().join(", "));
    let meta = NewDoc { title: Some(title.clone()), content: Some(content), correspondent_id, doc_type_id, notes, source: "signed", doc_date: Some(crate::contracts::today().to_string()), ..Default::default() };
    let file_name = format!("{}.pdf", crate::export::safe_name(&title, "Vertrag"));
    let doc = match ingest(state, &r.space_id, r.created_by.as_deref(), &file_name, pdf.clone(), meta).await? {
        Ingested::Created(d) | Ingested::Duplicate(d) => d,
    };
    let mut tx = state.db.begin().await?;
    sqlx::query("INSERT OR REPLACE INTO sign_files (request_id, kind, data) VALUES (?, 'signed', ?)").bind(id).bind(&pdf).execute(&mut *tx).await?;
    sqlx::query("UPDATE sign_requests SET status = 'done', finished_at = ?, signed_sha256 = ?, result_document_id = ? WHERE id = ?").bind(now()).bind(sha256_hex(&pdf)).bind(&doc).bind(id).execute(&mut *tx).await?;
    // Verträge, an denen das Original hängt, bekommen auch die unterschriebene Fassung
    if let Some(d) = &r.document_id {
        sqlx::query("INSERT OR IGNORE INTO contract_documents (contract_id, document_id) SELECT x.contract_id, ? FROM contract_documents x JOIN contracts c ON c.id = x.contract_id WHERE x.document_id = ? AND c.space_id = ?").bind(&doc).bind(d).bind(&r.space_id).execute(&mut *tx).await?;
    }
    index(&mut tx, id).await?;
    tx.commit().await?;
    event(state, id, None, "completed", "", &sha256_hex(&pdf)).await?;
    crate::audit::log(&state.db, None, Some(&r.space_id), "sign.done", id, &r.title).await;

    // Jeder Beteiligte bekommt sein Exemplar
    if crate::mail::configured(state).await {
        for s in people.iter().filter(|s| !s.email.is_empty()) {
            let body = format!("Guten Tag {},\n\nalle haben „{}“ unterschrieben. Anbei dein Exemplar mit allen Unterschriften und dem Ablaufprotokoll.\n\nBitte bewahre die Datei auf. Sie ist digital versiegelt: Nachträgliche Änderungen lassen sich erkennen.", s.name, r.title);
            if let Err(e) = crate::mail::send_with_attachment(state, &s.email, &format!("Unterschrieben: {}", r.title), body, &file_name, "application/pdf", pdf.clone()).await {
                tracing::warn!("Exemplar an {}: {e:#}", s.email);
            }
        }
    }
    notify_sender(state, &r, &format!("Unterschrieben: {}", r.title), &format!("Alle haben „{}“ unterschrieben. Das fertige Dokument liegt in NexoraVault.", r.title)).await;
    Ok(())
}

/// Hintergrund: Liegengebliebenes fertigstellen (z. B. nach einem Neustart), Altes aufräumen.
pub async fn run(state: AppState) {
    loop {
        let open: Vec<String> = sqlx::query_scalar("SELECT id FROM sign_requests r WHERE status = 'finishing' OR (status = 'open' AND NOT EXISTS (SELECT 1 FROM sign_signers WHERE request_id = r.id AND status <> 'signed'))")
            .fetch_all(&state.db)
            .await
            .unwrap_or_default();
        for id in open {
            finish(&state, &id).await;
        }
        let _ = sqlx::query("DELETE FROM sign_sessions WHERE expires_at < ?").bind(now()).execute(&state.db).await;
        // Nicht zustande gekommene Vorgänge samt personenbezogener Daten nach 90 Tagen löschen
        let old = ago(chrono::Duration::days(90));
        let _ = sqlx::query("DELETE FROM sign_requests WHERE (status IN ('declined', 'cancelled') AND finished_at < ?) OR (status = 'open' AND expires_at < ?)").bind(&old).bind(&old).execute(&state.db).await;
        tokio::time::sleep(std::time::Duration::from_secs(600)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strokes_and_masks() {
        assert!(check_strokes(&vec![vec![(0, 0), (300, 100)]]).is_ok());
        assert!(check_strokes(&vec![vec![(5, 5)]]).is_err());
        assert!(check_strokes(&vec![vec![(0, 0), (2000, 0)]]).is_err());
        assert!(check_strokes(&vec![vec![], vec![(0, 0), (300, 100)]]).is_err());
        assert_eq!(masked("max@example.org"), "m•••@example.org");
        assert!(valid_email("max@example.org") && !valid_email("max@example.org\r\nBcc: x@y.z") && !valid_email("max"));
    }
}
