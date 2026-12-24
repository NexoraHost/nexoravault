//! E-Mail-Import (wie in Paperless): Postfächer per IMAP abrufen und nach Regeln Anhänge
//! oder die E-Mail selbst als Dokument ablegen – mit Bereich, Absender, Art, Tags
//! und Speicherpfad. Danach wird die E-Mail auf Wunsch gelesen markiert, verschoben oder gelöscht.
//!
//! Sparsam: keine Dauerverbindung, Abruf alle paar Minuten (im Sparmodus höchstens alle 15),
//! nur neue E-Mails, erst die Kopfzeilen, die ganze E-Mail nur wenn die Regel passt.
//!
//! Sicherheit: Ein Postfach gehört einem Nutzer; Regeln legen nur in Bereichen ab, in denen
//! dieser Nutzer (noch) bearbeiten darf. Passwörter werden verschlüsselt gespeichert.
//! Nicht-Admins dürfen nur öffentliche Mailserver eintragen (kein Abtasten des Heimnetzes).

use crate::{
    auth::CurrentUser,
    documents::{guess_mime, ingest, Ingested, NewDoc},
    error::{bad, ApiError, ApiResult},
    mailio::Limited,
    sign::one_line,
    spaces::{insert_meta, Meta},
    state::{new_id, now, AppState},
};
use anyhow::{anyhow, bail, Context};
use async_imap::{Client, Session};
use axum::{
    extract::{Path, State},
    Json,
};
use futures_util::StreamExt;
use mail_parser::{MessageParser, MimeHeaders};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    net::IpAddr,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use tokio::{
    net::TcpStream,
    sync::{OwnedSemaphorePermit, Semaphore, SemaphorePermit},
};
use tokio_rustls::{rustls, TlsConnector};

/// Alles vom Mailserver läuft durch die Bremse in `mailio`
type Imap = Session<Limited>;

/// Größte E-Mail, die abgeholt wird
const MAX_MAIL_BYTES: u32 = 50 * 1024 * 1024;
/// E-Mails werden in Stücken geholt: So belegt auch ein Server, der sich an keine Angabe hält,
/// nie mehr als ein Stück zu viel (siehe `mailio::MAX_LITERAL`).
const CHUNK: usize = 2 * 1024 * 1024;
/// Länger darf das Holen einer E-Mail nicht dauern
const BODY_TIME: Duration = Duration::from_secs(500);
/// Große E-Mails (mehr als ein Stück) gleichzeitig im Speicher – Abruf und Vorschau getrennt, damit
/// keiner den anderen aufhält. Je Nutzer läuft höchstens ein Abruf und eine Vorschau.
static IMPORT_SLOTS: Semaphore = Semaphore::const_new(2);
static PREVIEW_SLOTS: Semaphore = Semaphore::const_new(2);
/// So viele Postfächer (verschiedener Nutzer) werden gleichzeitig abgerufen
static FETCH_SLOTS: Semaphore = Semaphore::const_new(8);
/// Von Nutzern ausgelöste Verbindungen (Prüfen, Vorschau) insgesamt
static ONLINE_SLOTS: Semaphore = Semaphore::const_new(8);
/// Kopfzeilen: mehr wird nicht ausgewertet
const MAX_HEADER: usize = 256 * 1024;
/// Höchstens so viele E-Mails pro Regel und Abruf (der Rest beim nächsten Mal)
const BATCH: usize = 50;
/// Bilder unter dieser Größe sind meist Logos oder Signaturen
const MIN_IMAGE_BYTES: usize = 20 * 1024;

// ---------------------------------------------------------------- Daten

#[derive(sqlx::FromRow, Clone)]
struct Account {
    id: String,
    user_id: String,
    host: String,
    port: i64,
    security: String,
    username: String,
    password: String,
}

#[derive(sqlx::FromRow, Serialize, Deserialize, Clone)]
pub struct Rule {
    id: String,
    account_id: String,
    name: String,
    position: i64,
    enabled: bool,
    folder: String,
    max_age_days: i64,
    only_unseen: bool,
    filter_from: String,
    filter_to: String,
    filter_subject: String,
    filter_body: String,
    filter_filename: String,
    consume: String,
    space_id: String,
    title_from: String,
    correspondent_mode: String,
    correspondent_id: Option<String>,
    doc_type_id: Option<String>,
    storage_path_id: Option<String>,
    tag_ids: String,
    action: String,
    action_folder: String,
    exclude_from: String,
    exclude_subject: String,
    file_types: String,
}

const RULE_COLS: &str = "id, account_id, name, position, enabled, folder, max_age_days, only_unseen, filter_from, filter_to, filter_subject, filter_body, filter_filename,
     consume, space_id, title_from, correspondent_mode, correspondent_id, doc_type_id, storage_path_id, tag_ids, action, action_folder,
     exclude_from, exclude_subject, file_types";

// ---------------------------------------------------------------- API

