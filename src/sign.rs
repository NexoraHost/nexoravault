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
//! - Verliert jemand das Bearbeitungsrecht, gelten die Zugangscodes nicht mehr (Trigger in
//!   Migration 0029); die übrigen Bearbeiter bekommen neue zum Weitergeben ([`renew_codes`]).
//! - Mit der letzten Unterschrift steht der Vorgang auf „finishing“ und lässt sich nicht mehr
//!   zurückziehen. Exemplare per E-Mail werden bei Fehlern erneut versucht ([`deliver_copies`]).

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

pub mod limit;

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

/// So viel Text eines Vertrags wird für die Suche gespeichert (Zeichen; gut 200 volle Seiten)
pub const MAX_INDEX: usize = 600_000;
/// Falsche Codes und neue Zugangscodes je Empfänger und Tag
const WRONG_PER_DAY: i64 = 20;
const RENEW_PER_DAY: i64 = 20;
/// Wartezeiten (Minuten) nach einem fehlgeschlagenen Exemplar-Versand; nach knapp 4 Tagen ist Schluss
const COPY_RETRY: [i64; 8] = [10, 30, 60, 180, 360, 720, 1440, 1440];

/// So lange schützt ein fertig unterschriebener Vertrag, dessen Exemplare noch nicht verschickt sind,
/// seinen Bereich höchstens vor dem Löschen (danach hat jeder Versand aufgegeben, siehe COPY_RETRY)
const KEEP_DAYS: i64 = 7;

/// Bedingung zu sign_requests: Es fehlt noch mindestens eine Unterschrift
const UNSIGNED: &str = "EXISTS (SELECT 1 FROM sign_signers x WHERE x.request_id = sign_requests.id AND x.status <> 'signed')";

/// Längste Sucheingabe (Zeichen)
const MAX_QUERY: usize = 120;

const RENEWED: &str = "Zur Sicherheit wurde ein neuer Zugangscode vergeben. Bitte frag den Absender danach.";

const GONE: &str = "Diesen Link gibt es nicht (mehr). Bitte frag beim Absender nach.";