pub async fn overview(State(state): State<AppState>, user: CurrentUser) -> ApiResult<Json<Value>> {
    let enabled = crate::features::load(&state).await.mail_import;
    let accounts: Vec<(String, String, String, i64, String, String, bool, bool, i64, Option<String>, String)> = sqlx::query_as(
        "SELECT id, name, host, port, security, username, password <> '', enabled, interval_min, last_check, last_error FROM mail_accounts WHERE user_id = ? ORDER BY created_at",
    )
    .bind(&user.id)
    .fetch_all(&state.db)
    .await?;
    let rules: Vec<Rule> = sqlx::query_as(&format!(
        "SELECT {RULE_COLS} FROM mail_rules WHERE account_id IN (SELECT id FROM mail_accounts WHERE user_id = ?) ORDER BY position, created_at"
    ))
    .bind(&user.id)
    .fetch_all(&state.db)
    .await?;
    let recent: Vec<(String, String, String, String, i64, String, String, Option<String>)> = sqlx::query_as(
        "SELECT p.account_id, p.subject, p.sender, p.status, p.documents, p.error, p.processed_at, r.name
         FROM mail_processed p LEFT JOIN mail_rules r ON r.id = p.rule_id
         WHERE p.account_id IN (SELECT id FROM mail_accounts WHERE user_id = ?) AND p.status <> 'skipped'
         ORDER BY p.processed_at DESC LIMIT 30",
    )
    .bind(&user.id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(json!({
        "enabled": enabled,
        "accounts": accounts.into_iter().map(|(id, name, host, port, security, username, has_pw, en, interval, last, err)| json!({
            "id": id, "name": name, "host": host, "port": port, "security": security, "username": username, "has_password": has_pw,
            "enabled": en, "interval_min": interval, "last_check": last, "last_error": err,
            "rules": rules.iter().filter(|r| r.account_id == id).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "recent": recent.into_iter().map(|(account, subject, sender, status, docs, error, at, rule)| json!({
            "account_id": account, "subject": subject, "sender": sender, "status": status, "documents": docs, "error": error, "processed_at": at, "rule": rule,
        })).collect::<Vec<_>>(),
    })))
}

async fn require_enabled(state: &AppState) -> ApiResult<()> {
    if !crate::features::load(state).await.mail_import {
        return Err(bad("Der E-Mail-Import ist abgeschaltet (Einstellungen → Funktionen)"));
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct AccountBody {
    name: String,
    host: String,
    port: u16,
    security: String,
    username: String,
    /// leer = unverändert (beim Bearbeiten)
    password: Option<String>,
    enabled: bool,
    interval_min: i64,
}

fn check_account(b: &AccountBody) -> ApiResult<()> {
    let n = b.name.trim();
    if n.is_empty() || n.chars().count() > 60 {
        return Err(bad("Name: 1–60 Zeichen"));
    }
    // Zeilenumbrüche im Namen könnten im Protokoll fremde Meldungen vortäuschen
    if n.chars().any(char::is_control) || b.username.trim().chars().any(char::is_control) {
        return Err(bad("Name und Benutzername dürfen keine Zeilenumbrüche enthalten"));
    }
    let host = b.host.trim();
    if host.is_empty() || host.len() > 253 || !host.chars().all(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(c)) {
        return Err(bad("Ungültiger Server, z. B. imap.gmx.net"));
    }
    if b.port == 0 {
        return Err(bad("Ungültiger Port"));
    }
    if !["tls", "starttls"].contains(&b.security.as_str()) {
        return Err(bad("Unbekannte Verschlüsselung"));
    }
    if b.username.trim().is_empty() || b.username.len() > 200 {
        return Err(bad("Benutzername fehlt"));
    }
    if b.password.as_ref().is_some_and(|p| p.len() > 1000) {
        return Err(bad("Passwort zu lang"));
    }
    if !(5..=1440).contains(&b.interval_min) {
        return Err(bad("Abruf alle 5 bis 1440 Minuten"));
    }
    Ok(())
}

pub async fn create_account(State(state): State<AppState>, user: CurrentUser, Json(b): Json<AccountBody>) -> ApiResult<Json<Value>> {
    require_enabled(&state).await?;
    check_account(&b)?;
    let pw = b.password.as_deref().filter(|p| !p.is_empty()).ok_or_else(|| bad("Passwort fehlt"))?;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mail_accounts WHERE user_id = ?").bind(&user.id).fetch_one(&state.db).await?;
    if count >= 10 {
        return Err(bad("Höchstens 10 Postfächer pro Konto"));
    }
    let id = new_id();
    sqlx::query("INSERT INTO mail_accounts (id, user_id, name, host, port, security, username, password, enabled, interval_min, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(&id)
        .bind(&user.id)
        .bind(b.name.trim())
        .bind(b.host.trim())
        .bind(b.port as i64)
        .bind(&b.security)
        .bind(b.username.trim())
        .bind(state.vault.encrypt_str(pw)?)
        .bind(b.enabled)
        .bind(b.interval_min)
        .bind(now())
        .execute(&state.db)
        .await?;
    Ok(Json(json!({"id": id})))
}

async fn own_account(state: &AppState, user: &CurrentUser, id: &str) -> ApiResult<()> {
    let ok: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM mail_accounts WHERE id = ? AND user_id = ?)").bind(id).bind(&user.id).fetch_one(&state.db).await?;
    if ok { Ok(()) } else { Err(ApiError::NotFound) }
}

pub async fn update_account(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>, Json(b): Json<AccountBody>) -> ApiResult<Json<Value>> {
    own_account(&state, &user, &id).await?;
    check_account(&b)?;
    // Anderer Server oder Benutzer: Passwort neu eingeben. Sonst könnte jemand mit einer fremden
    // Sitzung das gespeicherte Passwort an einen eigenen Server schicken lassen.
    let old = load_account(&state, &id).await?;
    let moved = old.host != b.host.trim() || old.port != b.port as i64 || old.security != b.security || old.username != b.username.trim();
    if moved && b.password.as_deref().is_none_or(str::is_empty) {
        return Err(bad("Server oder Benutzername geändert – gib zur Sicherheit das Passwort des Postfachs noch einmal ein."));
    }
    // Alles in einem Schritt: Dazwischen dürfte ein Abruf das alte Passwort nicht zum neuen Server
    // tragen. Ohne neues Passwort nur, wenn der Server noch derselbe ist wie eben geprüft.
    let pw = b.password.as_deref().filter(|p| !p.is_empty()).map(|p| state.vault.encrypt_str(p)).transpose()?;
    let res = sqlx::query(
        "UPDATE mail_accounts SET name = ?, host = ?, port = ?, security = ?, username = ?, enabled = ?, interval_min = ?, last_error = '', password = COALESCE(?, password)
         WHERE id = ? AND (? OR (host = ? AND port = ? AND security = ? AND username = ?))",
    )
        .bind(b.name.trim())
        .bind(b.host.trim())
        .bind(b.port as i64)
        .bind(&b.security)
        .bind(b.username.trim())
        .bind(b.enabled)
        .bind(b.interval_min)
        .bind(&pw)
        .bind(&id)
        .bind(pw.is_some())
        .bind(&old.host)
        .bind(old.port)
        .bind(&old.security)
        .bind(&old.username)
        .execute(&state.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(bad("Das Postfach wurde gerade an anderer Stelle geändert. Lade die Seite neu."));
    }
    Ok(Json(json!({"ok": true})))
}

pub async fn delete_account(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    own_account(&state, &user, &id).await?;
    sqlx::query("DELETE FROM mail_accounts WHERE id = ?").bind(&id).execute(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

async fn load_account(state: &AppState, id: &str) -> anyhow::Result<Account> {
    Ok(sqlx::query_as("SELECT id, user_id, name, host, port, security, username, password FROM mail_accounts WHERE id = ?").bind(id).fetch_one(&state.db).await?)
}

/// Je Nutzer nur eine Prüfung oder Vorschau gleichzeitig, dazu eine Obergrenze für alle zusammen.
/// Kurz warten statt gleich ablehnen (z. B. Doppelklick).
async fn online(user: &str) -> ApiResult<(OwnedSemaphorePermit, SemaphorePermit<'static>)> {
    static USERS: Mutex<Option<HashMap<String, Arc<Semaphore>>>> = Mutex::new(None);
    let own = {
        let mut m = USERS.lock().unwrap_or_else(|e| e.into_inner());
        let m = m.get_or_insert_default();
        m.retain(|_, s| Arc::strong_count(s) > 1);
        m.entry(user.to_string()).or_insert_with(|| Arc::new(Semaphore::new(1))).clone()
    };
    let wait = async { Some((own.acquire_owned().await.ok()?, ONLINE_SLOTS.acquire().await.ok()?)) };
    tokio::time::timeout(Duration::from_secs(20), wait).await.ok().flatten().ok_or_else(|| bad("Es läuft schon eine Prüfung. Warte kurz und versuche es dann noch einmal."))
}

/// Verbindung prüfen und Ordner auflisten (für die Auswahl in den Regeln)
pub async fn test_account(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    require_enabled(&state).await?;
    own_account(&state, &user, &id).await?;
    let _online = online(&user.id).await?;
    let acc = load_account(&state, &id).await?;
    let result = tokio::time::timeout(Duration::from_secs(45), async {
        let mut s = connect(&state, &acc).await?;
        let folders = list_folders(&mut s).await?;
        bye(&mut s).await;
        anyhow::Ok(folders)
    })
    .await
    .unwrap_or_else(|_| Err(anyhow!("Der Mailserver antwortet nicht. Prüfe Server und Port (meist 993).")));
    match result {
        Ok(folders) => {
            sqlx::query("UPDATE mail_accounts SET last_error = '' WHERE id = ?").bind(&id).execute(&state.db).await?;
            Ok(Json(json!({"ok": true, "folders": folders})))
        }
        Err(e) => Err(bad(imap_plain(&e))),
    }
}

/// Vorschau: welche der neuesten E-Mails im Ordner würde die Regel übernehmen – und was genau?
/// Liest nur (BODY.PEEK), markiert nichts, legt nichts ab.
pub async fn preview_rule(State(state): State<AppState>, user: CurrentUser, Json(mut b): Json<RuleBody>) -> ApiResult<Json<Value>> {
    require_enabled(&state).await?;
    check_rule(&state, &user, &mut b).await?;
    let _online = online(&user.id).await?;
    let acc = load_account(&state, &b.account_id).await?;
    let rule = b.to_rule();
    let result = tokio::time::timeout(Duration::from_secs(90), async {
        let mut s = connect(&state, &acc).await?;
        let out = preview_in(&mut s, &rule).await;
        bye(&mut s).await;
        out
    })
    .await
    .unwrap_or_else(|_| Err(anyhow!("Die Vorschau hat zu lange gedauert. Versuche es noch einmal.")));
    match result {
        Ok(v) => Ok(Json(v)),
        Err(e) => Err(bad(imap_plain(&e))),
    }
}

const PREVIEW_MAILS: usize = 25;

/// Ordner öffnen und passende E-Mails suchen. Ergebnis: (UIDVALIDITY, UIDs)
async fn search(s: &mut Imap, rule: &Rule) -> anyhow::Result<(u32, Vec<u32>)> {
    use async_imap::error::Error;
    let mailbox = s.select(&rule.folder).await.map_err(|e| match e {
        Error::No(_) | Error::Bad(_) | Error::Validate(_) => anyhow!("Den Ordner „{}“ gibt es im Postfach nicht. Wähle den Ordner in der Regel neu aus.", rule.folder),
        e => {
            tracing::warn!("IMAP-Ordner: {}", log_text(&e));
            anyhow!("Der Mailserver antwortet nicht richtig. Versuche es später noch einmal.")
        }
    })?;
    forget(s);
    let mut query = Vec::new();
    if rule.only_unseen {
        query.push("UNSEEN".to_string());
    }
    if rule.max_age_days > 0 {
        let since = chrono::Utc::now().date_naive() - chrono::Duration::days(rule.max_age_days);
        query.push(format!("SINCE {}", imap_date(since)));
    }
    if query.is_empty() {
        query.push("ALL".into());
    }
    let uids = s.uid_search(query.join(" ")).await.context("Suche im Postfach fehlgeschlagen")?.into_iter().collect();
    forget(s);
    Ok((mailbox.uid_validity.unwrap_or(0), uids))
}

async fn preview_in(s: &mut Imap, rule: &Rule) -> anyhow::Result<Value> {
    let (_, mut uids) = search(s, rule).await?;
    let total = uids.len();
    uids.sort_unstable_by(|a, b| b.cmp(a)); // neueste zuerst
    uids.truncate(PREVIEW_MAILS);
    let mut mails = Vec::new();
    let (mut would, mut docs) = (0, 0);
    for uid in uids {
        let Some((header, size)) = fetch_header(s, uid).await? else { continue };
        let head = MessageParser::default().parse_headers(&header);
        let subject = head.as_ref().and_then(|m| m.subject()).unwrap_or("(ohne Betreff)").to_string();
        let from = addr_text(head.as_ref().and_then(|m| m.from()));
        let to = format!("{} {}", addr_text(head.as_ref().and_then(|m| m.to())), addr_text(head.as_ref().and_then(|m| m.cc())));
        let date = head.as_ref().and_then(|m| m.date()).map(|d| d.to_rfc3339()).unwrap_or_default();
        let mut entry = json!({"subject": cut(&subject, 500), "from": cut(&from, 500), "date": date, "files": [], "reason": ""});
        if let Some(r) = header_reason(rule, &from, &to, &subject) {
            entry["reason"] = json!(r);
        } else if size > MAX_MAIL_BYTES {
            entry["reason"] = json!("größer als 50 MB");
        } else {
            let Some((raw, _slot)) = fetch_body(s, uid, size, &PREVIEW_SLOTS).await? else { continue };
            if raw.len() > MAX_MAIL_BYTES as usize {
                entry["reason"] = json!("größer als 50 MB");
                mails.push(entry);
                continue;
            }
            match parse_mail(rule, raw).await {
                Ok(None) => entry["reason"] = json!("Text passt nicht"),
                Ok(Some((items, .., skipped))) if items.is_empty() => {
                    entry["reason"] = json!(if skipped.is_empty() { "keine passenden Anhänge".to_string() } else { format!("nicht übernommen: {}", skipped.join(", ")) })
                }
                Ok(Some((items, ..))) => {
                    would += 1;
                    docs += items.len();
                    entry["files"] = json!(items.iter().map(|i| json!({"name": i.name, "title": i.title, "size": i.data.len()})).collect::<Vec<_>>());
                }
                Err(e) => entry["reason"] = json!(item_plain(&e)),
            }
        }
        mails.push(entry);
    }
    Ok(json!({"total": total, "shown": mails.len(), "would": would, "documents": docs, "mails": mails}))
}

/// Sofort abrufen (statt auf den nächsten Durchlauf zu warten)
pub async fn run_now(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    require_enabled(&state).await?;
    own_account(&state, &user, &id).await?;
    sqlx::query("UPDATE mail_accounts SET last_check = NULL WHERE id = ?").bind(&id).execute(&state.db).await?;
    state.mail_wake.notify_one();
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct RuleBody {
    account_id: String,
    name: String,
    #[serde(default)]
    position: i64,
    enabled: bool,
    folder: String,
    max_age_days: i64,
    only_unseen: bool,
    #[serde(default)]
    filter_from: String,
    #[serde(default)]
    filter_to: String,
    #[serde(default)]
    filter_subject: String,
    #[serde(default)]
    filter_body: String,
    #[serde(default)]
    filter_filename: String,
    consume: String,
    space_id: String,
    title_from: String,
    correspondent_mode: String,
    correspondent_id: Option<String>,
    doc_type_id: Option<String>,
    storage_path_id: Option<String>,
    #[serde(default)]
    tag_ids: Vec<String>,
    action: String,
    #[serde(default)]
    action_folder: String,
    #[serde(default)]
    exclude_from: String,
    #[serde(default)]
    exclude_subject: String,
    #[serde(default = "all_types")]
    file_types: String,
}

fn all_types() -> String {
    "pdf,image,office".into()
}

impl RuleBody {
    /// Für die Vorschau: Regel so, wie sie gespeichert würde
    fn to_rule(&self) -> Rule {
        Rule {
            id: String::new(),
            account_id: self.account_id.clone(),
            name: self.name.clone(),
            position: 0,
            enabled: true,
            folder: self.folder.trim().to_string(),
            max_age_days: self.max_age_days,
            only_unseen: self.only_unseen,
            filter_from: self.filter_from.trim().to_string(),
            filter_to: self.filter_to.trim().to_string(),
            filter_subject: self.filter_subject.trim().to_string(),
            filter_body: self.filter_body.trim().to_string(),
            filter_filename: self.filter_filename.trim().to_string(),
            consume: self.consume.clone(),
            space_id: self.space_id.clone(),
            title_from: self.title_from.clone(),
            correspondent_mode: self.correspondent_mode.clone(),
            correspondent_id: None,
            doc_type_id: None,
            storage_path_id: None,
            tag_ids: String::new(),
            action: "none".into(),
            action_folder: String::new(),
            exclude_from: self.exclude_from.trim().to_string(),
            exclude_subject: self.exclude_subject.trim().to_string(),
            file_types: self.file_types.clone(),
        }
    }
}

async fn check_rule(state: &AppState, user: &CurrentUser, b: &mut RuleBody) -> ApiResult<()> {
    own_account(state, user, &b.account_id).await?;
    // Ablegen nur in Bereichen, in denen der Nutzer bearbeiten darf
    crate::auth::require_space(state, user, &b.space_id, crate::auth::Role::Editor).await?;
    let n = b.name.trim();
    if n.is_empty() || n.chars().count() > 60 {
        return Err(bad("Name: 1–60 Zeichen"));
    }
    if [n, b.folder.trim(), b.action_folder.trim()].iter().any(|s| s.chars().any(char::is_control)) {
        return Err(bad("Name und Ordner dürfen keine Zeilenumbrüche enthalten"));
    }
    if b.folder.trim().is_empty() || b.folder.len() > 200 || b.action_folder.len() > 200 {
        return Err(bad("Ordner ungültig"));
    }
    if !(0..=3650).contains(&b.max_age_days) {
        return Err(bad("Alter: 0 bis 3650 Tage"));
    }
    let types: Vec<&str> = b.file_types.split(',').map(str::trim).filter(|t| !t.is_empty()).collect();
    if types.iter().any(|t| !["pdf", "image", "office"].contains(t)) {
        return Err(bad("Unbekannter Dateityp"));
    }
    if types.is_empty() && b.consume == "attachments" {
        return Err(bad("Bitte mindestens einen Dateityp wählen"));
    }
    b.file_types = types.join(",");
    for f in [&b.filter_from, &b.filter_to, &b.filter_subject, &b.filter_body, &b.filter_filename, &b.exclude_from, &b.exclude_subject] {
        if f.len() > 500 {
            return Err(bad("Filter zu lang"));
        }
    }
    if !["attachments", "mail", "both"].contains(&b.consume.as_str())
        || !["subject", "filename"].contains(&b.title_from.as_str())
        || !["none", "sender", "fixed"].contains(&b.correspondent_mode.as_str())
        || !["none", "seen", "flag", "move", "delete"].contains(&b.action.as_str())
    {
        return Err(bad("Ungültige Auswahl"));
    }
    if b.action == "move" && b.action_folder.trim().is_empty() {
        return Err(bad("Bitte den Zielordner angeben"));
    }
    // Zuordnungen müssen zum Zielbereich gehören
    let belongs = |table: &'static str, id: Option<String>| {
        let db = state.db.clone();
        let space = b.space_id.clone();
        async move {
            match id.filter(|x| !x.is_empty()) {
                None => Ok::<_, ApiError>(None),
                Some(id) => {
                    let ok: bool = sqlx::query_scalar(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id = ? AND space_id = ?)")).bind(&id).bind(&space).fetch_one(&db).await?;
                    if ok { Ok(Some(id)) } else { Err(bad("Eine Zuordnung gehört nicht zum gewählten Bereich")) }
                }
            }
        }
    };
    b.correspondent_id = belongs("correspondents", b.correspondent_id.take()).await?;
    b.doc_type_id = belongs("doc_types", b.doc_type_id.take()).await?;
    b.storage_path_id = belongs("storage_paths", b.storage_path_id.take()).await?;
    if b.correspondent_mode == "fixed" && b.correspondent_id.is_none() {
        return Err(bad("Bitte einen Absender wählen"));
    }
    if b.tag_ids.len() > 20 {
        return Err(bad("Höchstens 20 Tags"));
    }
    for t in &b.tag_ids {
        belongs("tags", Some(t.clone())).await?;
    }
    Ok(())
}

pub async fn create_rule(State(state): State<AppState>, user: CurrentUser, Json(mut b): Json<RuleBody>) -> ApiResult<Json<Value>> {
    require_enabled(&state).await?;
    check_rule(&state, &user, &mut b).await?;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mail_rules WHERE account_id = ?").bind(&b.account_id).fetch_one(&state.db).await?;
    if count >= 30 {
        return Err(bad("Höchstens 30 Regeln pro Postfach"));
    }
    let id = new_id();
    sqlx::query("INSERT INTO mail_rules (id, account_id, name, created_at, position, space_id) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(&id)
        .bind(&b.account_id)
        .bind(b.name.trim())
        .bind(now())
        .bind(count)
        .bind(&b.space_id)
        .execute(&state.db)
        .await?;
    save_rule(&state, &id, &b).await?;
    Ok(Json(json!({"id": id})))
}

async fn save_rule(state: &AppState, id: &str, b: &RuleBody) -> ApiResult<()> {
    sqlx::query(
        "UPDATE mail_rules SET name = ?, enabled = ?, folder = ?, max_age_days = ?, only_unseen = ?, filter_from = ?, filter_to = ?, filter_subject = ?, filter_body = ?, filter_filename = ?,
         consume = ?, space_id = ?, title_from = ?, correspondent_mode = ?, correspondent_id = ?, doc_type_id = ?, storage_path_id = ?, tag_ids = ?, action = ?, action_folder = ?,
         exclude_from = ?, exclude_subject = ?, file_types = ? WHERE id = ?",
    )
    .bind(b.name.trim())
    .bind(b.enabled)
    .bind(b.folder.trim())
    .bind(b.max_age_days)
    .bind(b.only_unseen)
    .bind(b.filter_from.trim())
    .bind(b.filter_to.trim())
    .bind(b.filter_subject.trim())
    .bind(b.filter_body.trim())
    .bind(b.filter_filename.trim())
    .bind(&b.consume)
    .bind(&b.space_id)
    .bind(&b.title_from)
    .bind(&b.correspondent_mode)
    .bind(&b.correspondent_id)
    .bind(&b.doc_type_id)
    .bind(&b.storage_path_id)
    .bind(b.tag_ids.join(","))
    .bind(&b.action)
    .bind(b.action_folder.trim())
    .bind(b.exclude_from.trim())
    .bind(b.exclude_subject.trim())
    .bind(&b.file_types)
    .bind(id)
    .execute(&state.db)
    .await?;
    Ok(())
}

pub async fn update_rule(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>, Json(mut b): Json<RuleBody>) -> ApiResult<Json<Value>> {
    let account: Option<String> = sqlx::query_scalar("SELECT account_id FROM mail_rules WHERE id = ?").bind(&id).fetch_optional(&state.db).await?;
    let account = account.ok_or(ApiError::NotFound)?;
    own_account(&state, &user, &account).await?;
    // Regel bleibt beim Postfach
    b.account_id = account;
    check_rule(&state, &user, &mut b).await?;
    save_rule(&state, &id, &b).await?;
    sqlx::query("UPDATE mail_rules SET position = ? WHERE id = ?").bind(b.position).bind(&id).execute(&state.db).await?;
    // Filter geändert → übersprungene und fehlgeschlagene E-Mails noch einmal prüfen
    sqlx::query("DELETE FROM mail_processed WHERE rule_id = ? AND status <> 'done'").bind(&id).execute(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn delete_rule(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let account: Option<String> = sqlx::query_scalar("SELECT account_id FROM mail_rules WHERE id = ?").bind(&id).fetch_optional(&state.db).await?;
    own_account(&state, &user, &account.ok_or(ApiError::NotFound)?).await?;
    sqlx::query("DELETE FROM mail_rules WHERE id = ?").bind(&id).execute(&state.db).await?;
    sqlx::query("DELETE FROM mail_processed WHERE rule_id = ?").bind(&id).execute(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

// ---------------------------------------------------------------- Abruf im Hintergrund

pub async fn run(state: AppState) {
    tokio::time::sleep(Duration::from_secs(20)).await;
    loop {
        let f = crate::features::load(&state).await;
        if f.mail_import {
            let eco = crate::features::effective_power(&f) == "eco";
            if let Err(e) = tick(&state, eco).await {
                tracing::warn!("E-Mail-Import: {e:#}");
            }
        }
        tokio::select! {
            _ = state.mail_wake.notified() => {}
            _ = tokio::time::sleep(Duration::from_secs(60)) => {}
        }
    }
}

/// Nutzer, deren Postfächer gerade abgerufen werden
static BUSY: Mutex<Option<HashSet<String>>> = Mutex::new(None);

struct Busy(String);

impl Busy {
    fn new(user: &str) -> Option<Self> {
        BUSY.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(user.to_string()).then(|| Busy(user.to_string()))
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        if let Some(b) = BUSY.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            b.remove(&self.0);
        }
    }
}

/// Fällige Postfächer abrufen: je Nutzer nacheinander, verschiedene Nutzer nebeneinander – und ohne
/// auf das Ende zu warten. Ein Mailserver, der nicht antwortet, hält so nur seinen Besitzer auf.
async fn tick(state: &AppState, eco: bool) -> anyhow::Result<()> {
    let accounts: Vec<(String, String, i64, Option<String>)> = sqlx::query_as(
        "SELECT a.id, a.user_id, a.interval_min, a.last_check
         FROM mail_accounts a JOIN users u ON u.id = a.user_id
         WHERE a.enabled = 1 AND u.disabled = 0 AND EXISTS (SELECT 1 FROM mail_rules r WHERE r.account_id = a.id AND r.enabled = 1)
         ORDER BY a.last_check",
    )
    .fetch_all(&state.db)
    .await?;
    let now_t = chrono::Utc::now();
    let mut due: HashMap<String, Vec<String>> = HashMap::new();
    for (id, user, interval, last) in accounts {
        let interval = if eco { interval.max(15) } else { interval };
        if last
            .as_deref()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .is_none_or(|t| now_t.signed_duration_since(t).num_seconds() >= interval * 60 - 5)
        {
            due.entry(user).or_default().push(id);
        }
    }
    for (user, ids) in due {
        let Some(busy) = Busy::new(&user) else { continue };
        let state = state.clone();
        tokio::spawn(async move {
            let _busy = busy;
            for id in ids {
                if let Err(e) = check_mailbox(&state, &id).await {
                    tracing::warn!("E-Mail-Import: {e:#}");
                }
            }
        });
    }
    // Alte Einträge vergessen (die E-Mails sind dann ohnehin älter als jede sinnvolle Regel)
    sqlx::query("DELETE FROM mail_processed WHERE processed_at < ?").bind((now_t - chrono::Duration::days(400)).to_rfc3339()).execute(&state.db).await?;
    Ok(())
}

/// Ein Postfach abrufen und das Ergebnis vermerken
async fn check_mailbox(state: &AppState, id: &str) -> anyhow::Result<()> {
    let _slot = FETCH_SLOTS.acquire().await?;
    // Frisch laden: Bis es an der Reihe ist, kann es geändert, abgeschaltet oder gelöscht sein
    let acc: Option<Account> = sqlx::query_as(
        "SELECT a.id, a.user_id, a.host, a.port, a.security, a.username, a.password
         FROM mail_accounts a JOIN users u ON u.id = a.user_id WHERE a.id = ? AND a.enabled = 1 AND u.disabled = 0",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await?;
    let Some(acc) = acc else { return Ok(()) };
    let result = tokio::time::timeout(Duration::from_secs(600), fetch_account(state, &acc)).await.unwrap_or_else(|_| Err(anyhow!("Der Abruf hat zu lange gedauert – NexoraVault versucht es beim nächsten Mal wieder.")));
    let error = match &result {
        Ok(()) => String::new(),
        Err(e) => {
            // Kennung statt Name: Den Namen wählt der Nutzer, er könnte wie eine andere Meldung aussehen
            tracing::warn!("E-Mail-Import (Postfach {}): {}", acc.id, log_text(format!("{e:#}")));
            imap_plain(e)
        }
    };
    sqlx::query("UPDATE mail_accounts SET last_check = ?, last_error = ? WHERE id = ?").bind(now()).bind(error).bind(&acc.id).execute(&state.db).await?;
    Ok(())
}

/// Texte von Nutzern und Mailservern fürs Protokoll: gekürzt, ohne Zeilenumbrüche (sonst ließen sich
/// Meldungen fälschen, auf die z. B. fail2ban reagiert) und ohne den Wortlaut der Anmelde-Meldung
fn log_text(s: impl std::fmt::Display) -> String {
    let short: String = s.to_string().chars().take(500).collect();
    format!("{:?}", short.replace("fehlgeschlagen von", "fehlgeschlagen (von)"))
}

/// Erste `n` Zeichen, einzeilig
fn cut(s: &str, n: usize) -> String {
    one_line(&s.chars().take(n).collect::<String>())
}

async fn fetch_account(state: &AppState, acc: &Account) -> anyhow::Result<()> {
    let rules: Vec<Rule> = sqlx::query_as(&format!("SELECT {RULE_COLS} FROM mail_rules WHERE account_id = ? AND enabled = 1 ORDER BY position, created_at")).bind(&acc.id).fetch_all(&state.db).await?;
    if rules.is_empty() {
        return Ok(());
    }
    let mut session = connect(state, acc).await?;
    let mut errors = Vec::new();
    for rule in &rules {
        if let Err(e) = run_rule(state, &mut session, acc, rule).await {
            errors.push(cut(&format!("Regel „{}“: {e:#}", rule.name), 300));
        }
    }
    bye(&mut session).await;
    if errors.is_empty() { Ok(()) } else { Err(anyhow!(errors.join(" · "))) }
}

// ---------------------------------------------------------------- IMAP

fn tls() -> TlsConnector {
    static CFG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    let cfg = CFG.get_or_init(|| {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        // Eigener Mailserver mit eigener Zertifizierungsstelle (z. B. im Heimnetz): NV_MAIL_CA_FILE=/pfad/ca.pem
        if let Some(path) = std::env::var_os("NV_MAIL_CA_FILE") {
            match std::fs::read_to_string(&path) {
                Ok(pem) => {
                    let mut n = 0;
                    for der in pem_certs(&pem) {
                        if roots.add(rustls::pki_types::CertificateDer::from(der)).is_ok() {
                            n += 1;
                        }
                    }
                    tracing::info!("E-Mail-Import: {n} zusätzliche Zertifikate aus {} vertraut", std::path::Path::new(&path).display());
                }
                Err(e) => tracing::warn!("NV_MAIL_CA_FILE nicht lesbar: {e}"),
            }
        }
        let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("TLS-Versionen")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Arc::new(cfg)
    });
    TlsConnector::from(cfg.clone())
}

/// Zertifikate aus einer PEM-Datei
fn pem_certs(pem: &str) -> Vec<Vec<u8>> {
    use base64::Engine;
    let mut out = Vec::new();
    let mut rest = pem;
    while let Some(start) = rest.find("-----BEGIN CERTIFICATE-----") {
        let body = &rest[start + 27..];
        let Some(end) = body.find("-----END CERTIFICATE-----") else { break };
        let b64: String = body[..end].chars().filter(|c| !c.is_whitespace()).collect();
        if let Ok(der) = base64::engine::general_purpose::STANDARD.decode(b64) {
            out.push(der);
        }
        rest = &body[end..];
    }
    out
}

/// Öffentlich erreichbare Adresse? (Nicht-Admins dürfen keine Geräte im Heimnetz ansprechen)
/// Öffentlich erreichbar (dieselbe Prüfung wie beim Paperless-Import)
#[allow(dead_code)]
pub fn is_public(ip: IpAddr) -> bool {
    crate::net::check_ip(ip, false).is_ok()
}

async fn connect(state: &AppState, acc: &Account) -> anyhow::Result<Imap> {
    let is_admin: bool = sqlx::query_scalar("SELECT is_admin FROM users WHERE id = ?").bind(&acc.user_id).fetch_one(&state.db).await?;
    let host = acc.host.trim_start_matches('[').trim_end_matches(']').to_string();
    // Wer kein Administrator ist, erfährt nicht, warum ein Server nicht geht: Unterschiedliche Texte
    // würden verraten, welche Namen es im internen Netz gibt. Der Grund steht im Protokoll.
    let refuse = |why: String, admin_text: String| {
        tracing::warn!("Mailserver {host:?}: {}", log_text(why));
        if is_admin {
            anyhow!(admin_text)
        } else {
            anyhow!("Diesen Mailserver gibt es nicht oder er ist nicht erlaubt. Prüfe den Servernamen (z. B. imap.gmx.net). Server im Heimnetz kann nur ein Administrator eintragen.")
        }
    };
    let unknown = || format!("Den Mailserver „{host}“ gibt es nicht. Prüfe den Servernamen (z. B. imap.gmx.net).");
    let addrs: Vec<std::net::SocketAddr> = match tokio::time::timeout(Duration::from_secs(15), tokio::net::lookup_host((host.as_str(), acc.port as u16))).await {
        Ok(Ok(a)) => a.collect(),
        Ok(Err(e)) => return Err(refuse(e.to_string(), unknown())),
        Err(_) => return Err(refuse("Namensauflösung dauert zu lange".into(), unknown())),
    };
    if addrs.is_empty() {
        return Err(refuse("keine Adresse".into(), unknown()));
    }
    // Auch für Administratoren nie: Cloud-Metadaten, Link-Local, Multicast …
    if let Some(e) = addrs.iter().find_map(|a| crate::net::check_ip(a.ip(), true).err()) {
        return Err(refuse(e, "Dieser Mailserver ist aus Sicherheitsgründen nicht erlaubt.".into()));
    }
    if !is_admin && crate::net::check_addrs(&addrs, false, &[143, 993]).await.is_err() {
        return Err(refuse("Adresse im eigenen Netz".into(), String::new()));
    }
    let port = acc.port;
    let tcp = tokio::time::timeout(Duration::from_secs(20), TcpStream::connect(&addrs[..]))
        .await
        .map_err(|_| anyhow!("Der Mailserver antwortet nicht. Prüfe Server und Port (meist 993)."))?
        .map_err(|e| {
            tracing::warn!("IMAP {host}:{port}: {e}");
            anyhow!("Der Mailserver nimmt keine Verbindung an. Prüfe Server und Port (meist 993).")
        })?;
    let name = rustls::pki_types::ServerName::try_from(host.clone()).map_err(|_| anyhow!("Der Servername ist ungültig. Prüfe ihn (z. B. imap.gmx.net)."))?;
    let tls_failed = |e: std::io::Error| {
        tracing::warn!("IMAP-TLS {host}:{port}: {}", log_text(e));
        anyhow!("Keine sichere Verbindung möglich. Prüfe Port und Verschlüsselung (meist Port 993 mit „SSL/TLS“).")
    };
    let client = if acc.security == "tls" {
        let stream = tokio::time::timeout(Duration::from_secs(20), tls().connect(name, tcp)).await.map_err(|_| anyhow!("Der Mailserver antwortet nicht. Prüfe Port und Verschlüsselung (meist Port 993 mit „SSL/TLS“)."))?.map_err(tls_failed)?;
        let mut client = Client::new(Limited::new(stream));
        greeting(&mut client).await?;
        client
    } else {
        let mut plain = Client::new(Limited::new(tcp));
        greeting(&mut plain).await?;
        plain.run_command_and_check_ok("STARTTLS", None).await.map_err(|_| anyhow!("Der Mailserver kann auf diesem Port nicht verschlüsseln. Nimm Port 993 mit „SSL/TLS“."))?;
        let tcp = plain.into_inner().into_inner();
        let stream = tokio::time::timeout(Duration::from_secs(20), tls().connect(name, tcp)).await.map_err(|_| anyhow!("Der Mailserver antwortet nicht. Prüfe Port und Verschlüsselung."))?.map_err(tls_failed)?;
        Client::new(Limited::new(stream))
    };
    let password = state.vault.decrypt_str(&acc.password).map_err(|_| anyhow!("Das gespeicherte Passwort ist nicht lesbar – bitte das Passwort neu eingeben."))?;
    let session = tokio::time::timeout(Duration::from_secs(30), client.login(&acc.username, &password))
        .await
        .map_err(|_| anyhow!("Der Mailserver antwortet bei der Anmeldung nicht. Versuche es später noch einmal."))?
        .map_err(|(e, _)| {
            tracing::warn!("IMAP-Anmeldung {host}: {}", log_text(e));
            anyhow!("Anmeldung abgelehnt: Benutzername oder Passwort stimmt nicht. Bei Gmail, GMX, Web.de und Outlook brauchst du meist ein App-Passwort.")
        })?;
    Ok(session)
}

async fn greeting<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + std::fmt::Debug + Send>(c: &mut Client<T>) -> anyhow::Result<()> {
    match tokio::time::timeout(Duration::from_secs(20), c.read_response()).await {
        Ok(Some(Ok(_))) => Ok(()),
        Ok(Some(Err(e))) => {
            tracing::warn!("IMAP-Begrüßung: {}", log_text(e));
            Err(anyhow!("Der Mailserver antwortet nicht richtig. Prüfe Server und Port (meist 993)."))
        }
        _ => Err(anyhow!("Der Mailserver antwortet nicht. Prüfe Server und Port (meist 993).")),
    }
}

/// Unaufgeforderte Meldungen des Servers verwerfen – die Bibliothek hebt sonst bis zu 100 davon auf
fn forget(s: &mut Imap) {
    while s.unsolicited_responses.try_recv().is_ok() {}
}

/// Abmelden, ohne auf einen trägen Server zu warten
async fn bye(s: &mut Imap) {
    let _ = tokio::time::timeout(Duration::from_secs(5), s.logout()).await;
}

/// Mehr Ordner zeigt die Auswahl nicht an
const MAX_FOLDERS: usize = 5000;

async fn list_folders(s: &mut Imap) -> anyhow::Result<Vec<String>> {
    let mut out = Vec::new();
    {
        let mut stream = s.list(None, Some("*")).await?;
        while let Some(n) = stream.next().await {
            let n = n?;
            if n.name().len() <= 1000 && out.len() < MAX_FOLDERS {
                out.push(n.name().to_string());
            }
        }
    }
    out.sort_by_key(|n| (n != "INBOX", n.to_lowercase()));
    Ok(out)
}

/// `SINCE 01-Jan-2025` (IMAP-Datumsformat, englische Monatsnamen)
fn imap_date(d: chrono::NaiveDate) -> String {
    const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    use chrono::Datelike;
    format!("{:02}-{}-{}", d.day(), M[d.month0() as usize], d.year())
}

/// Kopfzeilen gegen die Regel prüfen (Absender, Empfänger, Betreff, Ausschlüsse)
fn header_matches(rule: &Rule, from: &str, to: &str, subject: &str) -> bool {
    header_reason(rule, from, to, subject).is_none()
}

/// Warum eine E-Mail nicht passt (für die Vorschau); `None` = passt
fn header_reason(rule: &Rule, from: &str, to: &str, subject: &str) -> Option<&'static str> {
    if !matches_any(&rule.filter_from, from) {
        Some("Absender passt nicht")
    } else if !matches_any(&rule.filter_to, to) {
        Some("Empfänger passt nicht")
    } else if !matches_any(&rule.filter_subject, subject) {
        Some("Betreff passt nicht")
    } else if !rule.exclude_from.trim().is_empty() && matches_any(&rule.exclude_from, from) {
        Some("Absender ausgeschlossen")
    } else if !rule.exclude_subject.trim().is_empty() && matches_any(&rule.exclude_subject, subject) {
        Some("Betreff ausgeschlossen")
    } else {
        None
    }
}

/// Gehört der Anhang zu den gewählten Dateitypen? (pdf, image, office)
fn type_allowed(types: &str, mime: &str) -> bool {
    let kind = if mime == "application/pdf" {
        "pdf"
    } else if mime.starts_with("image/") {
        "image"
    } else {
        "office"
    };
    types.split(',').any(|t| t.trim() == kind)
}

/// Filter: Komma-getrennte Alternativen, Groß-/Kleinschreibung egal. Leer = passt immer.
fn matches_any(filter: &str, text: &str) -> bool {
    let f = filter.trim();
    if f.is_empty() {
        return true;
    }
    let t = text.to_lowercase();
    f.split(',').map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()).any(|x| t.contains(&x))
}

/// Dateinamen-Muster wie `*.pdf, rechnung*` (Komma = oder)
fn glob_any(patterns: &str, name: &str) -> bool {
    let p = patterns.trim();
    if p.is_empty() {
        return true;
    }
    let name = name.to_lowercase();
    p.split(',').map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()).any(|pat| glob(&pat, &name))
}

fn glob(pat: &str, s: &str) -> bool {
    let (p, s): (Vec<char>, Vec<char>) = (pat.chars().collect(), s.chars().collect());
    let (mut pi, mut si, mut star, mut mark) = (0, 0, None, 0);
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if let Some(st) = star {
            pi = st + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Dateitypen, die als Anhang übernommen werden
pub fn consumable(mime: &str) -> bool {
    matches!(
        mime,
        "application/pdf"
            | "image/jpeg"
            | "image/png"
            | "image/tiff"
            | "image/webp"
            | "application/msword"
            | "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            | "application/vnd.oasis.opendocument.text"
            | "application/vnd.ms-excel"
            | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
            | "application/vnd.oasis.opendocument.spreadsheet"
    )
}

fn addr_text(a: Option<&mail_parser::Address>) -> String {
    a.map(|a| {
        a.iter()
            .map(|x| match (x.name(), x.address()) {
                (Some(n), Some(ad)) => format!("{n} <{ad}>"),
                (None, Some(ad)) => ad.to_string(),
                (Some(n), None) => n.to_string(),
                _ => String::new(),
            })
            .collect::<Vec<_>>()
            .join(", ")
    })
    .unwrap_or_default()
}

async fn record(state: &AppState, acc: &str, rule: &str, key: &str, subject: &str, sender: &str, status: &str, docs: i64, error: &str) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO mail_processed (account_id, rule_id, msg_key, subject, sender, status, documents, error, processed_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (account_id, rule_id, msg_key) DO UPDATE SET status = excluded.status, documents = excluded.documents, error = excluded.error,
             processed_at = excluded.processed_at, attempts = mail_processed.attempts + 1",
    )
    .bind(acc)
    .bind(rule)
    .bind(key)
    .bind(subject.chars().take(200).collect::<String>())
    .bind(sender.chars().take(200).collect::<String>())
    .bind(status)
    .bind(docs)
    .bind(error.chars().take(500).collect::<String>())
    .bind(now())
    .execute(&state.db)
    .await?;
    Ok(())
}

/// Ein Dokument, das aus einer E-Mail entsteht
struct Item {
    name: String,
    data: Vec<u8>,
    title: String,
}

/// Kopfzeilen und Größe einer E-Mail; `None` = gibt es nicht mehr
async fn fetch_header(s: &mut Imap, uid: u32) -> anyhow::Result<Option<(Vec<u8>, u32)>> {
    let mut stream = s.uid_fetch(uid.to_string(), "(UID RFC822.SIZE BODY.PEEK[HEADER])").await?;
    let mut found = None;
    while let Some(f) = stream.next().await {
        let f = f?;
        if f.uid == Some(uid) || found.is_none() {
            found = Some((f.header().map(|h| h[..h.len().min(MAX_HEADER)].to_vec()).unwrap_or_default(), f.size.unwrap_or(0)));
        }
    }
    drop(stream);
    forget(s);
    Ok(found)
}

/// Ganze E-Mail, ohne sie als gelesen zu markieren. Mehr als 50 MB werden nicht geholt: Dann ist das
/// Ergebnis länger als `MAX_MAIL_BYTES`. Der Platz aus `slots` gilt, solange die E-Mail im Speicher ist.
async fn fetch_body(s: &mut Imap, uid: u32, size: u32, slots: &'static Semaphore) -> anyhow::Result<Option<(Vec<u8>, Option<SemaphorePermit<'static>>)>> {
    let Some(mut raw) = fetch_chunk(s, uid, 0).await? else { return Ok(None) };
    // Ein kurzes Stück ist das Ende – außer der Server hat eine größere E-Mail angekündigt
    let more = |have: usize, last: usize| last > 0 && have <= MAX_MAIL_BYTES as usize && (last >= CHUNK || have < size as usize);
    let mut last = raw.len();
    // Auf den Platz warten zählt nicht als langsamer Mailserver
    let slot = if more(raw.len(), last) { Some(slots.acquire().await?) } else { None };
    let rest = async {
        while more(raw.len(), last) {
            let Some(part) = fetch_chunk(s, uid, raw.len()).await? else {
                // Ein abgelehnter Teilabruf (NO/BAD, z. B. überlastet) sieht genauso aus wie „nichts mehr da“.
                // Nach einem vollen Stück fehlt dann sehr wahrscheinlich der Rest: lieber noch einmal
                // versuchen, als eine halbe E-Mail abzulegen und das Original zu löschen.
                if last >= CHUNK && raw.len() != size as usize {
                    bail!("Der Mailserver hat die E-Mail nur teilweise geliefert");
                }
                break;
            };
            // Server, die den Anfang nicht beachten, schicken dieselbe E-Mail noch einmal
            if part == raw {
                break;
            }
            last = part.len();
            raw.extend_from_slice(&part);
        }
        anyhow::Ok(())
    };
    tokio::time::timeout(BODY_TIME, rest).await.map_err(|_| anyhow!("E-Mail kommt zu langsam"))??;
    Ok(Some((raw, slot)))
}

async fn fetch_chunk(s: &mut Imap, uid: u32, from: usize) -> anyhow::Result<Option<Vec<u8>>> {
    let mut stream = s.uid_fetch(uid.to_string(), format!("(UID BODY.PEEK[]<{from}.{CHUNK}>)")).await?;
    let mut raw = None;
    while let Some(f) = stream.next().await {
        if let Some(b) = f?.body() {
            raw = Some(b.to_vec());
        }
    }
    drop(stream);
    forget(s);
    Ok(raw)
}

/// Darf der Besitzer des Postfachs in diesem Bereich (noch) ablegen? Der Mailserver bestimmt, wie lange
/// ein Abruf dauert – deshalb vor jeder Ablage neu fragen.
async fn may_file(state: &AppState, space: &str, user: &str) -> anyhow::Result<()> {
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM space_members m JOIN users u ON u.id = m.user_id WHERE m.space_id = ? AND m.user_id = ? AND m.role IN ('owner', 'editor') AND u.disabled = 0)",
    )
    .bind(space)
    .bind(user)
    .fetch_one(&state.db)
    .await?;
    if !ok {
        bail!("Keine Bearbeitungsrechte mehr im Zielbereich");
    }
    Ok(())
}

async fn run_rule(state: &AppState, s: &mut Imap, acc: &Account, rule: &Rule) -> anyhow::Result<()> {
    may_file(state, &rule.space_id, &acc.user_id).await?;
    let (validity, uids) = search(s, rule).await?;
    let prefix = format!("{}:{validity}:", rule.folder);
    let done: HashSet<String> = sqlx::query_scalar("SELECT msg_key FROM mail_processed WHERE account_id = ? AND rule_id = ? AND (status <> 'failed' OR attempts >= 3)")
        .bind(&acc.id)
        .bind(&rule.id)
        .fetch_all(&state.db)
        .await?
        .into_iter()
        .collect();
    let mut todo: Vec<u32> = uids.into_iter().filter(|u| !done.contains(&format!("{prefix}{u}"))).collect();
    todo.sort_unstable();
    todo.truncate(BATCH);
    let tags: Vec<String> = rule.tag_ids.split(',').filter(|t| !t.is_empty()).map(str::to_string).collect();

    for uid in todo {
        let key = format!("{prefix}{uid}");
        // 1. Nur Kopfzeilen und Größe
        let (header, size) = match fetch_header(s, uid).await {
            Ok(Some(x)) => x,
            Ok(None) => continue, // inzwischen gelöscht
            Err(e) => {
                // Eine E-Mail, die der Server nicht richtig ausliefert, darf nicht jeden Abruf
                // blockieren: Fehlversuch merken – nach dreien wird sie übersprungen.
                record(state, &acc.id, &rule.id, &key, "(nicht lesbar)", "", "failed", 0, "Der Mailserver liefert diese E-Mail nicht richtig aus.").await?;
                return Err(e);
            }
        };
        let head = MessageParser::default().parse_headers(&header);
        let subject = head.as_ref().and_then(|m| m.subject()).unwrap_or("(ohne Betreff)").to_string();
        let from = addr_text(head.as_ref().and_then(|m| m.from()));
        let to = format!("{} {}", addr_text(head.as_ref().and_then(|m| m.to())), addr_text(head.as_ref().and_then(|m| m.cc())));
        if !header_matches(rule, &from, &to, &subject) {
            record(state, &acc.id, &rule.id, &key, &subject, &from, "skipped", 0, "").await?;
            continue;
        }
        if size > MAX_MAIL_BYTES {
            record(state, &acc.id, &rule.id, &key, &subject, &from, "failed", 0, "E-Mail größer als 50 MB").await?;
            sqlx::query("UPDATE mail_processed SET attempts = 3 WHERE account_id = ? AND rule_id = ? AND msg_key = ?").bind(&acc.id).bind(&rule.id).bind(&key).execute(&state.db).await?;
            continue;
        }
        may_file(state, &rule.space_id, &acc.user_id).await?;
        // 2. Ganze E-Mail (ohne sie als gelesen zu markieren)
        let (raw, slot) = match fetch_body(s, uid, size, &IMPORT_SLOTS).await {
            Ok(Some(r)) => r,
            Ok(None) => continue,
            Err(e) => {
                record(state, &acc.id, &rule.id, &key, &subject, &from, "failed", 0, "Der Mailserver liefert diese E-Mail nicht richtig aus.").await?;
                return Err(e);
            }
        };
        if raw.len() > MAX_MAIL_BYTES as usize {
            record(state, &acc.id, &rule.id, &key, &subject, &from, "failed", 0, "E-Mail größer als 50 MB").await?;
            sqlx::query("UPDATE mail_processed SET attempts = 3 WHERE account_id = ? AND rule_id = ? AND msg_key = ?").bind(&acc.id).bind(&rule.id).bind(&key).execute(&state.db).await?;
            continue;
        }
        // Versuch VOR dem Zerlegen merken: Sollte eine E-Mail den Dienst zum Absturz bringen, wird sie
        // nach drei Versuchen übersprungen, statt ihn nach jedem Neustart wieder abzuschießen.
        record(state, &acc.id, &rule.id, &key, &subject, &from, "failed", 0, "Verarbeitung abgebrochen").await?;
        let outcome = consume(state, acc, rule, &tags, raw).await;
        drop(slot);
        match outcome {
            Ok(None) => {
                record(state, &acc.id, &rule.id, &key, &subject, &from, "skipped", 0, "").await?;
            }
            Ok(Some(o)) => {
                record(state, &acc.id, &rule.id, &key, &subject, &from, "done", o.created, &o.note()).await?;
                // Auch wenn alles schon da war (z. B. nach einem Abbruch), gehört die E-Mail aufgeräumt.
                // Gelöscht wird sie aber nie, solange ein Anhang nicht übernommen werden konnte.
                let lossy = rule.action == "delete" && !o.skipped.is_empty();
                if o.created + o.duplicates > 0 && !lossy {
                    if let Err(e) = after(s, rule, uid).await {
                        tracing::warn!("E-Mail-Import: Aktion nach dem Abholen fehlgeschlagen: {}", log_text(format!("{e:#}")));
                    }
                }
            }
            Err(e) => {
                // (der Versuch ist oben schon gezählt)
                sqlx::query("UPDATE mail_processed SET error = ? WHERE account_id = ? AND rule_id = ? AND msg_key = ?").bind(item_plain(&e)).bind(&acc.id).bind(&rule.id).bind(&key).execute(&state.db).await?;
            }
        }
    }
    Ok(())
}

/// (Dokumente, Hinweis, Absender, Absendername, nicht übernommene Anhänge)
type Parsed = (Vec<Item>, String, String, Option<String>, Vec<String>);

/// Kopf der Ergebnisdatei des Hilfsprozesses; dahinter die Dateien hintereinander
#[derive(Serialize, Deserialize)]
struct Job {
    /// (Dateiname, Titel, Größe)
    items: Vec<(String, String, usize)>,
    note: String,
    from: String,
    sender: Option<String>,
    skipped: Vec<String>,
}

pub const MAILJOB_ARG: &str = "__mailjob";

/// Läuft im eigenen Prozess: `<regel> <e-mail> <ausgabe>`. Rückgabe 3 = verständliche Meldung auf stderr.
pub fn mailjob_main(args: &[String]) -> i32 {
    use std::io::Write;
    let [rule, input, out] = args else { return 2 };
    let (Ok(rule), Ok(raw)) = (std::fs::read(rule), std::fs::read(input)) else { return 2 };
    let Ok(rule) = serde_json::from_slice::<Rule>(&rule) else { return 2 };
    let parsed = match parse_items(&rule, &raw) {
        Ok(p) => p,
        Err(e) => {
            eprint!("{e}");
            return 3;
        }
    };
    let (items, job) = match parsed {
        None => (vec![], None),
        Some((items, note, from, sender, skipped)) => {
            let list = items.iter().map(|i| (i.name.clone(), i.title.clone(), i.data.len())).collect();
            (items, Some(Job { items: list, note, from, sender, skipped }))
        }
    };
    let write = || {
        let head = serde_json::to_vec(&job)?;
        let mut f = std::fs::File::create(out)?;
        f.write_all(&(head.len() as u64).to_le_bytes())?;
        f.write_all(&head)?;
        items.iter().try_for_each(|i| f.write_all(&i.data))
    };
    i32::from(write().is_err()) * 2
}

/// Ergebnisdatei des Hilfsprozesses lesen
fn read_job(mut f: impl std::io::Read) -> anyhow::Result<Option<Parsed>> {
    use std::io::Read;
    let mut len = [0u8; 8];
    f.read_exact(&mut len)?;
    let mut head = Vec::new();
    (&mut f).take(u64::from_le_bytes(len)).read_to_end(&mut head)?;
    let Some(job) = serde_json::from_slice::<Option<Job>>(&head)? else { return Ok(None) };
    let mut items = Vec::with_capacity(job.items.len());
    for (name, title, size) in job.items {
        let mut data = vec![0; size];
        f.read_exact(&mut data)?;
        items.push(Item { name, data, title });
    }
    Ok(Some((items, job.note, job.from, job.sender, job.skipped)))
}

/// E-Mail im Hilfsprozess mit Speichergrenze zerlegen (wie beim PDF-Auslesen): Tausendfach ineinander
/// verschachtelte E-Mails sprengen beim Lesen Stapel- oder Arbeitsspeicher. Das trifft dann nur den
/// Hilfsprozess, nicht den Dienst.
async fn parse_mail(rule: &Rule, raw: Vec<u8>) -> anyhow::Result<Option<Parsed>> {
    static SLOTS: Semaphore = Semaphore::const_new(2);
    const FAILED: &str = "Die E-Mail ist zu aufwendig aufgebaut oder beschädigt.";
    let _slot = SLOTS.acquire().await?;
    if cfg!(test) {
        // Im Test ist „das eigene Programm“ das Testprogramm
        let rule = rule.clone();
        return tokio::task::spawn_blocking(move || parse_items(&rule, &raw)).await?;
    }
    let dir = tempfile::Builder::new().prefix("nexoravault-").tempdir()?;
    let p = |n: &str| dir.path().join(n);
    tokio::fs::write(p("rule"), serde_json::to_vec(rule)?).await?;
    tokio::fs::write(p("in"), &raw).await?;
    drop(raw);
    let mut cmd = crate::process::tool(&std::env::current_exe()?.to_string_lossy(), dir.path(), 512);
    cmd.arg(MAILJOB_ARG).arg(p("rule")).arg(p("in")).arg(p("out"));
    let o = match crate::process::output_group(cmd, dir.path(), Duration::from_secs(120)).await {
        Ok(o) => o,
        Err(e) => {
            tracing::warn!("E-Mail-Hilfsprozess: {e:#}");
            bail!(FAILED)
        }
    };
    match o.code {
        Some(0) => {
            let out = p("out");
            tokio::task::spawn_blocking(move || read_job(std::io::BufReader::new(std::fs::File::open(out)?))).await?
        }
        Some(3) => bail!(o.stderr.chars().take(400).collect::<String>()),
        _ => {
            tracing::warn!("E-Mail-Hilfsprozess abgebrochen: {:?}", o.code);
            bail!(FAILED)
        }
    }
}

/// Was eine einzelne E-Mail höchstens ergeben darf – für alle Anhänge, ZIPs und weitergeleiteten
/// E-Mails zusammen. Sonst würden viele kleine ZIPs den Arbeitsspeicher füllen.
struct Budget {
    files: usize,
    bytes: u64,
}

impl Default for Budget {
    fn default() -> Self {
        Budget { files: 100, bytes: 100 * 1024 * 1024 }
    }
}

/// Anhänge einsammeln – auch aus weitergeleiteten E-Mails („als Anhang weiterleiten“) und ZIPs.
/// Was nicht übernommen wird, landet mit Grund in `skipped`, damit nichts still verloren geht.
fn collect_attachments(msg: &mail_parser::Message, rule: &Rule, depth: usize, left: &mut Budget, items: &mut Vec<Item>, skipped: &mut Vec<String>) {
    for part in msg.attachments() {
        if let Some(inner) = part.message() {
            if depth < 4 {
                collect_attachments(inner, rule, depth + 1, left, items, skipped);
            } else {
                skipped.push("weitergeleitete E-Mail (zu tief verschachtelt)".into());
            }
            continue;
        }
        if left.files == 0 {
            if !skipped.iter().any(|s| s == TOO_MANY) {
                skipped.push(TOO_MANY.into());
            }
            return;
        }
        let data = part.contents();
        // Manche Programme schicken PDFs ohne Dateinamen
        let name = match part.attachment_name() {
            Some(n) => crate::documents::clean_filename(n),
            None if data.starts_with(b"%PDF") => "Anhang.pdf".into(),
            None => continue, // eingebettete Bilder, Textteile
        };
        if data.starts_with(b"PK") && name.to_lowercase().ends_with(".zip") {
            match unzip(data, left) {
                Ok(files) => files.into_iter().for_each(|(n, d)| take(rule, n, d, items, skipped)),
                Err(e) => skipped.push(format!("{name} ({e})")),
            }
        } else {
            left.files -= 1;
            take(rule, name, data.to_vec(), items, skipped);
        }
    }
}

const TOO_MANY: &str = "weitere Anhänge (höchstens 100 Dateien je E-Mail)";

/// Einen Anhang übernehmen, wenn Typ und Name zur Regel passen
fn take(rule: &Rule, name: String, data: Vec<u8>, items: &mut Vec<Item>, skipped: &mut Vec<String>) {
    let mime = guess_mime(&name, &data);
    let explicit = !rule.filter_filename.trim().is_empty();
    if !consumable(&mime) {
        // Signaturen, Visitenkarten und Termine sind keine Dokumente – darüber nicht meckern
        if !["p7s", "asc", "vcf", "ics", "gif", "svg", "htm", "html"].iter().any(|e| name.to_lowercase().ends_with(&format!(".{e}"))) {
            skipped.push(format!("{name} (Dateityp nicht unterstützt)"));
        }
    } else if !type_allowed(&rule.file_types, &mime) || !glob_any(&rule.filter_filename, &name) || (mime.starts_with("image/") && data.len() < MIN_IMAGE_BYTES && !explicit) {
        // von der Regel ausgeschlossen, oder Logo/Signaturbild
    } else {
        items.push(Item { name, data, title: String::new() });
    }
}

/// Das ZIP-Verzeichnis landet vor jeder Prüfung komplett im Speicher (je Eintrag gut 200 Bytes, je
/// Zusatzfeld 48). Deshalb vorher alle möglichen Einträge zählen – egal, welches Verzeichnis die
/// Bibliothek am Ende nimmt. Großzügig, denn auch unkomprimiert enthaltene ZIPs zählen mit.
fn zip_sane(data: &[u8]) -> bool {
    let (mut entries, mut extra, mut i) = (0u32, 0usize, 0);
    while let Some(p) = data[i..].iter().position(|b| *b == b'P') {
        i += p;
        if data[i..].starts_with(b"PK\x01\x02") {
            entries += 1;
            extra += data.get(i + 30..i + 32).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]) as usize);
            if entries > 50_000 || extra > 4 * 1024 * 1024 {
                return false;
            }
        }
        i += 1;
    }
    true
}

/// Dateien aus einem ZIP-Anhang: nur im Speicher, mit festen Grenzen (gegen „ZIP-Bomben“).
fn unzip(data: &[u8], left: &mut Budget) -> Result<Vec<(String, Vec<u8>)>, &'static str> {
    use std::io::Read;
    if !zip_sane(data) {
        return Err("zu viele Dateien");
    }
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|_| "ZIP nicht lesbar")?;
    if zip.len() > left.files {
        return Err("zu viele Dateien");
    }
    left.files -= zip.len();
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let f = zip.by_index(i).map_err(|_| "ZIP mit Passwort oder beschädigt")?;
        let name = f.name().map_err(|_| "ZIP mit ungültigen Dateinamen")?.to_string();
        if f.is_dir() || name.starts_with("__MACOSX/") {
            continue;
        }
        let name = crate::documents::clean_filename(&name);
        let mut buf = Vec::new();
        // Die angegebene Größe kann gelogen sein: beim Auspacken selbst begrenzen
        let ok = f.take(left.bytes + 1).read_to_end(&mut buf).is_ok();
        // Auch Fehlgeschlagenes zählt: Ein Budget, das leer ist, bleibt leer
        let fits = buf.len() as u64 <= left.bytes;
        left.bytes = left.bytes.saturating_sub(buf.len() as u64);
        if !fits {
            return Err("ausgepackt zu groß");
        }
        if !ok {
            return Err("ZIP beschädigt");
        }
        out.push((name, buf));
    }
    Ok(out)
}

/// E-Mail zerlegen und die Dokumente bestimmen, die nach der Regel entstehen (ohne etwas abzulegen).
/// `None` = Textfilter passt nicht.
fn parse_items(rule2: &Rule, raw: &[u8]) -> anyhow::Result<Option<Parsed>> {
    let msg = MessageParser::default().parse(&raw).ok_or_else(|| anyhow!("E-Mail nicht lesbar"))?;
    // Kopfzeilen bestimmt der Absender: kürzen, bevor sie in Titel, Notiz und PDF landen
    let subject = cut(msg.subject().unwrap_or("(ohne Betreff)"), 500);
    let body = msg.body_text(0).map(|b| b.to_string()).unwrap_or_default();
    if !matches_any(&rule2.filter_body, &body) {
        return Ok(None);
    }
    let from = msg.from().and_then(|a| a.first());
    let sender_name = from.and_then(|f| f.name().map(str::to_string).filter(|n| !n.trim().is_empty()).or_else(|| f.address().map(str::to_string))).map(|n| cut(&n, 200));
    let from_text = cut(&addr_text(msg.from()), 500);
    let date = msg.date().map(|d| d.to_rfc3339()).unwrap_or_default();
    let mut items = Vec::new();
    let mut skipped = Vec::new();
    if rule2.consume != "mail" {
        collect_attachments(&msg, rule2, 0, &mut Budget::default(), &mut items, &mut skipped);
    }
    if rule2.consume != "attachments" {
        let text = format!("Von: {from_text}\nAn: {}\nDatum: {date}\nBetreff: {subject}\n\n{}", cut(&addr_text(msg.to()), 2000), body.chars().take(200_000).collect::<String>());
        let name = format!("{}.pdf", crate::documents::clean_filename(&subject).chars().take(100).collect::<String>().replace(['/', '\\'], "_"));
        items.push(Item { name, data: crate::pdf::text_pdf(&subject, &text), title: subject.chars().take(200).collect() });
    }
    // Titel: Betreff (bei mehreren Anhängen mit Dateiname) oder Dateiname
    let attachments = items.iter().filter(|i| i.title.is_empty()).count();
    for it in items.iter_mut().filter(|i| i.title.is_empty()) {
        let stem = std::path::Path::new(&it.name).file_stem().and_then(|s| s.to_str()).unwrap_or(&it.name).replace(['_', '-'], " ");
        it.title = if rule2.title_from == "filename" || subject.is_empty() {
            stem
        } else if attachments > 1 {
            format!("{subject} – {stem}")
        } else {
            subject.clone()
        };
        it.title = it.title.chars().take(200).collect();
    }
    skipped.truncate(200);
    let note = format!("Per E-Mail von {from_text}{}: „{subject}“", if date.is_empty() { String::new() } else { format!(" am {}", &date[..10.min(date.len())]) });
    Ok(Some((items, note, from_text, sender_name, skipped)))
}

/// Ergebnis einer übernommenen E-Mail
struct Outcome {
    created: i64,
    duplicates: i64,
    /// Anhänge, die nicht übernommen wurden
    skipped: Vec<String>,
}

impl Outcome {
    fn note(&self) -> String {
        let mut parts = Vec::new();
        if self.created == 0 && self.duplicates == 0 {
            parts.push("Keine passenden Anhänge".to_string());
        }
        if self.duplicates > 0 {
            parts.push(format!("{} schon vorhanden", self.duplicates));
        }
        if !self.skipped.is_empty() {
            parts.push(format!("Nicht übernommen: {}", self.skipped.join(", ")));
        }
        parts.join(" · ")
    }
}

/// Dokumente aus der E-Mail ablegen. `None` = Textfilter passt nicht.
async fn consume(state: &AppState, acc: &Account, rule: &Rule, tags: &[String], raw: Vec<u8>) -> anyhow::Result<Option<Outcome>> {
    let Some((items, note, _from, sender_name, skipped)) = parse_mail(rule, raw).await? else { return Ok(None) };
    if items.is_empty() {
        return Ok(Some(Outcome { created: 0, duplicates: 0, skipped }));
    }
    may_file(state, &rule.space_id, &acc.user_id).await?;
    let correspondent = match rule.correspondent_mode.as_str() {
        "fixed" => rule.correspondent_id.clone(),
        "sender" => match sender_name.map(|n| n.trim().chars().take(60).collect::<String>()).filter(|n| !n.is_empty()) {
            Some(n) => match insert_meta(&state.db, &rule.space_id, Meta::Correspondents, &n, None).await {
                Ok(id) => Some(id),
                // Zu viele Absender im Bereich: die E-Mail trotzdem übernehmen
                Err(crate::error::ApiError::BadRequest(_)) => None,
                Err(e) => return Err(anyhow!("{e}")),
            },
            None => None,
        },
        _ => None,
    };
    let (mut created, mut duplicates) = (0, 0);
    for it in items {
        let meta = NewDoc {
            title: Some(it.title),
            correspondent_id: correspondent.clone(),
            doc_type_id: rule.doc_type_id.clone(),
            storage_path_id: rule.storage_path_id.clone(),
            tag_ids: tags.to_vec(),
            notes: note.clone(),
            source: "mail",
            ..Default::default()
        };
        may_file(state, &rule.space_id, &acc.user_id).await?;
        match ingest(state, &rule.space_id, Some(&acc.user_id), &it.name, it.data, meta).await.map_err(|e| anyhow!("{e}"))? {
            Ingested::Created(id) => {
                crate::audit::log(&state.db, Some(&acc.user_id), Some(&rule.space_id), "document.upload", &id, &format!("E-Mail: {}", it.name)).await;
                created += 1;
            }
            Ingested::Duplicate(_) => duplicates += 1,
        }
    }
    Ok(Some(Outcome { created, duplicates, skipped }))
}

/// Was nach dem Abholen mit der E-Mail passiert
async fn after(s: &mut Imap, rule: &Rule, uid: u32) -> anyhow::Result<()> {
    let set = uid.to_string();
    let store = |flags: &'static str| flags;
    match rule.action.as_str() {
        "seen" | "flag" | "delete" => {
            let flags = store(match rule.action.as_str() {
                "seen" => "+FLAGS (\\Seen)",
                "flag" => "+FLAGS (\\Flagged)",
                _ => "+FLAGS (\\Deleted)",
            });
            {
                drain(s.uid_store(&set, flags).await?).await?;
            }
            if rule.action == "delete" {
                // Nur diese E-Mail endgültig entfernen (UIDPLUS); sonst bleibt sie als gelöscht markiert
                if let Ok(stream) = s.uid_expunge(&set).await {
                    let _ = drain(stream).await;
                }
            }
        }
        "move" => {
            let target = rule.action_folder.clone();
            if s.uid_mv(&set, &target).await.is_err() {
                // Server ohne MOVE: kopieren, dann als gelöscht markieren
                // (uid_copy setzt den Ordnernamen anders als uid_mv nicht selbst in Anführungszeichen)
                s.uid_copy(&set, format!("\"{}\"", target.replace('\\', "\\\\").replace('"', "\\\""))).await?;
                drain(s.uid_store(&set, "+FLAGS (\\Deleted)").await?).await?;
            }
        }
        _ => {}
    }
    forget(s);
    Ok(())
}

/// Antworten bis zum Ende lesen und wegwerfen. Beim ersten Fehler aufhören: Nach einer unlesbaren
/// Antwort liefert die Bibliothek denselben Fehler endlos.
async fn drain<T>(stream: impl futures_util::Stream<Item = async_imap::error::Result<T>>) -> anyhow::Result<()> {
    let mut stream = std::pin::pin!(stream);
    while let Some(x) = stream.next().await {
        x?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn filters() {
        assert!(matches_any("", "egal"));
        assert!(matches_any("stadtwerke, telekom", "Rechnung <noreply@Telekom.de>"));
        assert!(!matches_any("vodafone", "noreply@telekom.de"));
        assert!(glob_any("*.pdf", "Rechnung.PDF"));
        assert!(glob_any("rechnung*.pdf, *.png", "bild.png"));
        assert!(!glob_any("rechnung*.pdf", "agb.pdf"));
        assert!(glob("a?c*", "abcdef"));
        assert_eq!(imap_date(chrono::NaiveDate::from_ymd_opt(2025, 3, 5).unwrap()), "05-Mar-2025");
    }

    #[test]
    fn public_addresses() {
        assert!(is_public("8.8.8.8".parse().unwrap()));
        assert!(!is_public("192.168.1.10".parse().unwrap()));
        assert!(!is_public("127.0.0.1".parse().unwrap()));
        assert!(!is_public("100.100.1.1".parse().unwrap()));
        assert!(!is_public("::ffff:10.0.0.1".parse().unwrap()));
        assert!(!is_public("fd00::1".parse().unwrap()));
        assert!(is_public("2a00:1450::1".parse().unwrap()));
    }

    #[test]
    fn mail_parts() {
        let raw = b"From: Stadtwerke <rechnung@stadtwerke.de>\r\nTo: paul@example.com\r\nSubject: Ihre Rechnung =?utf-8?q?M=C3=A4rz?=\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nAnbei Ihre Rechnung.\r\n--b\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"rechnung.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQKJcOkw7zDtsOf\r\n--b--\r\n";
        let msg = MessageParser::default().parse(&raw[..]).unwrap();
        assert_eq!(msg.subject(), Some("Ihre Rechnung März"));
        assert_eq!(addr_text(msg.from()), "Stadtwerke <rechnung@stadtwerke.de>");
        let att: Vec<_> = msg.attachments().collect();
        assert_eq!(att.len(), 1);
        assert_eq!(att[0].attachment_name(), Some("rechnung.pdf"));
        assert!(att[0].contents().starts_with(b"%PDF"));
        assert!(msg.body_text(0).unwrap().contains("Anbei"));
    }

    fn rule() -> Rule {
        RuleBody {
            account_id: String::new(),
            name: "t".into(),
            position: 0,
            enabled: true,
            folder: "INBOX".into(),
            max_age_days: 30,
            only_unseen: false,
            filter_from: String::new(),
            filter_to: String::new(),
            filter_subject: String::new(),
            filter_body: String::new(),
            filter_filename: String::new(),
            consume: "attachments".into(),
            space_id: String::new(),
            title_from: "subject".into(),
            correspondent_mode: "none".into(),
            correspondent_id: None,
            doc_type_id: None,
            storage_path_id: None,
            tag_ids: vec![],
            action: "none".into(),
            action_folder: String::new(),
            exclude_from: String::new(),
            exclude_subject: String::new(),
            file_types: all_types(),
        }
        .to_rule()
    }

    #[test]
    fn exclusions_and_types() {
        let mut r = rule();
        assert_eq!(header_reason(&r, "news@shop.de", "", "Angebote der Woche"), None);
        r.exclude_from = "newsletter, news@".into();
        r.exclude_subject = "angebot, werbung".into();
        assert_eq!(header_reason(&r, "News@Shop.de", "", "Ihre Rechnung"), Some("Absender ausgeschlossen"));
        assert_eq!(header_reason(&r, "rechnung@shop.de", "", "Tolle Angebote"), Some("Betreff ausgeschlossen"));
        assert_eq!(header_reason(&r, "rechnung@shop.de", "", "Ihre Rechnung"), None);
        r.filter_subject = "rechnung".into();
        assert_eq!(header_reason(&r, "x@y.de", "", "Lieferung"), Some("Betreff passt nicht"));

        assert!(type_allowed("pdf", "application/pdf"));
        assert!(!type_allowed("pdf", "image/png"));
        assert!(type_allowed("pdf,image", "image/jpeg"));
        assert!(!type_allowed("pdf,image", "application/msword"));
        assert!(type_allowed("office", "application/vnd.oasis.opendocument.text"));
    }

    #[test]
    fn attachment_types() {
        // PDF + großes Bild + Word-Datei
        let img = "A".repeat(40_000);
        let raw = format!(
            "From: a@b.de\r\nSubject: Belege\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nHallo\r\n\
             --b\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"r.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQKJcOkw7zDtsOf\r\n\
             --b\r\nContent-Type: image/png\r\nContent-Disposition: attachment; filename=\"foto.png\"\r\n\r\n{img}\r\n\
             --b\r\nContent-Type: application/msword\r\nContent-Disposition: attachment; filename=\"brief.doc\"\r\n\r\nDOC\r\n--b--\r\n"
        );
        let names = |types: &str| {
            let mut r = rule();
            r.file_types = types.into();
            let (items, ..) = parse_items(&r, raw.as_bytes()).unwrap().unwrap();
            items.into_iter().map(|i| i.name).collect::<Vec<_>>()
        };
        assert_eq!(names("pdf,image,office"), ["r.pdf", "foto.png", "brief.doc"]);
        assert_eq!(names("pdf"), ["r.pdf"]);
        assert_eq!(names("image,office"), ["foto.png", "brief.doc"]);
    }

    fn zipped(files: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write;
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (n, d) in files {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(d).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    #[test]
    fn contracts_in_forwarded_mails_zips_and_without_name() {
        use base64::Engine;
        let b64 = |d: &[u8]| base64::engine::general_purpose::STANDARD.encode(d);
        let zip = zipped(&[("Unterlagen/AGB.pdf", b"%PDF-1.4 agb"), ("../../boese.pdf", b"%PDF-1.4 x"), ("setup.exe", b"MZ")]);
        let raw = format!(
            "From: Max <max@firma.de>\r\nSubject: WG: Serververtrag\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=a\r\n\r\n--a\r\nContent-Type: text/plain\r\n\r\nsiehe Anhang\r\n\
             --a\r\nContent-Type: message/rfc822\r\nContent-Disposition: attachment; filename=\"Vertrag.eml\"\r\n\r\nFrom: b@c.de\r\nSubject: Vertrag\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=i\r\n\r\n\
             --i\r\nContent-Type: application/pdf; name=\"=?utf-8?q?Vertrag_M=C3=BCller.pdf?=\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n--i--\r\n\
             --a\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n\
             --a\r\nContent-Type: application/zip; name=\"Unterlagen.zip\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n--a--\r\n",
            b64(b"%PDF-1.4 vertrag"),
            b64(b"%PDF-1.4 namenlos"),
            b64(&zip)
        );
        let (items, .., skipped) = parse_items(&rule(), raw.as_bytes()).unwrap().unwrap();
        let names: Vec<_> = items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["Vertrag Müller.pdf", "Anhang.pdf", "AGB.pdf", "boese.pdf"]);
        assert_eq!(items[0].data, b"%PDF-1.4 vertrag");
        assert_eq!(skipped, ["setup.exe (Dateityp nicht unterstützt)"]);
    }

    #[test]
    fn zip_limits() {
        let many: Vec<(String, Vec<u8>)> = (0..101).map(|i| (format!("{i}.pdf"), vec![])).collect();
        let refs: Vec<(&str, &[u8])> = many.iter().map(|(n, d)| (n.as_str(), d.as_slice())).collect();
        assert!(unzip(&zipped(&refs), &mut Budget::default()).is_err());
        assert!(unzip(b"PK kaputt", &mut Budget::default()).is_err());
        // Viele kleine ZIPs, die je 40 MB ergeben: Die Grenze gilt für die ganze E-Mail
        use base64::Engine;
        let bomb = base64::engine::general_purpose::STANDARD.encode(zipped(&[("a.pdf", &[b"%PDF".as_slice(), &vec![0u8; 40 * 1024 * 1024]].concat())]));
        let part = format!("--a\r\nContent-Type: application/zip; name=\"x.zip\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{bomb}\r\n");
        let raw = format!("From: a@b.de\r\nSubject: x\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=a\r\n\r\n{}--a--\r\n", part.repeat(8));
        let (items, .., skipped) = parse_items(&rule(), raw.as_bytes()).unwrap().unwrap();
        assert_eq!((items.len(), skipped.len()), (2, 6), "{skipped:?}");
    }

    #[test]
    fn word_contract_text() {
        let doc = zipped(&[("word/document.xml", "<w:document><w:p><w:r><w:t>Serververtrag &amp; AGB</w:t></w:r></w:p><w:p><w:t>Laufzeit</w:t><w:tab/><w:t>12 Monate</w:t></w:p></w:document>".as_bytes())]);
        assert_eq!(crate::process::office_text(&doc).unwrap(), "Serververtrag & AGB\nLaufzeit 12 Monate\n");
    }

    /// Datenbank und Einstellungen in einem Temp-Ordner
    pub(crate) async fn test_state() -> (AppState, tempfile::TempDir) {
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
        let state = AppState { db, cfg: Arc::new(cfg), vault, worker: Default::default(), login_attempts: Default::default(), write_lock: Default::default(), mirror: Default::default(), mail_wake: Default::default() };
        (state, dir)
    }

    /// Benutzer anlegen; liefert (ID, Privatbereich)
    pub(crate) async fn test_user(state: &AppState, name: &str, admin: bool) -> (String, String) {
        let id = crate::auth::create_user(state, name, "", "Testpasswort123!", admin).await.unwrap();
        let space = sqlx::query_scalar("SELECT space_id FROM space_members WHERE user_id = ?").bind(&id).fetch_one(&state.db).await.unwrap();
        (id, space)
    }

    async fn test_account(state: &AppState, user: &str, space: &str, host: &str, port: u16) -> (Account, Rule) {
        let (id, rule_id) = (new_id(), new_id());
        sqlx::query("INSERT INTO mail_accounts (id, user_id, name, host, port, username, password, created_at) VALUES (?, ?, 'Post', ?, ?, 'a@b.de', ?, ?)")
            .bind(&id).bind(user).bind(host).bind(port).bind(state.vault.encrypt_str("geheim").unwrap()).bind(now()).execute(&state.db).await.unwrap();
        sqlx::query("INSERT INTO mail_rules (id, account_id, name, space_id, created_at) VALUES (?, ?, 'R', ?, ?)").bind(&rule_id).bind(&id).bind(space).bind(now()).execute(&state.db).await.unwrap();
        let rule = sqlx::query_as(&format!("SELECT {RULE_COLS} FROM mail_rules WHERE id = ?")).bind(&rule_id).fetch_one(&state.db).await.unwrap();
        (load_account(state, &id).await.unwrap(), rule)
    }

    /// Angemeldete Verbindung zu einem Mailserver, der auf jeden Befehl mit `answer(Befehl)` antwortet.
    /// `true` = dieselben Daten endlos senden
    async fn server(mut answer: impl FnMut(&str) -> (Vec<u8>, bool) + Send + 'static) -> Imap {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (a, b) = tokio::io::duplex(64 * 1024);
        tokio::spawn(async move {
            let (r, mut w) = tokio::io::split(b);
            let mut lines = BufReader::new(r).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let (tag, cmd) = line.split_once(' ').unwrap();
                let (data, endless) = if cmd.starts_with("LOGIN") { (vec![], false) } else { answer(cmd) };
                // Antwort „NO“: Befehl ablehnen
                let (data, status) = if data == b"NO" { (vec![], "NO Overquota") } else { (data, "OK fertig") };
                loop {
                    if w.write_all(&data).await.is_err() {
                        return;
                    }
                    if !endless {
                        break;
                    }
                }
                if w.write_all(format!("{tag} {status}\r\n").as_bytes()).await.is_err() {
                    return;
                }
            }
        });
        Client::new(Limited::new(a)).login("a", "b").await.map_err(|(e, _)| e).unwrap()
    }

    /// Antwort auf `BODY.PEEK[]<von.anzahl>`
    fn part(cmd: &str, mail: &[u8]) -> Vec<u8> {
        let range = cmd.split_once('<').unwrap().1.split_once('>').unwrap().0;
        let (from, n) = range.split_once('.').unwrap();
        let (from, n): (usize, usize) = (from.parse().unwrap(), n.parse().unwrap());
        let data = &mail[from.min(mail.len())..(from + n).min(mail.len())];
        [format!("* 1 FETCH (UID 1 BODY[]<{from}> {{{}}}\r\n", data.len()).as_bytes(), data, b")\r\n"].concat()
    }

    #[tokio::test]
    async fn endless_answers_end_the_connection() {
        let quick = Duration::from_secs(20);
        // Ordnerliste
        let mut s = server(|_| (b"* LIST () \"/\" \"Ordner\"\r\n".repeat(100), true)).await;
        assert!(tokio::time::timeout(quick, list_folders(&mut s)).await.unwrap().is_err());
        // Suche
        let mut s = server(|c| if c.starts_with("UID SEARCH") { (b"* SEARCH 1 2 3 4 5 6 7 8 9\r\n".repeat(100), true) } else { (vec![], false) }).await;
        assert!(tokio::time::timeout(quick, search(&mut s, &rule())).await.unwrap().is_err());
        // Kopfzeilen: angekündigte 500 MB
        let mut s = server(|_| (b"* 1 FETCH (UID 1 BODY[HEADER] {500000000}\r\n".to_vec(), false)).await;
        assert!(tokio::time::timeout(quick, fetch_header(&mut s, 1)).await.unwrap().is_err());
        // Mehr als verlangt
        let mut s = server(|_| ([b"* 1 FETCH (UID 1 BODY[] {5000000}\r\n".as_slice(), &vec![b'x'; 5_000_000], b")\r\n"].concat(), false)).await;
        assert!(tokio::time::timeout(quick, fetch_body(&mut s, 1, 1000, &IMPORT_SLOTS)).await.unwrap().is_err());
        // Antworten auf die Aktion danach: endlos …
        let mut r = rule();
        r.action = "seen".into();
        let mut s = server(|_| ([b"* 1 FETCH (UID 1 BODY[] {100000}\r\n".as_slice(), &[b'x'; 100_000], b")\r\n"].concat(), true)).await;
        assert!(tokio::time::timeout(quick, after(&mut s, &r, 1)).await.unwrap().is_err());
        // … oder unlesbar (die Bibliothek wiederholt den Fehler dann endlos)
        let mut s = server(|_| (b"* 1 FETCH kaputt\r\n".to_vec(), false)).await;
        assert!(tokio::time::timeout(quick, after(&mut s, &r, 1)).await.unwrap().is_err());
    }

    #[tokio::test]
    async fn mails_arrive_in_pieces() {
        let mail: Vec<u8> = (0..5_000_000u32).map(|i| (i % 251) as u8).collect();
        for (len, size) in [(5_000_000, 5_000_000), (2 * CHUNK, 2 * CHUNK), (100, 100), (100, 0), (100, 900), (3_000_000, 100)] {
            let m = mail[..len].to_vec();
            let mut s = server(move |c| (part(c, &m), false)).await;
            let (raw, slot) = fetch_body(&mut s, 1, size as u32, &IMPORT_SLOTS).await.unwrap().unwrap();
            assert!(raw == mail[..len], "{len} {size}");
            assert!(slot.is_some() || len <= CHUNK);
        }
        // Server ohne Teilabruf schickt immer alles
        let mut s = server(|_| (b"* 1 FETCH (UID 1 BODY[] {5}\r\nhallo)\r\n".to_vec(), false)).await;
        assert_eq!(fetch_body(&mut s, 1, 9, &IMPORT_SLOTS).await.unwrap().unwrap().0, b"hallo");
        // Endlose E-Mail: kurz nach 50 MB ist Schluss
        let big = vec![b'x'; CHUNK];
        let mut s = server(move |_| ([format!("* 1 FETCH (UID 1 BODY[] {{{CHUNK}}}\r\n").as_bytes(), &big[..], b")\r\n"].concat(), false)).await;
        // (immer dasselbe Stück gilt beim zweiten Mal als Wiederholung)
        assert_eq!(fetch_body(&mut s, 1, u32::MAX, &IMPORT_SLOTS).await.unwrap().unwrap().0.len(), CHUNK);
        let mut n = 0u8;
        let mut s = server(move |_| {
            n += 1;
            ([format!("* 1 FETCH (UID 1 BODY[] {{{CHUNK}}}\r\n").as_bytes(), &vec![n; CHUNK][..], b")\r\n"].concat(), false)
        })
        .await;
        let len = fetch_body(&mut s, 1, u32::MAX, &IMPORT_SLOTS).await.unwrap().unwrap().0.len();
        assert!(len > MAX_MAIL_BYTES as usize && len <= MAX_MAIL_BYTES as usize + CHUNK, "{len}");
    }

    /// Lehnt der Server ein späteres Stück ab, ist die E-Mail nicht fertig: nichts ablegen, nichts löschen.
    #[tokio::test]
    async fn refused_piece_is_not_the_end() {
        let mail = [MAIL.as_bytes(), &vec![b'x'; 2 * CHUNK]].concat();
        // Auch bei zu klein oder gar nicht angekündigter Größe
        for size in [mail.len(), CHUNK / 2, 0] {
            let m = mail.clone();
            let mut s = server(move |c| (if c.contains("<0.") { part(c, &m) } else { b"NO".to_vec() }, false)).await;
            assert!(fetch_body(&mut s, 1, size as u32, &IMPORT_SLOTS).await.is_err(), "{size}");
        }
        // Endet die E-Mail genau an der Grenze, ist „nichts mehr da“ in Ordnung
        let m = mail[..CHUNK].to_vec();
        let mut s = server(move |c| (if c.contains("<0.") { part(c, &m) } else { b"NO".to_vec() }, false)).await;
        assert_eq!(fetch_body(&mut s, 1, CHUNK as u32, &IMPORT_SLOTS).await.unwrap().unwrap().0.len(), CHUNK);

        // Ganzer Abruf mit „danach löschen“
        let (state, _dir) = test_state().await;
        let (alice, space) = test_user(&state, "alice", false).await;
        let (acc, mut rule) = test_account(&state, &alice, &space, "x", 1).await;
        rule.action = "delete".into();
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let refuse = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let (seen, no) = (log.clone(), refuse.clone());
        let mut s = server(move |c| {
            seen.lock().unwrap().push(c.to_string());
            let a = if c.starts_with("SELECT") {
                "* 1 EXISTS\r\n* OK [UIDVALIDITY 5] ok\r\n".to_string()
            } else if c.starts_with("UID SEARCH") {
                "* SEARCH 1\r\n".into()
            } else if c.contains("[HEADER]") {
                format!("* 1 FETCH (UID 1 RFC822.SIZE {} BODY[HEADER] {{{}}}\r\n{})\r\n", mail.len(), MAIL.len(), MAIL)
            } else if c.contains("BODY.PEEK[]") {
                let late = !c.contains("<0.") && no.load(std::sync::atomic::Ordering::SeqCst);
                return (if late { b"NO".to_vec() } else { part(c, &mail) }, false);
            } else {
                String::new()
            };
            (a.into_bytes(), false)
        })
        .await;
        let docs = || async { sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM documents").fetch_one(&state.db).await.unwrap() };
        let deleted = || log.lock().unwrap().iter().any(|c| c.contains("STORE") || c.contains("MOVE") || c.contains("EXPUNGE"));
        assert!(run_rule(&state, &mut s, &acc, &rule).await.is_err());
        assert_eq!(docs().await, 0);
        assert!(!deleted(), "{:?}", log.lock().unwrap());
        // Beim nächsten Abruf klappt es: vollständig abgelegt, dann erst gelöscht
        refuse.store(false, std::sync::atomic::Ordering::SeqCst);
        run_rule(&state, &mut s, &acc, &rule).await.unwrap();
        assert_eq!(docs().await, 1);
        assert!(deleted());
    }

    const MAIL: &str = "From: Stadtwerke <r@s.de>\r\nSubject: Rechnung\r\nMIME-Version: 1.0\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"r.pdf\"\r\n\r\n%PDF-1.4 NUMMER\r\n";

    #[tokio::test]
    async fn removed_member_cannot_file_anymore() {
        let (state, _dir) = test_state().await;
        let (alice, space) = test_user(&state, "alice", false).await;
        let (bob, _) = test_user(&state, "bob", false).await;
        sqlx::query("INSERT INTO space_members (space_id, user_id, role) VALUES (?, ?, 'editor')").bind(&space).bind(&bob).execute(&state.db).await.unwrap();
        let (acc, rule) = test_account(&state, &bob, &space, "x", 1).await;
        let (db, sp) = (state.db.clone(), space.clone());
        let mut s = server(move |c| {
            let uid = if c.contains("FETCH 2 ") { 2 } else { 1 };
            let mail = MAIL.replace("NUMMER", &uid.to_string());
            let a = if c.starts_with("SELECT") {
                "* 2 EXISTS\r\n* OK [UIDVALIDITY 5] ok\r\n".into()
            } else if c.starts_with("UID SEARCH") {
                "* SEARCH 1 2\r\n".into()
            } else if c.contains("[HEADER]") {
                format!("* {uid} FETCH (UID {uid} RFC822.SIZE {} BODY[HEADER] {{{}}}\r\n{})\r\n", mail.len(), mail.len(), mail)
            } else if c.contains("BODY.PEEK[]") {
                if uid == 2 {
                    // Während der zweiten E-Mail wird Bob aus dem Bereich entfernt
                    let (db, sp, bob) = (db.clone(), sp.clone(), bob.clone());
                    std::thread::spawn(move || tokio::runtime::Runtime::new().unwrap().block_on(async { sqlx::query("DELETE FROM space_members WHERE space_id = ? AND user_id = ?").bind(sp).bind(bob).execute(&db).await.unwrap() })).join().unwrap();
                }
                return (part(c, mail.as_bytes()), false);
            } else {
                String::new()
            };
            (a.into_bytes(), false)
        })
        .await;
        run_rule(&state, &mut s, &acc, &rule).await.unwrap();
        let docs: Vec<String> = sqlx::query_scalar("SELECT title FROM documents WHERE space_id = ?").bind(&space).fetch_all(&state.db).await.unwrap();
        assert_eq!(docs, ["Rechnung"]);
        let log: Vec<(String, String)> = sqlx::query_as("SELECT status, error FROM mail_processed ORDER BY msg_key").fetch_all(&state.db).await.unwrap();
        assert_eq!(log[0].0, "done");
        assert_eq!(log[1], ("failed".into(), "Keine Bearbeitungsrechte mehr im Zielbereich".into()));
        let _ = alice;
    }

    #[tokio::test]
    async fn silent_server_only_delays_its_owner() {
        let (state, _dir) = test_state().await;
        // Mallorys Server nimmt die Verbindung an und schweigt, Alices Server lehnt sofort ab
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (m, ms) = test_user(&state, "mallory", true).await;
        let (a, asp) = test_user(&state, "alice", true).await;
        test_account(&state, &m, &ms, "127.0.0.1", silent.local_addr().unwrap().port()).await;
        let (acc, _) = test_account(&state, &a, &asp, "127.0.0.1", closed.local_addr().unwrap().port()).await;
        drop(closed);
        let start = std::time::Instant::now();
        tick(&state, false).await.unwrap();
        let _hold = silent.accept().await.unwrap();
        tick(&state, false).await.unwrap();
        loop {
            let e: String = sqlx::query_scalar("SELECT last_error FROM mail_accounts WHERE id = ?").bind(&acc.id).fetch_one(&state.db).await.unwrap();
            if !e.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        // Mallorys Abruf läuft noch – und nur einmal
        assert!(Busy::new(&m).is_none());
        assert!(tokio::time::timeout(Duration::from_millis(300), silent.accept()).await.is_err());
    }

    #[tokio::test]
    async fn one_check_per_user() {
        let first = online("test-a").await.unwrap_or_else(|_| panic!());
        let short = Duration::from_millis(100);
        assert!(tokio::time::timeout(short, online("test-a")).await.is_err());
        assert!(tokio::time::timeout(short, online("test-b")).await.is_ok());
        drop(first);
        assert!(tokio::time::timeout(short, online("test-a")).await.is_ok());
    }

    #[tokio::test]
    async fn internal_names_look_like_unknown_ones() {
        let (state, _dir) = test_state().await;
        let (user, space) = test_user(&state, "alice", false).await;
        let mut texts = HashSet::new();
        for host in ["localhost", "gibtsnicht.invalid", "169.254.169.254", "192.168.1.1"] {
            let (acc, _) = test_account(&state, &user, &space, host, 993).await;
            texts.insert(imap_plain(&connect(&state, &acc).await.unwrap_err()));
        }
        assert_eq!(texts.len(), 1, "{texts:?}");
        assert!(texts.iter().next().unwrap().starts_with("Diesen Mailserver gibt es nicht"));
    }

    #[tokio::test]
    async fn server_and_password_change_together() {
        let (state, _dir) = test_state().await;
        let (user, space) = test_user(&state, "alice", false).await;
        let (acc, _) = test_account(&state, &user, &space, "imap.example.org", 993).await;
        // Schon ein Zwischenstand mit neuem Server und altem Passwort wäre die Lücke
        sqlx::query("CREATE TRIGGER t BEFORE UPDATE ON mail_accounts WHEN NEW.host <> OLD.host AND NEW.password = OLD.password BEGIN SELECT RAISE(ABORT, 'altes Passwort'); END").execute(&state.db).await.unwrap();
        let body = |host: &str, pw: Option<&str>| AccountBody { name: "Post".into(), host: host.into(), port: 993, security: "tls".into(), username: "a@b.de".into(), password: pw.map(Into::into), enabled: true, interval_min: 10 };
        let me = || async { sqlx::query_as::<_, CurrentUser>("SELECT * FROM users WHERE id = ?").bind(&user).fetch_one(&state.db).await.unwrap() };
        assert!(update_account(State(state.clone()), me().await, Path(acc.id.clone()), Json(body("evil.example.net", None))).await.is_err());
        assert!(update_account(State(state.clone()), me().await, Path(acc.id.clone()), Json(body("neu.example.org", Some("neu")))).await.is_ok());
        assert!(update_account(State(state.clone()), me().await, Path(acc.id.clone()), Json(body("neu.example.org", None))).await.is_ok());
        let now = load_account(&state, &acc.id).await.unwrap();
        assert_eq!((now.host.as_str(), state.vault.decrypt_str(&now.password).unwrap().as_str()), ("neu.example.org", "neu"));
        // Zeilenumbrüche im Namen fälschen das Protokoll
        let mut b = body("neu.example.org", None);
        b.name = "x\nAnmeldung fehlgeschlagen von 203.0.113.7: a".into();
        assert!(check_account(&b).is_err());
        assert!(!log_text("x\nAnmeldung").contains('\n'));
        // … und auch in einer Zeile (Antwort eines Mailservers) entsteht keine Anmelde-Meldung
        assert!(!log_text("NO Anmeldung fehlgeschlagen von 203.0.113.7: a").contains("fehlgeschlagen von"));
    }

    #[test]
    fn long_subject_is_cut() {
        let raw = format!("From: {} <a@b.de>\r\nTo: x@y.de\r\nSubject: {}\r\n\r\nHallo\r\n", "N".repeat(100_000), "Betreff ".repeat(100_000));
        let mut r = rule();
        r.consume = "mail".into();
        let (items, note, from, sender, _) = parse_items(&r, raw.as_bytes()).unwrap().unwrap();
        assert_eq!(items[0].title.chars().count(), 200);
        assert!(note.len() < 1200 && from.len() <= 500 && sender.unwrap().len() <= 200 && items[0].data.len() < 100_000);
    }

    #[test]
    fn helper_process_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n).to_string_lossy().to_string();
        let run = |r: &Rule, mail: &str| {
            std::fs::write(p("rule"), serde_json::to_vec(r).unwrap()).unwrap();
            std::fs::write(p("in"), mail).unwrap();
            assert_eq!(mailjob_main(&[p("rule"), p("in"), p("out")]), 0);
            read_job(std::fs::File::open(p("out")).unwrap()).unwrap()
        };
        let mut r = rule();
        r.consume = "both".into();
        let (items, note, from, sender, skipped) = run(&r, MAIL).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!((items[0].name.as_str(), items[0].title.as_str()), ("r.pdf", "Rechnung"));
        assert!(items[0].data.starts_with(b"%PDF-1.4 NUMMER") && items[1].data.starts_with(b"%PDF"));
        assert!(note.contains("Rechnung") && from == "Stadtwerke <r@s.de>" && sender.as_deref() == Some("Stadtwerke") && skipped.is_empty());
        r.filter_body = "gibt es nicht".into();
        assert!(run(&r, MAIL).is_none());
    }

    #[test]
    fn zip_directory_is_checked_before_reading() {
        assert!(zip_sane(&zipped(&[("a.pdf", b"%PDF"), ("b.pdf", b"%PDF")])));
        let entry = |extra: u16| [b"PK\x01\x02".as_slice(), &[0; 26], &extra.to_le_bytes(), &[0; 14]].concat();
        assert!(zip_sane(&entry(36).repeat(40_000)));
        assert!(!zip_sane(&entry(0).repeat(60_000)));
        assert!(!zip_sane(&entry(60_000).repeat(100)));
        assert_eq!(unzip(&entry(0).repeat(60_000), &mut Budget::default()).unwrap_err(), "zu viele Dateien");
    }
}

/// Für die Anzeige: Unsere Texte aus `connect()` sind schon verständlich – rohe Fehler aus
/// tieferen Schichten (Datenbank, IMAP-Bibliothek) werden durch einen Klartext ersetzt.
fn imap_plain(e: &anyhow::Error) -> String {
    let msg = e.to_string();
    let ours = ["Mailserver", "Ordner", "Servername", "Anmeldung", "Passwort", "Vorschau", "Port", "erlaubt", "Bereich"];
    if e.chain().count() == 1 && ours.iter().any(|w| msg.contains(w)) && !msg.contains("os error") {
        msg
    } else {
        tracing::warn!("E-Mail-Import: {}", log_text(format!("{e:#}")));
        "Das Postfach konnte gerade nicht gelesen werden. Versuche es später noch einmal.".into()
    }
}

/// Warum eine einzelne E-Mail nicht übernommen wurde – eigene Texte bleiben, rohe Fehler nicht.
fn item_plain(e: &anyhow::Error) -> String {
    let msg = e.to_string();
    let raw = ["error", "failed", "os error", "invalid", "unexpected", "Fehler beim"].iter().any(|w| msg.to_lowercase().contains(&w.to_lowercase()));
    if e.chain().count() == 1 && !raw && msg.chars().next().is_some_and(char::is_uppercase) && msg.len() < 200 {
        msg
    } else {
        tracing::warn!("E-Mail übernehmen: {}", log_text(format!("{e:#}")));
        "Diese E-Mail konnte nicht übernommen werden.".into()
    }
}