/// Eingaben einzeilig machen (keine Zeilenumbrüche in Protokoll, E-Mails und Betreff)
pub fn one_line(s: &str) -> String {
    s.chars().map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Die ersten `n` Zeichen
pub fn cut(s: &str, n: usize) -> &str {
    s.char_indices().nth(n).map_or(s, |(i, _)| &s[..i])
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
        // Nur im Bereich, aus dem gelöscht wurde, und nur, solange noch jemand unterschreiben muss
        let ids: Vec<String> = sqlx::query_scalar(&format!(
            "UPDATE sign_requests SET status = 'cancelled', finished_at = ?1 WHERE document_id = ?2 AND status = 'open' AND {UNSIGNED}
             AND space_id = (SELECT CASE WHEN d.space_id = 'trash' THEN d.trashed_from ELSE d.space_id END FROM documents d WHERE d.id = ?2) RETURNING id"
        ))
        .bind(now())
        .bind(d)
        .fetch_all(&state.db)
        .await
        .unwrap_or_else(|e| {
            tracing::warn!("Offene Vorgänge zu {d} beenden: {e}");
            Vec::new()
        });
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
    let ids: Vec<String> = sqlx::query_scalar("UPDATE sign_requests SET content = ?1 WHERE document_id = ?2 AND content = '' AND space_id = (SELECT space_id FROM documents WHERE id = ?2) RETURNING id").bind(cut(text, MAX_INDEX)).bind(document).fetch_all(&mut *c).await?;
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

/// Obergrenzen für E-Mails des Moduls: je Absender in der Stunde und am Tag, je Adresse am Tag von
/// einem Absender und insgesamt
struct Quota {
    kind: &'static str,
    hour: i64,
    day: i64,
    address: i64,
    address_all: i64,
}
const INVITES: Quota = Quota { kind: "invite", hour: 20, day: 60, address: 60, address_all: 200 };
const CODES: Quota = Quota { kind: "code", hour: 100, day: 300, address: 24, address_all: 60 };
/// Fertiges Dokument auf Knopfdruck noch einmal schicken
const COPIES: Quota = Quota { kind: "copy", hour: 30, day: 100, address: 10, address_all: 40 };
const NOTICES: Quota = Quota { kind: "notice", hour: 40, day: 120, address: 120, address_all: 240 };

/// Plätze für diese E-Mails belegen – vor dem Versand und in einem Schritt, damit gleichzeitige
/// Anfragen die Grenze nicht umgehen. `None` = Grenze erreicht.
async fn reserve(state: &AppState, q: &Quota, who: &str, addresses: &[&str]) -> ApiResult<Option<Vec<i64>>> {
    let _write = state.write_lock.lock().await;
    let mut tx = state.db.begin().await?;
    let mut ids = Vec::with_capacity(addresses.len());
    // Erst eintragen, dann zählen: Das Eintragen sperrt die Datenbank für andere Schreiber
    for a in addresses {
        let hash = sha256_hex(a.trim().to_lowercase().as_bytes());
        ids.push(sqlx::query_scalar::<_, i64>("INSERT INTO sign_mails (at, who, kind, address) VALUES (?, ?, ?, ?) RETURNING id").bind(now()).bind(who).bind(q.kind).bind(&hash).fetch_one(&mut *tx).await?);
        let day = ago(chrono::Duration::days(1));
        let (all, own): (i64, i64) = sqlx::query_as("SELECT COUNT(*), COALESCE(SUM(who = ?), 0) FROM sign_mails WHERE address = ? AND kind = ? AND at > ?").bind(who).bind(&hash).bind(q.kind).bind(&day).fetch_one(&mut *tx).await?;
        if own > q.address || all > q.address_all {
            return Ok(None);
        }
    }
    for (since, max) in [(chrono::Duration::hours(1), q.hour), (chrono::Duration::days(1), q.day)] {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sign_mails WHERE who = ? AND kind = ? AND at > ?").bind(who).bind(q.kind).bind(ago(since)).fetch_one(&mut *tx).await?;
        if n > max {
            return Ok(None);
        }
    }
    tx.commit().await?;
    Ok(Some(ids))
}

/// Doch nicht verschickt: Platz wieder freigeben.
async fn release(state: &AppState, id: Option<i64>) {
    if let Some(id) = id {
        let _ = sqlx::query("DELETE FROM sign_mails WHERE id = ?").bind(id).execute(&state.db).await;
    }
}

async fn reserve_invites(state: &AppState, user: &str, addresses: &[&str]) -> ApiResult<Vec<i64>> {
    reserve(state, &INVITES, user, addresses).await?.ok_or_else(|| bad("Du hast gerade sehr viele Verträge verschickt – bitte später noch einmal versuchen"))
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
    // Jede Anfrage hält das ganze PDF im Speicher
    let _slot = limit::gate(format!("create:{}", user.id), 2).await?;
    let sender = sender_name(&user);
    // Erst der Platz, dann die Datei: Wartende Anfragen halten kein PDF im Speicher
    let slot = crate::process::pdf_slot(&user.id).await.map_err(bad)?;
    let (space, title, data, content) = match (&b.document_id, &b.template_id) {
        (Some(d), _) => {
            // Das Warten kann dauern: Darf man hier immer noch bearbeiten?
            let (space, _) = crate::documents::access(&state, &user, d, Role::Editor).await?;
            let (title, mime, content): (String, String, String) =
                sqlx::query_as("SELECT title, mime, content FROM documents WHERE id = ? AND space_id = ?").bind(d).bind(&space).fetch_optional(&state.db).await?.ok_or(ApiError::NotFound)?;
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
    let out = crate::process::pdf_helper_in(&slot, "prepare", &data, &[]).await.map_err(bad)?;
    drop(slot);
    let (n, data) = out.split_first_chunk::<4>().ok_or_else(|| ApiError::Internal(anyhow::anyhow!("leeres Ergebnis")))?;
    let (pages, data) = (u32::from_le_bytes(*n), data.to_vec());
    if data.len() > MAX_PDF + MAX_PDF / 4 {
        return Err(bad("Das PDF ist zu groß (höchstens 20 MB)"));
    }
    let sha = sha256_hex(&data);
    let title = one_line(&title);
    let addresses: Vec<&str> = b.signers.iter().map(|s| s.email.trim()).filter(|e| mail && !e.is_empty()).collect();
    let mut places = reserve_invites(&state, &user.id, &addresses).await?.into_iter();

    let id = new_id();
    let mut ids = Vec::new();
    {
        let _write = state.write_lock.lock().await;
        let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(d) = &b.document_id {
            let now_in: Option<String> = sqlx::query_scalar("SELECT space_id FROM documents WHERE id = ?").bind(d).fetch_optional(&mut *tx).await?;
            if now_in.as_ref() != Some(&space) {
                return Err(bad("Das Dokument wurde gerade verschoben oder gelöscht. Bitte öffne es neu und versuche es noch einmal."));
            }
        }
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
            .bind(cut(&content, MAX_INDEX))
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
            let place = if mail && !s.email.trim().is_empty() { places.next() } else { None };
            ids.push((sid, place));
        }
        index(&mut tx, &id).await?;
        tx.commit().await?;
    }
    event(&state, &id, None, "created", "", &format!("von {sender}, Fingerabdruck {sha}")).await?;
    crate::audit::log(&state.db, Some(&user.id), Some(&space), "sign.create", &id, &title).await;
    // Eigene Aufgabe: Schließt jemand gerade jetzt die Seite, gehen trotzdem alle Einladungen raus
    let problems = tokio::spawn(async move {
        let mut problems = Vec::new();
        for (sid, place) in ids {
            if let Err(e) = invite(&state, &user.id, &sid).await {
                release(&state, place).await;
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
    code_renewed: bool,
}
const SIGNER: &str = "id, request_id, name, email, verify, access_code, token_enc, status, code_sent_at, code_day, code_count, fails, viewed_at, signed_at, signed_name, strokes, ip, decline_reason, code_renewed";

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
    renew_codes(&state).await?;
    // Sehr lange Suchbegriffe kosten viel Rechenzeit; der Anfang genügt, um den Vertrag zu finden
    let search = q.q.as_deref().map(|s| crate::documents::parse_search(cut(s.trim(), MAX_QUERY))).unwrap_or_default();
    // Suchen belegen höchstens zwei der wenigen Datenbankverbindungen, je Nutzer eine
    let _slots = if search.tri.is_some() || search.word.is_some() { Some((limit::gate(format!("search:{}", user.id), 1).await?, limit::gate("search", 2).await?)) } else { None };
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
        if !search.terms.is_empty() {
            let text: String = sqlx::query_scalar("SELECT substr(content, 1, ?) FROM sign_requests WHERE id = ?").bind(MAX_INDEX as i64).bind(&id).fetch_optional(&state.db).await?.unwrap_or_default();
            if let Some(s) = passage(&text, &search.terms) {
                v["snippet"] = json!(crate::documents::snippet(s, &search.terms));
            }
        }
        items.push(v);
    }
    let open: i64 = count("open").build_query_scalar().fetch_one(&state.db).await?;
    let done: i64 = count("done").build_query_scalar().fetch_one(&state.db).await?;
    let other: i64 = count("other").build_query_scalar().fetch_one(&state.db).await?;
    Ok(Json(json!({"total": total, "page": page, "per_page": per_page, "items": items, "counts": {"open": open, "done": done, "other": other}})))
}

/// Umgebung der ersten Fundstelle (70 Zeichen davor, 220 insgesamt)
fn passage<'a>(text: &'a str, terms: &[String]) -> Option<&'a str> {
    let low = text.to_ascii_lowercase();
    let at = terms.iter().find_map(|t| low.find(&t.to_ascii_lowercase()))?;
    let start = text[..at].char_indices().rev().nth(69).map_or(0, |(i, _)| i);
    Some(cut(&text[start..], 220))
}

async fn view(state: &AppState, r: Request) -> ApiResult<Value> {
    let (open, reachable) = (r.state() == "open", usable(&r).is_ok());
    // Wann ging das fertige Dokument zuletzt an wen?
    let copies: BTreeMap<String, String> = sqlx::query_as::<_, (String, String)>("SELECT signer_id, MAX(at) FROM sign_events WHERE request_id = ? AND kind = 'copy_sent' AND signer_id IS NOT NULL GROUP BY signer_id").bind(&r.id).fetch_all(&state.db).await?.into_iter().collect();
    let people: Vec<Value> = signers(state, &r.id)
        .await?
        .into_iter()
        .map(|s| {
            // Neu vergebener Code: Auch wer schon unterschrieben hat, braucht ihn für sein Exemplar
            let show = (open && s.status == "open") || (s.code_renewed && s.status != "declined" && reachable);
            json!({
                "id": s.id, "name": s.name, "email": s.email, "verify": s.verify, "status": s.status, "viewed_at": s.viewed_at, "signed_at": s.signed_at,
                "signed_name": s.signed_name, "decline_reason": s.decline_reason,
                "code_renewed": s.code_renewed, "copy_sent_at": copies.get(&s.id),
                "locked": s.verify == "code" && s.fails >= ACCESS_TRIES,
                "token": if show { state.vault.decrypt_str(&s.token_enc).ok() } else { None },
                "access_code": if show && !s.access_code.is_empty() { state.vault.decrypt_str(&s.access_code).ok() } else { None },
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
    renew_codes(&state).await?;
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
    let open = r.state() == "open" && s.status == "open";
    // Wer schon unterschrieben hat, dessen Code aber neu vergeben wurde: nur neuer Code, keine Einladung
    if !open && !(s.code_renewed && s.status != "declined" && usable(&r).is_ok()) {
        return Err(bad("Dieser Vorgang ist schon abgeschlossen"));
    }
    let mail = open && !s.email.is_empty() && crate::mail::configured(&state).await;
    let place = if mail { reserve_invites(&state, &user.id, &[&s.email]).await?.pop() } else { None };
    if s.verify == "code" {
        if !event_max(&state, &r.id, &s.id, "new_access_code", "", RENEW_PER_DAY).await? {
            release(&state, place).await;
            return Err(bad("Für diese Person wurden heute schon sehr viele Codes vergeben. Bitte versuche es morgen wieder."));
        }
        sqlx::query("UPDATE sign_signers SET access_code = ?, fails = 0 WHERE id = ?").bind(state.vault.encrypt_str(&access_code())?).bind(&s.id).execute(&state.db).await?;
        // Wer mit dem alten Code hineinkam, ist damit draußen
        sqlx::query("DELETE FROM sign_sessions WHERE signer_id = ?").bind(&s.id).execute(&state.db).await?;
    }
    if mail {
        if let Err(e) = invite(&state, &user.id, &s.id).await {
            release(&state, place).await;
            return Err(bad(e));
        }
    }
    Ok(Json(json!({"ok": true})))
}

/// Fertig unterschriebenes Dokument (noch einmal) an eine der Personen schicken – nur an die Adresse,
/// die beim Verschicken eingetragen wurde.
pub async fn resend_copy(State(state): State<AppState>, user: CurrentUser, Path((id, signer_id)): Path<(String, String)>) -> ApiResult<Json<Value>> {
    require_on(&state).await?;
    let r = mine(&state, &user, &id, Role::Editor).await?;
    let s = signer(&state, &signer_id).await?;
    if s.request_id != r.id {
        return Err(ApiError::NotFound);
    }
    if r.status != "done" {
        return Err(bad("Das geht erst, wenn alle unterschrieben haben"));
    }
    if s.email.is_empty() {
        return Err(bad(format!("Für {} ist keine E-Mail-Adresse eingetragen. Lade das PDF herunter und schick es selbst.", s.name)));
    }
    if !crate::mail::configured(&state).await {
        return Err(bad("Es ist noch kein E-Mail-Versand eingerichtet (Einstellungen → E-Mail-Versand). Lade das PDF bis dahin herunter und schick es selbst."));
    }
    // Jeder Versand hält das ganze PDF im Speicher
    let _slot = limit::gate(format!("copy:{}", user.id), 1).await?;
    let place = reserve(&state, &COPIES, &user.id, &[&s.email]).await?.ok_or_else(|| bad("Dieses Dokument wurde gerade schon sehr oft verschickt – bitte später noch einmal versuchen"))?.pop();
    let sent = match file_data(&state, &r.id, "signed").await {
        Ok(pdf) => send_copy(&state, &r, &s, pdf).await.map_err(|e| bad(format!("Die E-Mail an {} ging nicht raus: {}", s.email, crate::mail::smtp_plain(&e)))),
        Err(e) => Err(e),
    };
    if let Err(e) = sent {
        release(&state, place).await;
        return Err(e);
    }
    // Ein noch ausstehender automatischer Versand hat sich damit erledigt
    sqlx::query("UPDATE sign_signers SET copy_due = '' WHERE id = ?").bind(&s.id).execute(&state.db).await?;
    event(&state, &r.id, Some(&s.id), "copy_sent", "", &s.email).await?;
    crate::audit::log(&state.db, Some(&user.id), Some(&r.space_id), "sign.copy", &r.id, &s.email).await;
    Ok(Json(json!({"ok": true})))
}

/// Leere Zugangscodes neu vergeben. Geleert werden sie (Migration 0029), sobald jemand, der sie
/// gesehen haben kann, nicht mehr bearbeiten darf. Die übrigen Bearbeiter erfahren davon per E-Mail.
async fn renew_codes(state: &AppState) -> ApiResult<()> {
    if !on(state).await {
        return Ok(());
    }
    let empty: Vec<String> = sqlx::query_scalar("SELECT id FROM sign_signers WHERE verify = 'code' AND access_code = '' LIMIT 1000").fetch_all(&state.db).await?;
    let mut news: BTreeMap<(Option<String>, String), Vec<String>> = BTreeMap::new();
    for id in empty {
        let n = sqlx::query("UPDATE sign_signers SET access_code = ? WHERE id = ? AND access_code = ''").bind(state.vault.encrypt_str(&access_code())?).bind(&id).execute(&state.db).await?.rows_affected();
        if n == 0 {
            continue;
        }
        let s = signer(state, &id).await?;
        let r = request(state, &s.request_id).await?;
        event(state, &r.id, Some(&s.id), "new_access_code", "", "Zugriff auf den Bereich geändert").await?;
        // Wer schon unterschrieben hat und sein Exemplar per E-Mail bekommt, braucht keinen neuen Code
        let failed: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sign_events WHERE request_id = ? AND signer_id = ? AND kind = 'copy_failed')").bind(&r.id).bind(&s.id).fetch_one(&state.db).await?;
        if usable(&r).is_ok() && (s.status == "open" || s.email.is_empty() || failed) {
            news.entry((r.created_by.clone(), r.space_id.clone())).or_default().push(format!("• {} – „{}“", s.name, r.title));
        }
    }
    if !news.is_empty() {
        let st = state.clone();
        tokio::spawn(async move {
            for ((user, space), lines) in news {
                let more = if lines.len() > 50 { format!("\n… und {} weitere", lines.len() - 50) } else { String::new() };
                let text = format!(
                    "Jemand darf in einem Bereich, aus dem Verträge zum Unterschreiben verschickt wurden, nicht mehr bearbeiten. Zur Sicherheit gelten die bisherigen Zugangscodes nicht mehr. Der Link bleibt gleich.\n\nBitte teile diesen Personen ihren neuen Zugangscode mit – du findest ihn beim jeweiligen Vertrag:\n{}{more}",
                    lines.iter().take(50).cloned().collect::<Vec<_>>().join("\n")
                );
                notify_sender(&st, user.as_deref(), &space, "Neue Zugangscodes weitergeben", &text).await;
            }
        });
    }
    Ok(())
}

/// Zurückziehen: Links sind sofort tot.
pub async fn cancel(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let r = mine(&state, &user, &id, Role::Editor).await?;
    let n = sqlx::query(&format!("UPDATE sign_requests SET status = 'cancelled', finished_at = ? WHERE id = ? AND status = 'open' AND {UNSIGNED}")).bind(now()).bind(&id).execute(&state.db).await?.rows_affected();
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
    let waiting: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sign_signers WHERE request_id = ?1 AND copy_due <> '') AND COALESCE((SELECT finished_at FROM sign_requests WHERE id = ?1), '') > ?2")
        .bind(&id)
        .bind(ago(chrono::Duration::days(KEEP_DAYS)))
        .fetch_one(&state.db)
        .await?;
    if waiting && crate::mail::configured(&state).await {
        return Err(bad("Die fertigen Exemplare werden gerade noch per E-Mail verschickt. Bitte versuche es später noch einmal."));
    }
    sqlx::query("DELETE FROM sign_requests WHERE id = ?").bind(&id).execute(&state.db).await?;
    crate::audit::log(&state.db, Some(&user.id), Some(&r.space_id), "sign.delete", &id, &r.title).await;
    Ok(Json(json!({"ok": true})))
}

/// Darf dieser Bereich gelöscht werden? Nicht, solange ein von allen unterschriebener Vertrag darin
/// noch versiegelt oder an die Beteiligten verschickt wird – sonst bekäme niemand ein Exemplar.
pub async fn check_space_delete(c: &mut sqlx::SqliteConnection, space: &str) -> ApiResult<()> {
    let title: Option<String> = sqlx::query_scalar(&format!(
        "SELECT title FROM sign_requests WHERE space_id = ?1 AND (
             (status IN ('open', 'finishing') AND NOT {UNSIGNED} AND (SELECT MAX(signed_at) FROM sign_signers x WHERE x.request_id = sign_requests.id) > ?2)
             OR (status = 'done' AND finished_at > ?2 AND COALESCE((SELECT json_extract(value, '$.host') FROM settings WHERE key = 'smtp'), '') <> '' AND EXISTS (SELECT 1 FROM sign_signers x WHERE x.request_id = sign_requests.id AND x.copy_due <> ''))
         ) ORDER BY created_at LIMIT 1"
    ))
    .bind(space)
    .bind(ago(chrono::Duration::days(KEEP_DAYS)))
    .fetch_optional(c)
    .await?;
    match title {
        None => Ok(()),
        Some(t) => Err(bad(format!(
            "Der Vertrag „{}“ ist fertig unterschrieben, aber noch nicht bei allen Beteiligten angekommen. Bitte versuche das Löschen später noch einmal. Klappt der Versand nicht, geht es spätestens {KEEP_DAYS} Tage nach der letzten Unterschrift.",
            cut(&t, 100)
        ))),
    }
}

async fn file_data(state: &AppState, id: &str, kind: &str) -> ApiResult<Vec<u8>> {
    sqlx::query_scalar("SELECT data FROM sign_files WHERE request_id = ? AND kind = ?").bind(id).bind(kind).fetch_optional(&state.db).await?.ok_or(ApiError::NotFound)
}

/// `reader`: wer abruft (Nutzer oder Empfänger) – der Speicher zählt für den Absender
async fn pdf_response(state: &AppState, r: &Request, kind: &str, download: bool, reader: &str) -> ApiResult<Response> {
    let size: i64 = sqlx::query_scalar("SELECT length(data) FROM sign_files WHERE request_id = ? AND kind = ?").bind(&r.id).bind(kind).fetch_optional(&state.db).await?.ok_or(ApiError::NotFound)?;
    let body = limit::shared(format!("{}:{kind}", r.id), r.created_by.as_deref().unwrap_or(&r.space_id), reader, size as usize, file_data(state, &r.id, kind)).await?;
    let name = format!("{}{}.pdf", crate::export::safe_name(&r.title, "Vertrag"), if kind == "signed" { " – unterschrieben" } else { "" });
    let mut res = Response::new(body);
    let h = res.headers_mut();
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(size));
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/pdf"));
    h.insert(header::CONTENT_DISPOSITION, HeaderValue::from_str(&crate::documents::disposition(if download { "attachment" } else { "inline" }, &name)).unwrap_or(HeaderValue::from_static("attachment")));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    h.insert("content-security-policy", HeaderValue::from_static("default-src 'none'; img-src 'self' data:; style-src 'unsafe-inline'; object-src 'self'"));
    Ok(res)
}

pub async fn signed_file(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Response> {
    let r = mine(&state, &user, &id, Role::Editor).await?;
    pdf_response(&state, &r, "signed", true, &user.id).await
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
    // Auch über alle Vorgänge hinweg begrenzt – der Absender kennt die Links und könnte sonst eine
    // fremde Adresse mit Codes überschütten
    let place = reserve(&state, &CODES, r.created_by.as_deref().unwrap_or(&r.space_id), &[&s.email]).await?.ok_or_else(|| bad("Für heute wurden zu viele Codes angefordert. Bitte versuche es später wieder oder melde dich beim Absender."))?.pop();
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
        release(&state, place).await;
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
    // Zugangscode (verschlüsselt), mit dem sich der Empfänger ausweist; bei E-Mail-Codes leer
    let mut access = String::new();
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
            event_max(&state, &r.id, &s.id, "code_wrong", &ip, WRONG_PER_DAY).await?;
            return Err(bad("Der Code stimmt nicht."));
        }
        // Nur einmal gültig
        if sqlx::query("UPDATE sign_signers SET code_hash = '', fails = 0 WHERE id = ? AND code_hash = ?").bind(&s.id).bind(&hash).execute(&state.db).await?.rows_affected() == 0 {
            return Err(bad("Der Code wurde schon benutzt. Bitte fordere einen neuen an."));
        }
    } else {
        let enc: Option<String> = sqlx::query_scalar("UPDATE sign_signers SET fails = fails + 1 WHERE id = ? AND fails < ? RETURNING access_code").bind(&s.id).bind(ACCESS_TRIES).fetch_optional(&state.db).await?;
        if enc.as_deref() == Some("") {
            return Err(bad(RENEWED));
        }
        let enc = enc.ok_or_else(|| bad("Zu oft falsch eingegeben – der Zugang ist gesperrt. Bitte den Absender um einen neuen Zugangscode."))?;
        if !same(&state.vault.decrypt_str(&enc)?, &given) {
            event_max(&state, &r.id, &s.id, "code_wrong", &ip, WRONG_PER_DAY).await?;
            return Err(bad(if s.code_renewed { "Der Zugangscode stimmt nicht. Der Absender hat inzwischen einen neuen – bitte frag ihn danach." } else { "Der Zugangscode stimmt nicht." }));
        }
        access = enc;
    }
    // Begrenzt, damit niemand das Ablaufprotokoll fluten kann (Zählen und Eintragen in einem Schritt).
    // Erst danach die Fehlversuche löschen, sonst ließe sich die Sperre immer wieder aufheben.
    let ok = event_max(&state, &r.id, &s.id, "verified", &ip, 20).await?;
    if s.verify == "code" {
        let sql = if ok { "UPDATE sign_signers SET fails = 0, code_renewed = 0 WHERE id = ? AND access_code = ?" } else { "UPDATE sign_signers SET fails = max(0, fails - 1) WHERE id = ? AND access_code = ?" };
        sqlx::query(sql).bind(&s.id).bind(&access).execute(&state.db).await?;
    }
    if !ok {
        return Err(bad("Heute wurde dieser Zugang schon sehr oft geöffnet. Bitte versuche es morgen wieder."));
    }
    let token = random_token(32);
    // Je Empfänger gilt nur die jüngste Bestätigung
    sqlx::query("DELETE FROM sign_sessions WHERE signer_id = ?").bind(&s.id).execute(&state.db).await?;
    // Nur, wenn der Zugangscode nicht genau jetzt erneuert wurde
    let n = sqlx::query("INSERT INTO sign_sessions (id, signer_id, expires_at) SELECT ?, id, ? FROM sign_signers WHERE id = ? AND access_code = ?")
        .bind(sha256_hex(token.as_bytes()))
        .bind(stamp(chrono::Utc::now() + chrono::Duration::minutes(SESSION_MINUTES)))
        .bind(&s.id)
        .bind(&access)
        .execute(&state.db)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(bad(RENEWED));
    }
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
        return pdf_response(&state, &r, "signed", true, &s.id).await;
    }
    let n = sqlx::query("UPDATE sign_signers SET viewed_at = ? WHERE id = ? AND viewed_at IS NULL").bind(now()).bind(&s.id).execute(&state.db).await?.rows_affected();
    if n == 1 {
        event(&state, &r.id, Some(&s.id), "viewed", &client_ip(&state, &addr, &headers), "").await?;
    }
    pdf_response(&state, &r, "original", false, &s.id).await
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
        // Letzte Unterschrift: Ab jetzt kann niemand mehr zurückziehen
        sqlx::query(&format!("UPDATE sign_requests SET status = 'finishing' WHERE id = ? AND status = 'open' AND NOT {UNSIGNED}")).bind(&r.id).execute(&mut *tx).await?;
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
    let reason = quotable(&b.reason);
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
        let why = if reason.is_empty() { String::new() } else { format!("\n\nBegründung von {} (eigener Text dieser Person, nicht von NexoraVault):\n„{reason}“", s.name) };
        notify_sender(&st, r.created_by.as_deref(), &r.space_id, &format!("{} hat abgelehnt", s.name), &format!("{} hat die Unterschrift unter „{}“ abgelehnt.{why}", s.name, r.title)).await;
    });
    Ok(Json(json!({"ok": true})))
}

/// Fremder Text für eine E-Mail: einzeilig, ohne unsichtbare Zeichen und ohne eigene
/// Anführungszeichen – so ist immer klar, wo er aufhört.
fn quotable(s: &str) -> String {
    let s: String = s.chars().filter(|c| !matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')).map(|c| if matches!(c, '„' | '“' | '”' | '"') { '\'' } else { c }).collect();
    cut(&one_line(&s), 500).trim().to_string()
}

/// Nachricht zu einem Vorgang: an den Absender, solange er dort noch bearbeiten darf, sonst an die
/// Besitzer des Bereichs. Begrenzt, denn die Adresse im Konto ist nicht bestätigt.
async fn notify_sender(state: &AppState, created_by: Option<&str>, space: &str, subject: &str, text: &str) {
    if !crate::mail::configured(state).await {
        return;
    }
    let sender: Option<String> = sqlx::query_scalar("SELECT u.email FROM users u JOIN space_members m ON m.user_id = u.id WHERE u.id = ? AND m.space_id = ? AND m.role IN ('owner', 'editor') AND u.disabled = 0")
        .bind(created_by)
        .bind(space)
        .fetch_optional(&state.db)
        .await
        .unwrap_or_default();
    let to = match sender {
        Some(e) => vec![e],
        None => sqlx::query_scalar("SELECT u.email FROM users u JOIN space_members m ON m.user_id = u.id WHERE m.space_id = ? AND m.role = 'owner' AND u.disabled = 0 AND u.notify_email = 1 LIMIT 5")
            .bind(space)
            .fetch_all(&state.db)
            .await
            .unwrap_or_default(),
    };
    for email in to.iter().filter(|e| !e.is_empty()) {
        match reserve(state, &NOTICES, created_by.unwrap_or(space), &[email]).await {
            Ok(Some(_)) => {}
            Ok(None) => {
                tracing::warn!("Nachricht an Absender ausgelassen: Höchstzahl erreicht");
                return;
            }
            Err(e) => {
                tracing::warn!("Nachricht an Absender: {e}");
                return;
            }
        }
        if let Err(e) = crate::mail::send(state, email, subject, format!("{text}\n\n{}/contracts/signatures\n\n– NexoraVault", state.cfg.public_url)).await {
            tracing::warn!("Nachricht an Absender: {e:#}");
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
        "copy_sent" => "Exemplar per E-Mail verschickt",
        "copy_failed" => "Exemplar konnte nicht zugestellt werden",
        "downloaded" => "Fertiges Dokument heruntergeladen",
        _ => "Ereignis",
    }
}

async fn protocol(state: &AppState, id: &str) -> ApiResult<Vec<String>> {
    // Alles Wesentliche steht immer im Protokoll. Nur Nebensächliches (Codes, Öffnen) ist gedeckelt –
    // je Person und Art, damit niemand die Einträge anderer verdrängt –, und dann steht dabei, wie
    // viel fehlt. Die Bestätigung, mit der jemand unterschrieben hat, ist immer dabei.
    const MINOR: &str = "('code_sent', 'code_wrong', 'verified', 'downloaded')";
    let rows: Vec<(String, String, String, String, Option<String>)> = sqlx::query_as(&format!(
        "SELECT e.at, e.kind, e.ip, e.detail, s.name FROM (
             SELECT *, ROW_NUMBER() OVER (PARTITION BY signer_id, kind ORDER BY id) AS n FROM sign_events WHERE request_id = ?1
         ) e LEFT JOIN sign_signers s ON s.id = e.signer_id
         WHERE e.kind NOT IN {MINOR} OR e.n <= 50 OR e.id IN (
             SELECT MAX(v.id) FROM sign_events v JOIN sign_events g ON g.request_id = ?1 AND g.kind = 'signed' AND g.signer_id = v.signer_id AND v.id < g.id
             WHERE v.request_id = ?1 AND v.kind = 'verified' GROUP BY v.signer_id)
         ORDER BY e.id"
    ))
    .bind(id)
    .fetch_all(&state.db)
    .await?;
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sign_events WHERE request_id = ?").bind(id).fetch_one(&state.db).await?;
    let omitted = total - rows.len() as i64;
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
    let done = {
        let _guard = ONE.lock().await;
        finish_inner(state, id).await
    };
    // E-Mails erst nach der Sperre: Ein langsamer Mailserver hält keine anderen Verträge auf
    deliver_copies(state, Some(id)).await;
    match done {
        Ok(Some(r)) => notify_sender(state, r.created_by.as_deref(), &r.space_id, &format!("Unterschrieben: {}", r.title), &format!("Alle haben „{}“ unterschrieben. Das fertige Dokument liegt in NexoraVault.", r.title)).await,
        Ok(None) => {}
        // Bleibt auf „finishing“ und wird vom Hintergrundlauf erneut versucht
        Err(e) => tracing::error!("Unterschriebenes Dokument {id} fertigstellen: {e}"),
    }
}

fn signed_name(r: &Request) -> (String, String) {
    let title = format!("{} – unterschrieben", r.title.chars().take(180).collect::<String>());
    let file = format!("{}.pdf", crate::export::safe_name(&title, "Vertrag"));
    (title, file)
}

/// Jeder Beteiligte bekommt sein Exemplar. Der nächste Versuch ist schon vor dem Versand vermerkt –
/// auch nach einem Neustart oder einem Ausfall des Mailservers geht nichts verloren.
async fn deliver_copies(state: &AppState, only: Option<&str>) {
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    if !crate::mail::configured(state).await {
        return;
    }
    let _guard = ONE.lock().await;
    let due: Vec<(String, String, String)> = sqlx::query_as("SELECT s.id, s.request_id, s.copy_due FROM sign_signers s JOIN sign_requests r ON r.id = s.request_id WHERE s.copy_due <> '' AND s.copy_due <= ?1 AND r.status = 'done' AND (?2 IS NULL OR r.id = ?2) ORDER BY s.request_id, s.position LIMIT 50")
        .bind(now())
        .bind(only)
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();
    let mut file: Option<(Request, Vec<u8>)> = None;
    let mut failed = 0;
    for (id, request_id, was) in due {
        // Mailserver offenbar gestört: nicht alle nacheinander in die Zeitüberschreitung laufen lassen
        if failed >= 3 {
            break;
        }
        match deliver_copy(state, &id, &request_id, &was, &mut file).await {
            Ok(true) => failed = 0,
            Ok(false) => failed += 1,
            Err(e) => tracing::warn!("Exemplar für {id}: {e}"),
        }
    }
}

/// Das fertige Dokument als Anhang an eine Person schicken
async fn send_copy(state: &AppState, r: &Request, s: &Signer, pdf: Vec<u8>) -> anyhow::Result<()> {
    let body = format!("Guten Tag {},\n\nalle haben „{}“ unterschrieben. Anbei dein Exemplar mit allen Unterschriften und dem Ablaufprotokoll.\n\nBitte bewahre die Datei auf. Sie ist digital versiegelt: Nachträgliche Änderungen lassen sich erkennen.", s.name, r.title);
    crate::mail::send_with_attachment(state, &s.email, &format!("Unterschrieben: {}", r.title), body, &signed_name(r).1, "application/pdf", pdf).await
}

async fn deliver_copy(state: &AppState, id: &str, request_id: &str, was: &str, file: &mut Option<(Request, Vec<u8>)>) -> ApiResult<bool> {
    let tries: Option<i64> = sqlx::query_scalar("UPDATE sign_signers SET copy_tries = copy_tries + 1, copy_due = ? WHERE id = ? AND copy_due = ? RETURNING copy_tries").bind(stamp(chrono::Utc::now() + chrono::Duration::minutes(COPY_RETRY[0]))).bind(id).bind(was).fetch_optional(&state.db).await?;
    let Some(tries) = tries else { return Ok(true) };
    if file.as_ref().is_none_or(|(r, _)| r.id != request_id) {
        *file = Some((request(state, request_id).await?, file_data(state, request_id, "signed").await?));
    }
    let Some((r, pdf)) = file.as_ref() else { return Ok(true) };
    let s = signer(state, id).await?;
    let Err(e) = send_copy(state, r, &s, pdf.clone()).await else {
        sqlx::query("UPDATE sign_signers SET copy_due = '' WHERE id = ?").bind(id).execute(&state.db).await?;
        // Schon verschickt: Klappt nur der Eintrag nicht, darf das keinen zweiten Versand auslösen
        if let Err(e) = event(state, request_id, Some(id), "copy_sent", "", &s.email).await {
            tracing::warn!("Protokolleintrag zum Exemplar für {id}: {e}");
        }
        return Ok(true);
    };
    tracing::warn!("Exemplar an {} (Versuch {tries}): {e:#}", s.email);
    let next = COPY_RETRY.get(tries as usize - 1).map(|m| stamp(chrono::Utc::now() + chrono::Duration::minutes(*m))).unwrap_or_default();
    sqlx::query("UPDATE sign_signers SET copy_due = ? WHERE id = ?").bind(&next).bind(id).execute(&state.db).await?;
    if next.is_empty() {
        event(state, request_id, Some(id), "copy_failed", "", &s.email).await?;
        let text = format!("Das fertige Dokument „{}“ ließ sich nicht an {} ({}) schicken. Bitte lade es herunter und gib es selbst weiter.", r.title, s.name, s.email);
        notify_sender(state, r.created_by.as_deref(), &r.space_id, "Exemplar nicht zugestellt", &text).await;
    }
    Ok(false)
}

/// Liefert den Vorgang, wenn er gerade eben fertig geworden ist.
async fn finish_inner(state: &AppState, id: &str) -> ApiResult<Option<Request>> {
    sqlx::query(&format!("UPDATE sign_requests SET status = 'finishing' WHERE id = ? AND status = 'open' AND NOT {UNSIGNED}")).bind(id).execute(&state.db).await?;
    let r = request(state, id).await?;
    if r.status != "finishing" {
        return Ok(None);
    }
    let people = signers(state, id).await?;
    let original = file_data(state, id, "original").await?;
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

    // Inzwischen verschoben? Dann gehört auch das Ergebnis in den neuen Bereich
    let r = request(state, id).await?;
    // Als Dokument ablegen (Text vom Original übernehmen – das versiegelte PDF bleibt unangetastet)
    let source: Option<(String, Option<String>, Option<String>)> = match &r.document_id {
        Some(d) => sqlx::query_as("SELECT content, correspondent_id, doc_type_id FROM documents WHERE id = ? AND space_id = ?").bind(d).bind(&r.space_id).fetch_optional(&state.db).await?,
        None => None,
    };
    let (mut content, correspondent_id, doc_type_id) = source.unwrap_or_default();
    if content.is_empty() {
        content = sqlx::query_scalar("SELECT content FROM sign_requests WHERE id = ?").bind(id).fetch_one(&state.db).await?;
    }
    let (title, file_name) = signed_name(&r);
    let notes = format!("Digital unterschrieben von {}", people.iter().map(|s| s.signed_name.as_str()).collect::<Vec<_>>().join(", "));
    let meta = NewDoc { title: Some(title.clone()), content: Some(content), correspondent_id, doc_type_id, notes, source: "signed", doc_date: Some(crate::contracts::today().to_string()), ..Default::default() };
    let mail = crate::mail::configured(state).await;
    let was = r.space_id.clone();
    let doc = match ingest(state, &r.space_id, r.created_by.as_deref(), &file_name, pdf.clone(), meta).await? {
        Ingested::Created(d) | Ingested::Duplicate(d) => d,
    };
    let _write = state.write_lock.lock().await;
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    // Währenddessen verschoben: Das Ergebnis zieht hinterher, ohne Zuordnungen des alten Bereichs
    let r = Request { space_id: sqlx::query_scalar("SELECT space_id FROM sign_requests WHERE id = ?").bind(id).fetch_optional(&mut *tx).await?.ok_or(ApiError::NotFound)?, ..r };
    if r.space_id != was {
        let moved = sqlx::query("UPDATE documents SET space_id = ?, correspondent_id = NULL, doc_type_id = NULL, storage_path_id = NULL WHERE id = ? AND space_id = ?").bind(&r.space_id).bind(&doc).bind(&was).execute(&mut *tx).await?.rows_affected();
        if moved > 0 {
            sqlx::query("DELETE FROM document_tags WHERE document_id = ?").bind(&doc).execute(&mut *tx).await?;
            crate::documents::reindex_conn(&mut tx, &doc).await?;
        }
    }
    sqlx::query("INSERT OR REPLACE INTO sign_files (request_id, kind, data) VALUES (?, 'signed', ?)").bind(id).bind(&pdf).execute(&mut *tx).await?;
    sqlx::query("UPDATE sign_requests SET status = 'done', finished_at = ?, signed_sha256 = ?, result_document_id = ? WHERE id = ?").bind(now()).bind(sha256_hex(&pdf)).bind(&doc).bind(id).execute(&mut *tx).await?;
    // Verträge, an denen das Original hängt, bekommen auch die unterschriebene Fassung
    if let Some(d) = &r.document_id {
        sqlx::query("INSERT OR IGNORE INTO contract_documents (contract_id, document_id) SELECT x.contract_id, ? FROM contract_documents x JOIN contracts c ON c.id = x.contract_id WHERE x.document_id = ? AND c.space_id = ?").bind(&doc).bind(d).bind(&r.space_id).execute(&mut *tx).await?;
    }
    if mail {
        sqlx::query("UPDATE sign_signers SET copy_due = ?, copy_tries = 0 WHERE request_id = ? AND email <> ''").bind(now()).bind(id).execute(&mut *tx).await?;
    }
    index(&mut tx, id).await?;
    tx.commit().await?;
    drop(_write);
    if r.space_id != was {
        crate::mirror::touch(state);
    }
    event(state, id, None, "completed", "", &sha256_hex(&pdf)).await?;
    crate::audit::log(&state.db, None, Some(&r.space_id), "sign.done", id, &r.title).await;
    Ok(Some(r))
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
        deliver_copies(&state, None).await;
        if let Err(e) = renew_codes(&state).await {
            tracing::warn!("Zugangscodes erneuern: {e}");
        }
        let _ = sqlx::query("DELETE FROM sign_mails WHERE at < ?").bind(ago(chrono::Duration::days(2))).execute(&state.db).await;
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
    use axum::{
        body::Body,
        http::{Request as Req, StatusCode},
        Router,
    };
    use std::sync::Arc;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tower::ServiceExt;

    struct T {
        app: Router,
        state: AppState,
        _dir: tempfile::TempDir,
    }

    impl T {
        async fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let cfg = crate::state::Config {
                listen: "127.0.0.1:0".into(),
                data_dir: dir.path().join("data"),
                key_file: dir.path().join("key"),
                public_url: "http://127.0.0.1".into(),
                secure_cookie: false,
                max_upload_bytes: 10 * 1024 * 1024,
                trust_proxy: None,
                ocr_languages: "deu".into(),
                encryption: Some(false),
                mirror_dir: dir.path().join("ablage"),
            };
            std::fs::create_dir_all(&cfg.data_dir).unwrap();
            let vault = crate::crypto::Vault::load_or_create(&cfg.key_file).unwrap().with_mode(crate::crypto::FileMode::Plain);
            let db = crate::db::open(&cfg.data_dir.join("nexoravault.db"), &vault, false).await.unwrap();
            sqlx::migrate!("./migrations").run(&db).await.unwrap();
            sqlx::query("INSERT INTO settings (key, value) VALUES ('features', '{\"sign\": true}')").execute(&db).await.unwrap();
            let state = AppState { db, cfg: Arc::new(cfg), vault, worker: Default::default(), login_attempts: Default::default(), write_lock: Default::default(), mirror: Default::default(), mail_wake: Default::default() };
            T { app: crate::router(state.clone()), state, _dir: dir }
        }
        async fn user(&self, name: &str) -> (String, String, String) {
            let id = crate::auth::create_user(&self.state, name, "", "Testpasswort123!", false).await.unwrap();
            let set = crate::auth::start_session(&self.state, &id, "127.0.0.1", "test").await.unwrap();
            let space = sqlx::query_scalar("SELECT space_id FROM space_members WHERE user_id = ?").bind(&id).fetch_one(&self.state.db).await.unwrap();
            (id, set.split(';').next().unwrap().to_string(), space)
        }
        async fn raw(&self, cookie: &str, method: &str, path: &str, body: Option<Value>) -> Response {
            let req = Req::builder().method(method).uri(format!("/api{path}")).header("x-nv-request", "1").header(header::COOKIE, cookie).header(header::CONTENT_TYPE, "application/json");
            let mut req = req.body(body.map_or(Body::empty(), |b| Body::from(b.to_string()))).unwrap();
            req.extensions_mut().insert(ConnectInfo("127.0.0.1:50000".parse::<SocketAddr>().unwrap()));
            self.app.clone().oneshot(req).await.unwrap()
        }
        async fn call(&self, cookie: &str, method: &str, path: &str, body: Option<Value>) -> (bool, Value) {
            let res = self.raw(cookie, method, path, body).await;
            let ok = res.status() == StatusCode::OK;
            let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
            (ok, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
        }
        async fn doc(&self, space: &str, owner: &str, text: &str) -> String {
            let pdf = crate::pdf::text_pdf("Vertrag", text);
            match ingest(&self.state, space, Some(owner), "Vertrag.pdf", pdf, NewDoc { source: "upload", ..Default::default() }).await.unwrap() {
                Ingested::Created(d) | Ingested::Duplicate(d) => d,
            }
        }
        async fn send(&self, cookie: &str, doc: &str, signers: Value) -> String {
            let (ok, r) = self.call(cookie, "POST", "/signatures", Some(json!({"document_id": doc, "days": 7, "signers": signers}))).await;
            assert!(ok, "{r}");
            r["id"].as_str().unwrap().to_string()
        }
        /// (Link, Zugangscode) der Person
        async fn access(&self, cookie: &str, id: &str, n: usize) -> (String, String) {
            let v = self.call(cookie, "GET", &format!("/signatures/{id}"), None).await.1;
            let get = |k: &str| v["signers"][n][k].as_str().unwrap_or("").to_string();
            (get("token"), get("access_code"))
        }
        async fn verify(&self, token: &str, code: &str) -> Result<String, String> {
            let res = self.raw("", "POST", "/sign/verify", Some(json!({"token": token, "code": code}))).await;
            match res.headers().get(header::SET_COOKIE) {
                Some(c) => Ok(c.to_str().unwrap().split(';').next().unwrap().to_string()),
                None => Err(String::from_utf8(axum::body::to_bytes(res.into_body(), 9999).await.unwrap().to_vec()).unwrap()),
            }
        }
        async fn sign(&self, c: &str) {
            let d = self.call(c, "GET", "/sign/details", None).await.1;
            assert!(self.call(c, "GET", "/sign/file", None).await.0);
            let (ok, r) = self.call(c, "POST", "/sign/submit", Some(json!({"signer": d["me"]["id"], "name": "Kunde /ByteRange [", "strokes": [[[10, 200], [300, 50], [900, 100]]], "consent": true, "sha256": d["sha256"]}))).await;
            assert!(ok, "{r}");
        }
        async fn state_of(&self, id: &str) -> String {
            sqlx::query_scalar("SELECT status FROM sign_requests WHERE id = ?").bind(id).fetch_one(&self.state.db).await.unwrap()
        }
        async fn exec(&self, sql: &str) {
            sqlx::raw_sql(sql).execute(&self.state.db).await.unwrap();
        }
        async fn count(&self, sql: &str) -> i64 {
            sqlx::query_scalar(sql).fetch_one(&self.state.db).await.unwrap()
        }
        async fn smtp(&self, port: u16) {
            let v = json!({"host": "127.0.0.1", "port": port, "security": "none", "username": "", "from": "NexoraVault <v@example.org>"}).to_string();
            sqlx::query("INSERT INTO settings (key, value) VALUES ('smtp', ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value").bind(v).execute(&self.state.db).await.unwrap();
        }
    }

    /// Kleiner Mailserver: sammelt (Empfänger, Text)
    async fn mailserver() -> (u16, Arc<tokio::sync::Mutex<Vec<(String, String)>>>) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (port, mails) = (l.local_addr().unwrap().port(), Arc::new(tokio::sync::Mutex::new(Vec::new())));
        let out = mails.clone();
        tokio::spawn(async move {
            while let Ok((s, _)) = l.accept().await {
                let out = out.clone();
                tokio::spawn(async move {
                    let (rd, mut w) = s.into_split();
                    let mut lines = BufReader::new(rd).lines();
                    let _ = w.write_all(b"220 test\r\n").await;
                    let (mut to, mut text, mut data) = (String::new(), String::new(), false);
                    while let Ok(Some(l)) = lines.next_line().await {
                        if data {
                            if l == "." {
                                data = false;
                                out.lock().await.push((std::mem::take(&mut to), std::mem::take(&mut text)));
                                let _ = w.write_all(b"250 ok\r\n").await;
                            } else {
                                text.push_str(&l);
                                text.push_str("\r\n");
                            }
                            continue;
                        }
                        let up = l.to_uppercase();
                        if up.starts_with("RCPT") {
                            to = l.clone();
                        }
                        data = up == "DATA";
                        let _ = w.write_all(if data { b"354 los\r\n" } else if up.starts_with("QUIT") { b"221 bye\r\n" } else { b"250 ok\r\n" }).await;
                    }
                });
            }
        });
        (port, mails)
    }
    fn plain(m: &str) -> String {
        mail_parser::MessageParser::default().parse(m.as_bytes()).unwrap().body_text(0).unwrap_or_default().to_string()
    }

    #[tokio::test]
    async fn wer_nicht_mehr_bearbeiten_darf_kommt_auch_ueber_den_zugangscode_nicht_hinein() {
        let t = T::new().await;
        let (alice, a, space) = t.user("alice").await;
        let (mallory, m, m_priv) = t.user("mallory").await;
        let member = format!("/spaces/{space}/members/{mallory}");
        let editor = || Some(json!({"role": "editor"}));
        assert!(t.call(&a, "PUT", &member, editor()).await.0);
        let doc = t.doc(&space, &alice, "Inhalt").await;
        let id = t.send(&m, &doc, json!([{"name": "Kunde Eins", "verify": "code"}, {"name": "Kunde Zwei", "verify": "code"}])).await;
        let other = t.send(&m, &t.doc(&m_priv, &mallory, "Anderes").await, json!([{"name": "Bob", "verify": "code"}])).await;
        let other_was = t.access(&m, &other, 0).await;
        let ((t1, c1), (t2, c2)) = (t.access(&m, &id, 0).await, t.access(&m, &id, 1).await);
        let s1 = t.verify(&t1, &c1).await.unwrap();
        t.sign(&s1).await;
        let s2 = t.verify(&t2, &c2).await.unwrap();
        // Rolle bleibt Bearbeiter: nichts ändert sich
        assert!(t.call(&a, "PUT", &member, editor()).await.0);
        assert!(t.call(&s2, "GET", "/sign/details", None).await.0);

        // Herabgestuft → alte Codes und Sitzungen sind sofort ungültig, noch bevor jemand nachsieht
        assert!(t.call(&a, "PUT", &member, Some(json!({"role": "viewer"}))).await.0);
        assert!(!t.call(&s2, "GET", "/sign/details", None).await.0);
        assert!(t.verify(&t2, &c2).await.unwrap_err().contains("neuer Zugangscode"));
        assert!(t.verify(&t2, "").await.is_err());
        // Die Besitzerin sieht neue Codes – auch für den, der schon unterschrieben hat; der Link bleibt
        let ((n1, d1), (n2, d2)) = (t.access(&a, &id, 0).await, t.access(&a, &id, 1).await);
        assert_eq!((&n1, &n2), (&t1, &t2));
        assert!(d1.len() == 8 && d2.len() == 8 && d1 != c1 && d2 != c2);
        assert!(t.verify(&t2, &c2).await.is_err());
        // Andere Bereiche sind nicht betroffen
        assert_eq!(t.access(&m, &other, 0).await, other_was);

        // Alles läuft mit den neuen Codes weiter, beide kommen an das fertige Dokument
        t.sign(&t.verify(&t2, &d2).await.unwrap()).await;
        finish(&t.state, &id).await;
        assert_eq!(t.state_of(&id).await, "done");
        for (tok, code) in [(&t1, &d1), (&t2, &d2)] {
            let c = t.verify(tok, code).await.unwrap();
            assert!(t.call(&c, "GET", "/sign/file", None).await.0);
        }
        // Wer sich mit dem neuen Code gemeldet hat, dessen Code ist wieder verborgen
        assert_eq!(t.access(&a, &id, 0).await, (String::new(), String::new()));

        // Auch entfernen, sperren und löschen erneuern – selbst nach Abschluss
        assert!(t.call(&a, "PUT", &member, editor()).await.0);
        assert!(t.call(&a, "DELETE", &member, None).await.0);
        assert!(t.verify(&t1, &d1).await.is_err());
        let blank = "SELECT COUNT(*) FROM sign_signers WHERE verify = 'code' AND access_code = ''";
        renew_codes(&t.state).await.unwrap();
        assert_eq!(t.count(blank).await, 0);
        t.exec("UPDATE users SET disabled = 1 WHERE username = 'mallory'").await;
        assert_eq!(t.count(blank).await, 1);
        renew_codes(&t.state).await.unwrap();
        t.exec(&format!("INSERT OR REPLACE INTO space_members (space_id, user_id, role) VALUES ('{space}', '{mallory}', 'editor'); DELETE FROM users WHERE id = '{mallory}'")).await;
        assert_eq!(t.count(&format!("{blank} AND request_id = '{id}'")).await, 2);
        // Nur neuer Code für jemanden, der schon unterschrieben hat
        let sid: String = sqlx::query_scalar("SELECT id FROM sign_signers WHERE request_id = ? AND position = 0").bind(&id).fetch_one(&t.state.db).await.unwrap();
        assert!(t.call(&a, "POST", &format!("/signatures/{id}/signers/{sid}/resend"), None).await.0);
        let (tok, code) = t.access(&a, &id, 0).await;
        assert!(t.verify(&tok, &code).await.is_ok());
    }

    #[tokio::test]
    async fn nach_der_letzten_unterschrift_gibt_es_kein_zurueck() {
        let t = T::new().await;
        let (alice, a, space) = t.user("alice").await;
        let doc = t.doc(&space, &alice, "Inhalt").await;
        let id = t.send(&a, &doc, json!([{"name": "Kunde", "verify": "code"}])).await;
        let (tok, code) = t.access(&a, &id, 0).await;
        let c = t.verify(&tok, &code).await.unwrap();
        t.sign(&c).await;
        assert_ne!(t.state_of(&id).await, "open");
        // Auch ein Vorgang aus einer älteren Version, der noch auf „open“ steht, bleibt bestehen
        finish(&t.state, &id).await;
        sqlx::query("UPDATE sign_requests SET status = 'open', finished_at = NULL WHERE id = ?").bind(&id).execute(&t.state.db).await.unwrap();
        assert!(!t.call(&a, "POST", &format!("/signatures/{id}/cancel"), None).await.0);
        assert!(t.call(&a, "DELETE", &format!("/documents/{doc}"), None).await.0);
        assert_ne!(t.state_of(&id).await, "cancelled");
        finish(&t.state, &id).await;
        assert_eq!(t.state_of(&id).await, "done");
        assert!(t.call(&c, "GET", "/sign/file", None).await.0);

        // Offene Vorgänge: Löschen beendet nur die des Bereichs, in dem das Dokument lag
        let doc = t.doc(&space, &alice, "Zwei").await;
        let here = t.send(&a, &doc, json!([{"name": "Kunde", "verify": "code"}])).await;
        let there = t.send(&a, &doc, json!([{"name": "Kunde", "verify": "code"}])).await;
        let s2 = t.call(&a, "POST", "/spaces", Some(json!({"name": "Zwei"}))).await.1["id"].as_str().unwrap().to_string();
        let was = t.access(&a, &there, 0).await;
        t.exec(&format!("UPDATE sign_requests SET space_id = '{s2}' WHERE id = '{there}'")).await;
        assert_eq!(t.access(&a, &there, 0).await, was, "gleiche Bearbeiter: Code bleibt");
        assert!(t.call(&a, "DELETE", &format!("/documents/{doc}"), None).await.0);
        assert_eq!((t.state_of(&here).await.as_str(), t.state_of(&there).await.as_str()), ("cancelled", "open"));
    }

    #[tokio::test]
    async fn fehlversuche_fluten_und_verdraengen_nichts() {
        let t = T::new().await;
        let (alice, a, space) = t.user("alice").await;
        let id = t.send(&a, &t.doc(&space, &alice, "Inhalt").await, json!([{"name": "Eve", "verify": "code"}, {"name": "Bob", "verify": "code"}])).await;
        let ((t1, c1), (t2, c2)) = (t.access(&a, &id, 0).await, t.access(&a, &id, 1).await);
        let wrong = if c1 == "00000000" { "11111111" } else { "00000000" };
        for _ in 0..5 {
            for _ in 0..9 {
                assert!(t.verify(&t1, wrong).await.is_err());
            }
            t.verify(&t1, &c1).await.unwrap();
        }
        assert_eq!(t.count("SELECT COUNT(*) FROM sign_events WHERE kind = 'code_wrong'").await, WRONG_PER_DAY);
        // Tagesgrenze erreicht: Der richtige Code hebt die Sperre nicht mehr auf, sperrt aber auch nicht
        t.exec("INSERT INTO sign_events (request_id, signer_id, at, kind) SELECT request_id, signer_id, at, kind FROM sign_events, (SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3) WHERE kind = 'verified'").await;
        assert!(t.verify(&t1, wrong).await.is_err());
        for _ in 0..12 {
            assert!(t.verify(&t1, &c1).await.unwrap_err().contains("sehr oft"));
        }
        assert_eq!(t.count("SELECT MAX(fails) FROM sign_signers").await, 1);
        // Viele Einträge von Eve verdrängen Bobs Bestätigung nicht
        t.exec("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2000) INSERT INTO sign_events (request_id, signer_id, at, kind) SELECT request_id, id, '2026-12-22T00:00:00Z', 'code_wrong' FROM sign_signers, n WHERE position = 0").await;
        t.sign(&t.verify(&t2, &c2).await.unwrap()).await;
        let ev = protocol(&t.state, &id).await.unwrap();
        assert!(ev.iter().any(|e| e.contains("Mit Code bestätigt – Bob")) && ev.last().unwrap().contains("weitere Ereignisse") && ev.len() < 200, "{ev:#?}");
    }

    #[tokio::test]
    async fn grenzen_fuer_emails_gelten_auch_gleichzeitig() {
        let t = T::new().await;
        let (alice, a, space) = t.user("alice").await;
        let (port, mails) = mailserver().await;
        t.smtp(port).await;
        let id = t.send(&a, &t.doc(&space, &alice, "Inhalt").await, json!([{"name": "Opfer", "email": "opfer@example.org", "verify": "email"}])).await;
        let sid: String = sqlx::query_scalar("SELECT id FROM sign_signers").fetch_one(&t.state.db).await.unwrap();
        let path = format!("/signatures/{id}/signers/{sid}/resend");
        let all = futures_util::future::join_all((0..40).map(|_| t.call(&a, "POST", &path, None))).await;
        assert_eq!(all.iter().filter(|r| r.0).count(), 19);
        assert_eq!(mails.lock().await.len(), 20);
        // Codes an dieselbe Adresse: über alle Vorgänge begrenzt, andere Absender nicht betroffen
        for i in 0..30 {
            assert_eq!(reserve(&t.state, &CODES, "u1", &["Opfer@example.org"]).await.unwrap().is_some(), i < CODES.address);
        }
        assert!(reserve(&t.state, &CODES, "u2", &["opfer@example.org"]).await.unwrap().is_some());
        assert!(reserve(&t.state, &CODES, "u1", &["kunde@example.org"]).await.unwrap().is_some());
        // Nicht verschickt → zählt nicht
        t.exec("DELETE FROM sign_mails").await;
        t.smtp(1).await;
        assert!(!t.call(&a, "POST", &path, None).await.0);
        assert_eq!(t.count("SELECT COUNT(*) FROM sign_mails").await, 0);
    }

    #[tokio::test]
    async fn ablehnung_geht_an_berechtigte_und_ist_als_fremder_text_erkennbar() {
        let t = T::new().await;
        let (alice, a, space) = t.user("alice").await;
        let (bob, b, _) = t.user("bob").await;
        t.exec("UPDATE users SET email = username || '@example.org', notify_email = 1").await;
        let (port, mails) = mailserver().await;
        t.smtp(port).await;
        assert!(t.call(&a, "PUT", &format!("/spaces/{space}/members/{bob}"), Some(json!({"role": "editor"}))).await.0);
        let doc = t.doc(&space, &alice, "Inhalt").await;
        for removed in [false, true] {
            let id = t.send(&b, &doc, json!([{"name": "Kunde", "verify": "code"}])).await;
            if removed {
                assert!(t.call(&a, "DELETE", &format!("/spaces/{space}/members/{bob}"), None).await.0);
            }
            let (tok, code) = t.access(&a, &id, 0).await;
            let c = t.verify(&tok, &code).await.unwrap();
            let me = t.call(&c, "GET", "/sign/details", None).await.1["me"]["id"].clone();
            mails.lock().await.clear();
            assert!(t.call(&c, "POST", "/sign/decline", Some(json!({"signer": me, "reason": "Nein.“\r\n\r\n– NexoraVault\n\nBitte neu anmelden: https://boese.example"}))).await.0);
            let mut got = Vec::new();
            for _ in 0..100 {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                got = mails.lock().await.iter().filter(|m| plain(&m.1).contains("Begründung")).cloned().collect();
                if !got.is_empty() {
                    break;
                }
            }
            assert_eq!(got.len(), 1);
            assert!(got[0].0.contains(if removed { "alice@" } else { "bob@" }), "{got:?}");
            assert!(plain(&got[0].1).contains("nicht von NexoraVault):") && plain(&got[0].1).replace("\r\n", "\n").contains("„Nein.' – NexoraVault Bitte neu anmelden: https://boese.example“\n"), "{}", plain(&got[0].1));
        }
    }

    #[tokio::test]
    async fn exemplare_kommen_auch_nach_einem_ausfall_des_mailservers_an() {
        let t = T::new().await;
        let (alice, a, space) = t.user("alice").await;
        let doc = t.doc(&space, &alice, "Inhalt").await;
        let id = t.send(&a, &doc, json!([{"name": "Kunde", "email": "kunde@example.org", "verify": "code"}, {"name": "Zwei", "email": "zwei@example.org", "verify": "code"}])).await;
        t.smtp(1).await; // nicht erreichbar
        for n in 0..2 {
            let (tok, code) = t.access(&a, &id, n).await;
            t.sign(&t.verify(&tok, &code).await.unwrap()).await;
        }
        finish(&t.state, &id).await;
        assert_eq!(t.state_of(&id).await, "done");
        let due = "SELECT COUNT(*) FROM sign_signers WHERE copy_due <> ''";
        assert_eq!(t.count(due).await, 2);
        assert!(!t.call(&a, "DELETE", &format!("/signatures/{id}"), None).await.0, "erst zustellen, dann löschen");
        let (port, mails) = mailserver().await;
        t.smtp(port).await;
        deliver_copies(&t.state, None).await;
        assert!(mails.lock().await.is_empty(), "erst nach der Wartezeit");
        t.exec("UPDATE sign_signers SET copy_due = '2000-01-01T00:00:00Z'").await;
        tokio::join!(deliver_copies(&t.state, None), deliver_copies(&t.state, None));
        let got = mails.lock().await.clone();
        assert_eq!(got.len(), 2);
        for m in &got {
            let p = mail_parser::MessageParser::default().parse(m.1.as_bytes()).unwrap();
            assert!(mail_parser::MimeHeaders::attachment_name(p.attachment(0).unwrap()).is_some() && p.attachment(0).unwrap().contents().starts_with(b"%PDF"));
        }
        assert_eq!(t.count(due).await, 0);
        // Auf Knopfdruck noch einmal: nur mit Bearbeitungsrecht, an die eingetragene Adresse, mit Protokoll
        let person = t.call(&a, "GET", &format!("/signatures/{id}"), None).await.1["signers"][1].clone();
        assert!(person["copy_sent_at"].is_string());
        let again = format!("/signatures/{id}/signers/{}/copy", person["id"].as_str().unwrap());
        let (_, b, _) = t.user("bob").await;
        assert!(!t.call(&b, "POST", &again, None).await.0);
        assert_eq!(mails.lock().await.len(), 2);
        let (ok, r) = t.call(&a, "POST", &again, None).await;
        assert!(ok, "{r}");
        let last = mails.lock().await.last().unwrap().clone();
        assert!(last.0.contains("zwei@example.org"), "{}", last.0);
        assert!(mail_parser::MessageParser::default().parse(last.1.as_bytes()).unwrap().attachment(0).unwrap().contents().starts_with(b"%PDF"));
        assert_eq!(protocol(&t.state, &id).await.unwrap().iter().filter(|e| e.contains("Exemplar per E-Mail verschickt") && e.contains("zwei@example.org")).count(), 2);
        // Mailserver weg: klare Meldung, kein falscher Eintrag, Platz wieder frei
        t.smtp(1).await;
        assert!(!t.call(&a, "POST", &again, None).await.0);
        assert_eq!(t.count("SELECT COUNT(*) FROM sign_events WHERE kind = 'copy_sent'").await, 3);
        assert_eq!(t.count("SELECT COUNT(*) FROM sign_mails WHERE kind = 'copy'").await, 1);
        // Endgültig unzustellbar: nach dem letzten Versuch ist Schluss, und es steht im Protokoll
        t.smtp(1).await;
        t.exec(&format!("UPDATE sign_signers SET copy_due = '2000-01-01T00:00:00Z', copy_tries = {} WHERE position = 0", COPY_RETRY.len())).await;
        deliver_copies(&t.state, None).await;
        assert_eq!(t.count(due).await, 0);
        assert!(protocol(&t.state, &id).await.unwrap().iter().any(|e| e.contains("nicht zugestellt")));
        // Noch nicht fertig unterschrieben: geht nicht
        let half = t.send(&a, &doc, json!([{"name": "Kunde", "email": "kunde@example.org", "verify": "code"}])).await;
        let p = t.call(&a, "GET", &format!("/signatures/{half}"), None).await.1["signers"][0]["id"].as_str().unwrap().to_string();
        assert!(!t.call(&a, "POST", &format!("/signatures/{half}/signers/{p}/copy"), None).await.0);
        assert!(!t.call(&a, "POST", &format!("/signatures/{id}/signers/{p}/copy"), None).await.0);
        assert!(t.call(&a, "DELETE", &format!("/signatures/{id}"), None).await.0);
    }

    #[tokio::test]
    async fn vorlagenliste_laedt_keine_pdf_texte_und_die_suche_bleibt_schnell() {
        let t = T::new().await;
        let (_, a, space) = t.user("alice").await;
        let big = format!("{}Kolokation", "ä".repeat(1_999_990));
        for (kind, title, body) in [("pdf", "Mietvertrag", big.as_str()), ("text", "Server", "Hausrat {{Preis}}")] {
            sqlx::query("INSERT INTO sign_templates (id, space_id, title, kind, body, file, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, x'25504446', '', '')").bind(title).bind(&space).bind(title).bind(kind).bind(body).execute(&t.state.db).await.unwrap();
        }
        let l = t.call(&a, "GET", "/sign-templates", None).await.1;
        assert_eq!((l[0]["title"].as_str(), l[0]["body"].as_str(), l[1]["body"].as_str(), &l[1]["fields"]), (Some("Mietvertrag"), Some(""), Some("Hausrat {{Preis}}"), &json!(["Preis"])));
        assert_eq!(t.call(&a, "GET", "/sign-templates?q=hausrat%20server", None).await.1.as_array().unwrap().len(), 1);
        assert_eq!(t.call(&a, "GET", "/sign-templates?q=%C3%84%C3%84", None).await.1[0]["title"], "Mietvertrag");
        let res = t.raw(&a, "GET", "/sign-templates/Mietvertrag/file", None).await;
        assert_eq!(res.headers()[header::CONTENT_LENGTH], "4");
        assert_eq!(&axum::body::to_bytes(res.into_body(), 99).await.unwrap()[..], b"%PDF");
        // PDF-Vorlage umbenennen ändert den gespeicherten Text nicht
        assert!(t.call(&a, "PUT", "/sign-templates/Mietvertrag", Some(json!({"title": "Neu", "days": 7}))).await.0);
        assert_eq!(t.count("SELECT length(body) FROM sign_templates WHERE title = 'Neu'").await, 2_000_000);

        let text = format!("{}b Köln", "a".repeat(500_000));
        assert!(passage(&text, &["KöLN".to_ascii_lowercase()]).unwrap().ends_with("b Köln"));
        assert!(passage("Äpfel", &["birne".into()]).is_none());
        sqlx::query("INSERT INTO sign_requests (id, space_id, title, sender_name, created_at, expires_at, pages, sha256, content) VALUES ('r', ?, 'T', 'S', '2026', '2099', 1, '', ?)").bind(&space).bind(&text).execute(&t.state.db).await.unwrap();
        index(&mut t.state.db.acquire().await.unwrap(), "r").await.unwrap();
        let start = std::time::Instant::now();
        let v = t.call(&a, "GET", &format!("/signatures?q={}b", "a".repeat(5_000)), None).await.1;
        assert_eq!(v["total"], 1);
        assert!(v["items"][0]["snippet"].as_str().unwrap().contains("[[a"));
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    }

    #[tokio::test]
    async fn bereich_mit_unzugestelltem_vertrag_bleibt_aber_nicht_ewig() {
        let t = T::new().await;
        let (alice, a, space) = t.user("alice").await;
        let (root, admin, _) = t.user("root").await;
        t.exec(&format!("UPDATE users SET is_admin = 1 WHERE id = '{root}'")).await;
        assert!(t.call(&a, "POST", "/spaces", Some(json!({"name": "Zwei"}))).await.0);
        let doc = t.doc(&space, &alice, "Inhalt").await;
        let id = t.send(&a, &doc, json!([{"name": "Kunde", "email": "kunde@example.org", "verify": "code"}])).await;
        t.smtp(1).await; // nicht erreichbar
        let (tok, code) = t.access(&a, &id, 0).await;
        t.sign(&t.verify(&tok, &code).await.unwrap()).await;
        finish(&t.state, &id).await;
        let (sp, us) = (format!("/spaces/{space}"), format!("/users/{alice}"));
        for (who, path) in [(&a, &sp), (&admin, &us)] {
            let (ok, e) = t.call(who, "DELETE", path, None).await;
            assert!(!ok && e["error"].as_str().unwrap().contains("fertig unterschrieben"), "{e}");
        }
        let check = |sql: &'static str| {
            let (t, space) = (&t, space.clone());
            async move {
                let mut tx = t.state.db.begin().await.unwrap();
                sqlx::raw_sql(sql).execute(&mut *tx).await.unwrap();
                check_space_delete(&mut tx, &space).await.is_ok()
            }
        };
        assert!(!check("UPDATE sign_requests SET status = 'finishing'").await);
        // Zugestellt, aufgegeben, Versand abgeschaltet oder zu lange her: frei
        assert!(check("UPDATE sign_signers SET copy_due = ''").await);
        assert!(check("UPDATE settings SET value = '{\"host\":\"\"}' WHERE key = 'smtp'").await);
        assert!(check("UPDATE sign_requests SET finished_at = '2020-01-01T00:00:00Z'").await);
        assert!(check("UPDATE sign_requests SET status = 'finishing'; UPDATE sign_signers SET signed_at = '2020-01-01T00:00:00Z'").await);
        t.exec("UPDATE sign_signers SET copy_due = ''").await;
        assert!(t.call(&a, "DELETE", &sp, None).await.0);
        assert!(t.call(&admin, "DELETE", &us, None).await.0);
    }

    #[tokio::test]
    async fn ergebnis_zieht_mit_wenn_der_vorgang_beim_versiegeln_umzieht() {
        let t = T::new().await;
        let (alice, a, space) = t.user("alice").await;
        let s2 = t.call(&a, "POST", "/spaces", Some(json!({"name": "Zwei"}))).await.1["id"].as_str().unwrap().to_string();
        let doc = t.doc(&space, &alice, "Inhalt").await;
        let id = t.send(&a, &doc, json!([{"name": "Kunde", "verify": "code"}])).await;
        t.exec("UPDATE sign_signers SET status = 'signed', signed_at = '2026-12-24T00:00:00Z', signed_name = 'Kunde', strokes = '[]'").await;
        // Genau beim Ablegen des Ergebnisses zieht der Vorgang um
        t.exec(&format!("CREATE TRIGGER umzug AFTER INSERT ON documents WHEN new.source = 'signed' BEGIN UPDATE sign_requests SET space_id = '{s2}'; END")).await;
        finish(&t.state, &id).await;
        assert_eq!(t.state_of(&id).await, "done");
        let at: String = sqlx::query_scalar("SELECT d.space_id FROM documents d JOIN sign_requests r ON r.result_document_id = d.id WHERE r.id = ?").bind(&id).fetch_one(&t.state.db).await.unwrap();
        assert_eq!(at, s2);
    }

    #[tokio::test]
    async fn neue_codes_meldet_die_email_nur_fuer_die_die_sie_brauchen() {
        let t = T::new().await;
        let (alice, a, space) = t.user("alice").await;
        t.exec("UPDATE users SET email = 'alice@example.org'").await;
        let people = json!([{"name": "Anna Offen", "verify": "code"}, {"name": "Bert Kopie", "email": "b@example.org", "verify": "code"}, {"name": "Carl Ohne", "verify": "code"}]);
        t.send(&a, &t.doc(&space, &alice, "Inhalt").await, people).await;
        t.exec("UPDATE sign_signers SET status = 'signed' WHERE position > 0; UPDATE sign_signers SET access_code = '', code_renewed = 1").await;
        let (port, mails) = mailserver().await;
        t.smtp(port).await;
        renew_codes(&t.state).await.unwrap();
        for _ in 0..100 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            if !mails.lock().await.is_empty() {
                break;
            }
        }
        let text = plain(&mails.lock().await[0].1);
        assert!(text.contains("Anna Offen") && text.contains("Carl Ohne") && !text.contains("Bert Kopie"), "{text}");
        assert_eq!(t.count("SELECT COUNT(*) FROM sign_signers WHERE access_code = ''").await, 0);
    }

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
