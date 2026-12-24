//! Rund um ein einzelnes Dokument (wie in Paperless): Verlauf, Berechtigungen, Senden per
//! E-Mail, Seiten drehen/löschen (PDF-Editor), Sammel-Download als ZIP und benutzerdefinierte
//! Felder.
//!
//! Zugriff immer über [`crate::documents::access`] bzw. `require_space` – wer ein Dokument nicht
//! sehen darf, bekommt auch nichts davon (auch keine Namen, Verlauf oder Feldwerte).

use crate::{
    auth::{require_space, CurrentUser, Role},
    documents::access,
    error::{bad, ApiError, ApiResult},
    gate::Gate,
    state::{new_id, now, AppState},
    storage::{self, Variant},
};
use axum::{
    extract::{Path, State},
    http::{header, HeaderValue},
    response::Response,
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::LazyLock,
    time::Duration,
};

// ---------------------------------------------------------------- Verlauf

#[derive(Serialize, sqlx::FromRow)]
pub struct HistoryRow {
    at: String,
    action: String,
    detail: String,
    user: Option<String>,
}

/// Wer hat wann was mit dem Dokument gemacht (hochgeladen, geändert, angesehen, heruntergeladen …).
/// Nur für Bearbeiter und Besitzer des Bereichs – „wer hat was angesehen“ ist nichts für alle.
pub async fn history(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Vec<HistoryRow>>> {
    let (space, _) = access(&state, &user, &id, Role::Editor).await?;
    let rows = sqlx::query_as(
        // Grenze je Person und getrennt für bloßes Ansehen: Niemand kann durch viele Zugriffe
        // andere Einträge aus dem Verlauf drängen.
        "SELECT a.at, a.action, a.detail, COALESCE(NULLIF(u.display_name, ''), u.username) AS user
         FROM (SELECT *, ROW_NUMBER() OVER (PARTITION BY user_id, action = 'document.view' ORDER BY id DESC) AS n
               FROM audit_log WHERE target = ? AND space_id = ? AND action LIKE 'document.%') a
         LEFT JOIN users u ON u.id = a.user_id WHERE a.n <= 300 ORDER BY a.at DESC, a.id DESC",
    )
    .bind(&id)
    .bind(&space)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(rows))
}

// ---------------------------------------------------------------- Berechtigungen

/// Wer darf das Dokument sehen und bearbeiten? Ergibt sich aus dem Bereich, in dem es liegt.
pub async fn permissions(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let (space, role) = access(&state, &user, &id, Role::Viewer).await?;
    let owner: Option<(String, String)> = sqlx::query_as(
        "SELECT u.id, COALESCE(NULLIF(u.display_name, ''), u.username) FROM documents d JOIN users u ON u.id = d.created_by WHERE d.id = ?",
    )
    .bind(&id)
    .fetch_optional(&state.db)
    .await?;
    let (space_name, personal): (String, bool) = sqlx::query_as("SELECT name, (SELECT COUNT(*) FROM space_members WHERE space_id = s.id) <= 1 FROM spaces s WHERE id = ?")
        .bind(&space)
        .fetch_one(&state.db)
        .await?;
    let members: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT u.id, COALESCE(NULLIF(u.display_name, ''), u.username), m.role FROM space_members m JOIN users u ON u.id = m.user_id
         WHERE m.space_id = ? ORDER BY m.role = 'owner' DESC, m.role = 'editor' DESC, u.username",
    )
    .bind(&space)
    .fetch_all(&state.db)
    .await?;
    let list = |want: &[&str]| members.iter().filter(|m| want.contains(&m.2.as_str())).map(|m| json!({"id": m.0, "name": m.1, "role": m.2})).collect::<Vec<_>>();
    Ok(Json(json!({
        "owner": owner.map(|(id, name)| json!({"id": id, "name": name})),
        "space": {"id": space, "name": space_name, "private": personal},
        "my_role": role,
        "view": list(&["viewer"]),
        "edit": list(&["owner", "editor"]),
    })))
}

// ---------------------------------------------------------------- Senden per E-Mail

#[derive(Deserialize)]
pub struct SendBody {
    to: String,
    #[serde(default)]
    subject: String,
    #[serde(default)]
    message: String,
    /// original | archive
    #[serde(default)]
    variant: String,
}

const MAX_MAIL_BYTES: usize = 20 * 1024 * 1024;
/// Je Person nacheinander, damit die Höchstzahl nicht durch gleichzeitige Anfragen umgangen wird;
/// insgesamt höchstens vier, damit ein langsamer Mailserver nicht den Speicher füllt
static SENDING: LazyLock<Gate> = LazyLock::new(|| Gate::new(4, 1));
/// Eine Zustellung (20 MB über eine langsame Leitung brauchen ein paar Minuten)
const SEND_TIMEOUT: Duration = Duration::from_secs(300);

pub async fn send(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>, Json(b): Json<SendBody>) -> ApiResult<Json<Value>> {
    let (space, _) = access(&state, &user, &id, Role::Viewer).await?;
    let to: Vec<String> = b.to.split([',', ';', ' ']).map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect();
    if to.is_empty() || to.len() > 5 || to.iter().any(|a| a.len() > 200 || a.parse::<lettre::Address>().is_err()) {
        return Err(bad("Bitte 1–5 gültige E-Mail-Adressen angeben"));
    }
    if b.subject.len() > 300 || b.message.len() > 10_000 {
        return Err(bad("Betreff oder Nachricht zu lang"));
    }
    // Kein Massenversand über das Postfach der Installation: je Person höchstens
    // 20 Empfänger pro Stunde und 60 pro Tag (gezählt aus dem Protokoll).
    let _send = SENDING.acquire(&user.id, 1, SEND_TIMEOUT).await.ok_or(ApiError::TooManyRequests)?;
    let sent = |since: chrono::DateTime<chrono::Utc>| {
        let (db, uid) = (state.db.clone(), user.id.clone());
        async move {
            let rows: Vec<String> = sqlx::query_scalar("SELECT detail FROM audit_log WHERE user_id = ? AND action = 'document.send' AND at >= ?")
                .bind(uid)
                .bind(since.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
                .fetch_all(&db)
                .await?;
            Ok::<usize, sqlx::Error>(rows.iter().map(|d| d.split(", ").filter(|s| !s.is_empty()).count().max(1)).sum())
        }
    };
    let now_utc = chrono::Utc::now();
    if sent(now_utc - chrono::Duration::hours(1)).await? + to.len() > 20 || sent(now_utc - chrono::Duration::days(1)).await? + to.len() > 60 {
        return Err(bad("Du hast gerade sehr viele E-Mails verschickt – bitte später noch einmal versuchen"));
    }
    let (title, name, mime, has_archive): (String, String, String, bool) =
        sqlx::query_as("SELECT title, original_name, mime, has_archive FROM documents WHERE id = ?").bind(&id).fetch_one(&state.db).await?;
    let archive = b.variant == "archive" && has_archive;
    let variant = if archive { Variant::Archive } else { Variant::Original };
    // Erst die Größe, dann lesen (gespeichert ist die Datei höchstens ein paar Bytes größer)
    if storage::stored_size(&state, &id, variant).await > MAX_MAIL_BYTES as u64 + 1024 {
        return Err(bad("Die Datei ist zu groß für eine E-Mail (höchstens 20 MB)"));
    }
    let data = storage::read(&state, &id, variant).await?;
    if data.len() > MAX_MAIL_BYTES {
        return Err(bad("Die Datei ist zu groß für eine E-Mail (höchstens 20 MB)"));
    }
    let (file, mime) = if archive {
        let stem = std::path::Path::new(&name).file_stem().and_then(|s| s.to_str()).unwrap_or("dokument").to_string();
        (format!("{stem}.pdf"), "application/pdf".to_string())
    } else {
        (name, mime)
    };
    let subject = if b.subject.trim().is_empty() { title.clone() } else { b.subject.trim().to_string() };
    let sender = if user.display_name.is_empty() { user.username.clone() } else { user.display_name.clone() };
    let body = format!("{}\n\n—\nGesendet von {sender} mit NexoraVault", if b.message.trim().is_empty() { format!("Anbei: {title}") } else { b.message.trim().to_string() });
    for addr in &to {
        // Vor dem Verschicken eintragen: Zählt also auch, wenn die Zustellung scheitert oder jemand
        // mittendrin abbricht – und ohne Eintrag geht nichts raus.
        let entry = sqlx::query("INSERT INTO audit_log (at, user_id, space_id, action, target, detail) VALUES (?, ?, ?, 'document.send', ?, ?)")
            .bind(now())
            .bind(&user.id)
            .bind(&space)
            .bind(&id)
            .bind(addr)
            .execute(&state.db)
            .await?
            .last_insert_rowid();
        let mail = crate::mail::send_with_attachment(&state, addr, &subject, body.clone(), &file, &mime, data.clone());
        let sent = tokio::time::timeout(SEND_TIMEOUT, mail).await.unwrap_or_else(|_| Err(anyhow::anyhow!("Der Mailserver antwortet zu langsam.")));
        if let Err(e) = sent {
            let _ = sqlx::query("UPDATE audit_log SET detail = detail || ' (nicht zugestellt)' WHERE id = ?").bind(entry).execute(&state.db).await;
            return Err(bad(format!("Die E-Mail an {addr} wurde nicht verschickt: {}", crate::mail::smtp_plain(&e))));
        }
    }
    Ok(Json(json!({"ok": true, "sent": to.len()})))
}

// ---------------------------------------------------------------- PDF-Editor

#[derive(Deserialize)]
pub struct PagesBody {
    /// Seitennummer (ab 1) → Drehung im Uhrzeigersinn (90, 180, 270)
    #[serde(default)]
    rotate: BTreeMap<u32, i64>,
    /// Zu löschende Seiten (ab 1)
    #[serde(default)]
    delete: Vec<u32>,
}

pub fn edit_pdf(data: &[u8], rotate: &BTreeMap<u32, i64>, delete: &[u32]) -> anyhow::Result<Vec<u8>> {
    use lopdf::{Document, Object};
    let mut doc = Document::load_mem(data)?;
    anyhow::ensure!(!doc.is_encrypted(), "Das PDF ist passwortgeschützt");
    let pages = doc.get_pages();
    anyhow::ensure!(delete.iter().all(|p| pages.contains_key(p)) && rotate.keys().all(|p| pages.contains_key(p)), "Seite gibt es nicht");
    anyhow::ensure!(delete.iter().collect::<HashSet<_>>().len() < pages.len(), "Mindestens eine Seite muss bleiben");
    // Präparierte PDFs können sich im Kreis verweisen („Parent“ auf sich selbst) – vor dem Ändern
    // prüfen, sonst läuft das Löschen endlos
    for page in delete.iter().chain(rotate.keys()) {
        let mut node = Some(pages[page]);
        let mut depth = 0;
        while let Some(id) = node {
            depth += 1;
            anyhow::ensure!(depth <= 64, "Seitenbaum des PDFs ist fehlerhaft");
            node = doc.get_object(id)?.as_dict()?.get(b"Parent").and_then(Object::as_reference).ok();
        }
    }
    for (page, deg) in rotate {
        let deg = deg.rem_euclid(360);
        if deg == 0 || delete.contains(page) {
            continue;
        }
        anyhow::ensure!(deg % 90 == 0, "Nur Vierteldrehungen");
        let oid = pages[page];
        // Bisherige Drehung (kann auch von der übergeordneten Seitenliste geerbt sein)
        let mut current = 0;
        let mut node = Some(oid);
        while let Some(id) = node {
            let dict = doc.get_object(id)?.as_dict()?;
            if let Ok(r) = dict.get(b"Rotate").and_then(Object::as_i64) {
                current = r;
                break;
            }
            node = dict.get(b"Parent").and_then(Object::as_reference).ok();
        }
        doc.get_object_mut(oid)?.as_dict_mut()?.set("Rotate", Object::Integer((current + deg).rem_euclid(360)));
    }
    if !delete.is_empty() {
        doc.delete_pages(delete);
        doc.prune_objects();
    }
    let mut out = Vec::new();
    doc.save_to(&mut out)?;
    Ok(out)
}

/// Seiten drehen und löschen. Das Original wird geändert (so wie in Paperless); beim Löschen
/// von Seiten wird der Text neu erkannt, beim Drehen nur das Vorschaubild erneuert.
pub async fn pages(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>, Json(b): Json<PagesBody>) -> ApiResult<Json<Value>> {
    let (space, _) = access(&state, &user, &id, Role::Editor).await?;
    if b.rotate.values().all(|d| d.rem_euclid(360) == 0) && b.delete.is_empty() {
        return Err(bad("Keine Änderung"));
    }
    if b.delete.len() > 2000 || b.rotate.len() > 2000 {
        return Err(bad("Zu viele Seiten auf einmal"));
    }
    // Erst der Platz, dann die Datei: Wartende Anfragen halten kein PDF im Speicher
    let slot = crate::process::pdf_slot(&user.id).await.map_err(bad)?;
    // Eigene Aufgabe: Wird die Seite geschlossen, läuft die Änderung trotzdem ganz durch
    tokio::spawn(async move {
        let before: Option<String> = sqlx::query_scalar("SELECT status FROM documents WHERE id = ? AND space_id = ?").bind(&id).bind(&space).fetch_optional(&state.db).await?;
        let before = before.ok_or(ApiError::NotFound)?;
        // Dokument übernehmen wie die Texterkennung: Solange es „processing“ ist, fasst es sonst niemand an
        let mine = sqlx::query("UPDATE documents SET status = 'processing' WHERE id = ? AND space_id = ? AND status = ? AND status NOT IN ('processing', 'pending')")
            .bind(&id)
            .bind(&space)
            .bind(&before)
            .execute(&state.db)
            .await?
            .rows_affected();
        if mine == 0 {
            return Err(bad("Das Dokument wird gerade gelesen – bitte kurz warten"));
        }
        let done = {
            let (state, id, space) = (state.clone(), id.clone(), space.clone());
            tokio::spawn(async move { edit_pages(&state, &slot, &id, &space, &b).await }).await
        };
        let detail = match done {
            Ok(Ok(detail)) => detail,
            other => {
                // Nichts geändert: wieder freigeben
                let _ = sqlx::query("UPDATE documents SET status = ? WHERE id = ? AND status = 'processing'").bind(&before).bind(&id).execute(&state.db).await;
                return Err(other.map_or_else(|e| anyhow::Error::from(e).into(), |r| r.err().unwrap_or(ApiError::NotFound)));
            }
        };
        crate::audit::log(&state.db, Some(&user.id), Some(&space), "document.pages", &id, &detail).await;
        state.worker.notify_one();
        crate::mirror::touch(&state);
        Ok(Json(json!({"ok": true})))
    })
    .await
    .map_err(anyhow::Error::from)?
}

/// Der eigentliche Umbau. Schlägt etwas fehl, sind Dateien und Datenbank unverändert.
async fn edit_pages(state: &AppState, slot: &crate::process::PdfSlot, id: &str, space: &str, b: &PagesBody) -> ApiResult<String> {
    let (mime, has_archive, sealed): (String, bool, bool) = sqlx::query_as("SELECT mime, has_archive, source = 'signed' FROM documents WHERE id = ?").bind(id).fetch_one(&state.db).await?;
    if mime != "application/pdf" {
        return Err(bad("Seiten bearbeiten geht nur bei PDFs"));
    }
    if sealed {
        return Err(bad("Dieses Dokument ist unterschrieben und versiegelt – eine Änderung würde das Siegel ungültig machen."));
    }
    let original = storage::read(state, id, Variant::Original).await?;
    let job = |delete: Vec<u32>| serde_json::to_vec(&crate::signpdf::Edit { rotate: b.rotate.clone(), delete }).unwrap_or_default();
    let edited = crate::process::pdf_helper_in(slot, "edit", &original, &job(b.delete.clone())).await.map_err(|e| {
        tracing::warn!("PDF bearbeiten {id}: {e}");
        bad("Die Seiten konnten nicht geändert werden – das PDF ist ungewöhnlich aufgebaut oder beschädigt.")
    })?;
    // Durchsuchbares PDF hat dieselben Seiten → gleich mitändern (sonst neu erkennen)
    let mut keep_archive = has_archive && b.delete.is_empty();
    let archive = if keep_archive {
        let a = storage::read(state, id, Variant::Archive).await?;
        match crate::process::pdf_helper_in(slot, "edit", &a, &job(vec![])).await {
            Ok(v) => Some(v),
            _ => {
                keep_archive = false;
                None
            }
        }
    } else {
        None
    };
    // Unkomprimiert neu geschrieben kann ein PDF stark wachsen – nicht über die Upload-Grenze hinaus
    let most = state.cfg.max_upload_bytes.max(original.len() + original.len() / 10);
    if edited.len() > most || archive.as_ref().is_some_and(|a| a.len() > most.max(crate::process::max_archive(state) as usize)) {
        return Err(bad("Das geänderte PDF wäre zu groß. Drucke es als neues PDF („Als PDF speichern“) und lade das hoch."));
    }
    drop(original);
    let sha = crate::crypto::sha256_hex(&edited);
    let size = edited.len() as i64;
    let detail = [
        (!b.delete.is_empty()).then(|| format!("{} Seite(n) gelöscht", b.delete.len())),
        b.rotate.values().any(|d| d.rem_euclid(360) != 0).then(|| "Seiten gedreht".to_string()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ");
    // Erst die Datenbank (sie kennt gleiche Dateien und Verschobenes), dann die Dateien, dann festschreiben
    let _write = state.write_lock.lock().await;
    let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
    // Gelöschte Seiten: Text neu erkennen lassen; gedreht: Text bleibt, nur Vorschau neu
    let found = sqlx::query(
        "UPDATE documents SET sha256 = ?, size = ?, status = 'pending', error = '', attempts = 0, updated_at = ?,
         has_archive = ?, content = CASE WHEN ? THEN content ELSE '' END WHERE id = ? AND space_id = ? AND status = 'processing'",
    )
    .bind(&sha)
    .bind(size)
    .bind(now())
    .bind(keep_archive)
    .bind(keep_archive || b.delete.is_empty())
    .bind(id)
    .bind(space)
    .execute(&mut *tx)
    .await
    .map_err(|e| match ApiError::from(e) {
        ApiError::Conflict(_) => bad("Mit dieser Änderung wäre das Dokument genau gleich wie ein anderes in diesem Bereich. Es wurde nichts geändert."),
        other => other,
    })?
    .rows_affected();
    if found == 0 {
        return Err(bad("Das Dokument wurde inzwischen verschoben oder gelöscht. Es wurde nichts geändert."));
    }
    // Zuerst das durchsuchbare PDF: Schlägt danach etwas fehl, ist das Original noch da
    if let Some(a) = &archive {
        storage::write(state, id, Variant::Archive, a).await?;
    }
    storage::write(state, id, Variant::Original, &edited).await?;
    tx.commit().await?;
    drop(_write);
    if !keep_archive && has_archive {
        let _ = tokio::fs::remove_file(storage::path(state, id, Variant::Archive)?).await;
    }
    Ok(detail)
}

// ---------------------------------------------------------------- Sammel-Download

#[derive(Deserialize)]
pub struct DownloadBody {
    ids: Vec<String>,
    /// original | archive (durchsuchbares PDF, falls vorhanden)
    #[serde(default)]
    variant: String,
}

const MAX_ZIP_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// ZIP-Pakete gleichzeitig (insgesamt, je Person). Der Platz bleibt belegt, bis alles abgeholt ist.
static ZIPS: LazyLock<Gate> = LazyLock::new(|| Gate::new(6, 2));

/// Puffer, aus dem fertige ZIP-Stücke abgeholt werden
#[derive(Clone, Default)]
struct Buffer(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl Buffer {
    fn take(&self) -> Vec<u8> {
        std::mem::take(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl std::io::Write for Buffer {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct ZipJob {
    id: String,
    variant: Variant,
    file: String,
    date: String,
    size: u64,
}

/// Mehrere Dokumente als ZIP. Jede Datei wird einzeln auf Leserecht geprüft. Das Paket entsteht
/// beim Herunterladen – ohne Zwischendatei, mit höchstens einem Dokument im Speicher.
pub async fn download(State(state): State<AppState>, user: CurrentUser, Json(b): Json<DownloadBody>) -> ApiResult<Response> {
    if b.ids.is_empty() || b.ids.len() > 1000 {
        return Err(bad("1–1000 Dokumente auswählen"));
    }
    let slot = ZIPS.acquire(&user.id, 1, Duration::from_secs(60)).await.ok_or(ApiError::TooManyRequests)?;
    let mut used: HashMap<String, usize> = HashMap::new();
    let mut total: u64 = 0;
    let mut jobs = Vec::new();
    let mut spaces = Vec::new();
    let mut seen = HashSet::new();
    for id in b.ids.iter().filter(|id| seen.insert(id.as_str())) {
        let (space, _) = access(&state, &user, id, Role::Viewer).await?;
        let (title, name, has_archive, date): (String, String, bool, String) =
            sqlx::query_as("SELECT title, original_name, has_archive, COALESCE(doc_date, substr(added_at, 1, 10)) FROM documents WHERE id = ?").bind(id).fetch_one(&state.db).await?;
        let archive = b.variant == "archive" && has_archive;
        let variant = if archive { Variant::Archive } else { Variant::Original };
        let size = storage::stored_size(&state, id, variant).await;
        total += size;
        if total > MAX_ZIP_BYTES {
            return Err(bad("Zusammen größer als 2 GB – bitte weniger auswählen"));
        }
        let ext = if archive { "pdf".to_string() } else { std::path::Path::new(&name).extension().and_then(|e| e.to_str()).unwrap_or("bin").to_lowercase() };
        let base: String = title.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c }).collect::<String>().trim().chars().take(120).collect();
        let base = if base.is_empty() { "Dokument".to_string() } else { base };
        let n = used.entry(base.to_lowercase()).or_insert(0);
        *n += 1;
        let file = if *n == 1 { format!("{base}.{ext}") } else { format!("{base} ({n}).{ext}") };
        jobs.push(ZipJob { id: id.clone(), variant, file, date, size });
        spaces.push(space);
    }
    for (job, space) in jobs.iter().zip(&spaces) {
        crate::documents::log_read(&state, &user, space, "document.download", &job.id, "ZIP").await;
    }
    let (mut tx, body) = crate::gate::channel();
    tokio::spawn(async move {
        let _slot = slot;
        match zip_to(&state, &user.id, jobs, &mut tx).await {
            Ok(()) => {}
            Err(e) => {
                tracing::info!("ZIP-Download abgebrochen: {e:#}");
                tx.fail().await;
            }
        }
    });
    let mut res = Response::new(body);
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/zip"));
    h.insert(header::CONTENT_DISPOSITION, HeaderValue::from_static("attachment; filename=\"NexoraVault-Dokumente.zip\""));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    Ok(res)
}

async fn zip_to(state: &AppState, user: &str, jobs: Vec<ZipJob>, tx: &mut crate::gate::Sender) -> anyhow::Result<()> {
    let buf = Buffer::default();
    let mut zip = crate::export::ZipStream::new(buf.clone());
    let mut failed = Vec::new();
    for job in jobs {
        // Datei und ZIP-Stück liegen kurz beide im Speicher
        let _memory = crate::gate::memory(user, job.size * 2, Duration::from_secs(600)).await.ok_or_else(|| anyhow::anyhow!("zu viele Downloads gleichzeitig"))?;
        match storage::read(state, &job.id, job.variant).await {
            Ok(data) => {
                zip = tokio::task::spawn_blocking(move || zip.add(&job.file, &data, &job.date).map(|()| zip)).await??;
                anyhow::ensure!(tx.send(&buf.take()).await, "Empfänger liest nicht mehr");
            }
            // Wie beim Export: Der Rest kommt trotzdem an, und im Paket steht, was fehlt
            Err(e) => {
                tracing::warn!("ZIP: {} nicht lesbar: {e:#}", job.id);
                failed.push(job.file);
            }
        }
    }
    if !failed.is_empty() {
        zip.add("FEHLER.txt", format!("Diese Dateien konnten nicht gelesen werden und fehlen hier:\n\n{}\n", failed.join("\n")).as_bytes(), &now())?;
    }
    zip.finish()?;
    anyhow::ensure!(tx.send(&buf.take()).await, "Empfänger liest nicht mehr");
    Ok(())
}

// ---------------------------------------------------------------- Ähnliche Dokumente

const STOP: &[&str] = &[
    "aber", "alle", "allem", "allen", "aller", "alles", "also", "andere", "anderen", "bitte", "damit", "dann", "dass", "denn", "diese", "diesem", "diesen", "dieser",
    "dieses", "durch", "eine", "einem", "einen", "einer", "eines", "euro", "für", "haben", "hiermit", "ihnen", "ihre", "ihrem", "ihren", "ihrer", "jedoch", "kann",
    "keine", "können", "mehr", "nach", "nicht", "noch", "oder", "ohne", "seit", "sehr", "seite", "sich", "sind", "sowie", "über", "unter", "unsere", "unserer",
    "vielen", "dank", "werden", "wenn", "wird", "wurde", "zwischen", "datum", "telefon", "telefax", "fax", "email", "e-mail", "www", "http", "https", "straße",
    "strasse", "postfach", "freundlichen", "grüßen", "grüssen", "sehr", "geehrte", "geehrter", "damen", "herren", "betrag", "summe", "gesamt", "nummer",
    "the", "and", "with", "from", "this", "that", "your", "have", "will", "page",
];

/// Die prägendsten Wörter eines Dokuments (Titel zählt mehr) für „Ähnliche Dokumente“.
pub fn top_terms(title: &str, content: &str) -> Vec<String> {
    let mut freq: HashMap<String, f64> = HashMap::new();
    let mut add = |text: &str, weight: f64| {
        for w in text.split(|c: char| !c.is_alphanumeric()) {
            let w = w.to_lowercase();
            if w.chars().count() < 5 || w.chars().count() > 30 || w.chars().any(|c| c.is_ascii_digit()) || STOP.contains(&w.as_str()) {
                continue;
            }
            *freq.entry(w).or_default() += weight;
        }
    };
    add(title, 5.0);
    add(&content.chars().take(30_000).collect::<String>(), 1.0);
    let mut v: Vec<(String, f64)> = freq.into_iter().collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v.into_iter().take(12).map(|(w, _)| w).collect()
}

// ---------------------------------------------------------------- Benutzerdefinierte Felder

const TYPES: &[&str] = &["text", "number", "money", "date", "boolean", "url", "select"];

#[derive(Serialize, sqlx::FromRow)]
pub struct FieldRow {
    id: String,
    name: String,
    data_type: String,
    options: String,
}

pub async fn fields(State(state): State<AppState>, user: CurrentUser, Path(space): Path<String>) -> ApiResult<Json<Vec<Value>>> {
    require_space(&state, &user, &space, Role::Viewer).await?;
    let rows: Vec<FieldRow> = sqlx::query_as("SELECT id, name, data_type, options FROM custom_fields WHERE space_id = ? ORDER BY name COLLATE NOCASE").bind(&space).fetch_all(&state.db).await?;
    Ok(Json(rows.into_iter().map(|r| json!({"id": r.id, "name": r.name, "data_type": r.data_type, "options": serde_json::from_str::<Value>(&r.options).unwrap_or(json!([]))})).collect()))
}

#[derive(Deserialize)]
pub struct FieldBody {
    name: String,
    #[serde(default)]
    data_type: String,
    #[serde(default)]
    options: Vec<String>,
}

fn clean_field(b: &FieldBody) -> ApiResult<(String, String)> {
    let name = b.name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err(bad("Name: 1–60 Zeichen"));
    }
    let opts: Vec<String> = b.options.iter().map(|o| o.trim().chars().take(80).collect::<String>()).filter(|o| !o.is_empty()).collect::<Vec<_>>();
    if opts.len() > 100 {
        return Err(bad("Höchstens 100 Auswahlmöglichkeiten"));
    }
    Ok((name.to_string(), serde_json::to_string(&opts).map_err(anyhow::Error::from)?))
}

pub async fn field_create(State(state): State<AppState>, user: CurrentUser, Path(space): Path<String>, Json(b): Json<FieldBody>) -> ApiResult<Json<Value>> {
    require_space(&state, &user, &space, Role::Editor).await?;
    if !TYPES.contains(&b.data_type.as_str()) {
        return Err(bad("Unbekannter Feldtyp"));
    }
    let (name, options) = clean_field(&b)?;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM custom_fields WHERE space_id = ?").bind(&space).fetch_one(&state.db).await?;
    if count >= 100 {
        return Err(bad("Höchstens 100 Felder je Bereich"));
    }
    let id = new_id();
    sqlx::query("INSERT INTO custom_fields (id, space_id, name, data_type, options, created_at) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(&id)
        .bind(&space)
        .bind(&name)
        .bind(&b.data_type)
        .bind(&options)
        .bind(now())
        .execute(&state.db)
        .await
        .map_err(|_| bad("Ein Feld mit diesem Namen gibt es schon"))?;
    Ok(Json(json!({"id": id})))
}

pub async fn field_update(State(state): State<AppState>, user: CurrentUser, Path((space, fid)): Path<(String, String)>, Json(b): Json<FieldBody>) -> ApiResult<Json<Value>> {
    require_space(&state, &user, &space, Role::Editor).await?;
    let (name, options) = clean_field(&b)?;
    let r = sqlx::query("UPDATE custom_fields SET name = ?, options = ? WHERE id = ? AND space_id = ?")
        .bind(&name)
        .bind(&options)
        .bind(&fid)
        .bind(&space)
        .execute(&state.db)
        .await
        .map_err(|_| bad("Ein Feld mit diesem Namen gibt es schon"))?;
    if r.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(Json(json!({"ok": true})))
}

pub async fn field_delete(State(state): State<AppState>, user: CurrentUser, Path((space, fid)): Path<(String, String)>) -> ApiResult<Json<Value>> {
    require_space(&state, &user, &space, Role::Editor).await?;
    sqlx::query("DELETE FROM custom_fields WHERE id = ? AND space_id = ?").bind(&fid).bind(&space).execute(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

/// Werte eines Dokuments: `[{field_id, value}]`
pub async fn values_of(db: &sqlx::SqlitePool, doc: &str) -> ApiResult<Vec<Value>> {
    // Nur Felder des Bereichs, in dem das Dokument jetzt liegt: Nach dem Verschieben gehen Werte aus
    // dem alten Bereich niemanden im neuen etwas an (sie bleiben, falls es zurückverschoben wird).
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT x.field_id, x.value FROM document_fields x JOIN documents d ON d.id = x.document_id JOIN custom_fields f ON f.id = x.field_id AND f.space_id = d.space_id WHERE x.document_id = ?",
    )
    .bind(doc).fetch_all(db).await?;
    Ok(rows.into_iter().map(|(f, v)| json!({"field_id": f, "value": v})).collect())
}

fn normalize(data_type: &str, options: &str, raw: &str) -> Result<String, String> {
    let v = raw.trim();
    Ok(match data_type {
        "text" => {
            if v.chars().count() > 2000 {
                return Err("Text zu lang (höchstens 2000 Zeichen)".into());
            }
            v.to_string()
        }
        "number" => v.replace(',', ".").parse::<f64>().ok().filter(|n| n.is_finite()).map(|n| n.to_string()).ok_or("keine Zahl")?,
        "money" => {
            let n: f64 = v.replace('€', "").replace(' ', "").replace('.', "").replace(',', ".").parse().map_err(|_| "kein Betrag".to_string())?;
            format!("{:.2}", n)
        }
        "date" => {
            if !crate::documents::valid_date(v) {
                return Err("kein gültiges Datum".into());
            }
            v.to_string()
        }
        "boolean" => match v {
            "true" | "1" | "ja" => "true".into(),
            "false" | "0" | "nein" => "false".into(),
            _ => return Err("ja oder nein".into()),
        },
        "url" => {
            if !(v.starts_with("https://") || v.starts_with("http://")) || v.len() > 2000 {
                return Err("Link muss mit https:// beginnen".into());
            }
            v.to_string()
        }
        "select" => {
            let opts: Vec<String> = serde_json::from_str(options).unwrap_or_default();
            if !opts.iter().any(|o| o == v) {
                return Err("nicht in der Auswahl".into());
            }
            v.to_string()
        }
        _ => return Err("unbekannter Typ".into()),
    })
}

#[derive(Deserialize)]
pub struct ValuesBody {
    values: Vec<FieldValue>,
}

#[derive(Deserialize)]
pub struct FieldValue {
    field_id: String,
    /// null oder leer = Feld vom Dokument entfernen
    value: Option<String>,
}

pub async fn set_values(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>, Json(b): Json<ValuesBody>) -> ApiResult<Json<Value>> {
    let (space, _) = access(&state, &user, &id, Role::Editor).await?;
    if b.values.len() > 100 {
        return Err(bad("Zu viele Felder"));
    }
    let defs: Vec<(String, String, String, String)> = sqlx::query_as("SELECT id, name, data_type, options FROM custom_fields WHERE space_id = ?").bind(&space).fetch_all(&state.db).await?;
    let defs: HashMap<&str, (&str, &str, &str)> = defs.iter().map(|(i, n, t, o)| (i.as_str(), (n.as_str(), t.as_str(), o.as_str()))).collect();
    let mut tx = state.db.begin().await?;
    for v in &b.values {
        // Nur Felder dieses Bereichs
        let Some((name, ty, opts)) = defs.get(v.field_id.as_str()) else {
            return Err(bad("Feld gehört nicht zu diesem Bereich"));
        };
        match v.value.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            None => {
                sqlx::query("DELETE FROM document_fields WHERE document_id = ? AND field_id = ?").bind(&id).bind(&v.field_id).execute(&mut *tx).await?;
            }
            Some(raw) => {
                let val = normalize(ty, opts, raw).map_err(|e| bad(format!("{name}: {e}")))?;
                sqlx::query("INSERT INTO document_fields (document_id, field_id, value) VALUES (?, ?, ?) ON CONFLICT (document_id, field_id) DO UPDATE SET value = excluded.value")
                    .bind(&id)
                    .bind(&v.field_id)
                    .bind(&val)
                    .execute(&mut *tx)
                    .await?;
            }
        }
    }
    tx.commit().await?;
    crate::audit::log(&state.db, Some(&user.id), Some(&space), "document.fields", &id, "").await;
    Ok(Json(json!({"ok": true, "values": values_of(&state.db, &id).await?})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_values() {
        assert_eq!(normalize("money", "[]", "1.234,50 €").unwrap(), "1234.50");
        assert_eq!(normalize("number", "[]", "3,5").unwrap(), "3.5");
        assert!(normalize("number", "[]", "abc").is_err());
        assert!(normalize("date", "[]", "2026-02-30").is_err());
        assert_eq!(normalize("date", "[]", "2026-02-28").unwrap(), "2026-02-28");
        assert!(normalize("url", "[]", "javascript:alert(1)").is_err());
        assert_eq!(normalize("select", r#"["A","B"]"#, "B").unwrap(), "B");
        assert!(normalize("select", r#"["A","B"]"#, "C").is_err());
        assert_eq!(normalize("boolean", "[]", "ja").unwrap(), "true");
    }

    #[test]
    fn similar_terms() {
        let t = top_terms("Hausratversicherung Beitragsrechnung", "Ihre Hausratversicherung bei der Allianz. Sehr geehrte Damen und Herren, Beitrag 2026 Hausratversicherung");
        assert_eq!(t[0], "hausratversicherung");
        assert!(t.contains(&"allianz".to_string()));
        assert!(!t.contains(&"damen".to_string()));
    }

    #[test]
    fn pdf_rotate_and_delete() {
        use lopdf::{dictionary, Document, Object, Stream};
        // Kleines PDF mit 3 Seiten bauen
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut kids = Vec::new();
        for _ in 0..3 {
            let content = doc.add_object(Stream::new(dictionary! {}, b"".to_vec()));
            let page = doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages_id, "Contents" => content, "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()] });
            kids.push(Object::Reference(page));
        }
        doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => 3 }));
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog);
        let mut data = Vec::new();
        doc.save_to(&mut data).unwrap();

        let out = edit_pdf(&data, &BTreeMap::from([(1, 90), (3, 270)]), &[2]).unwrap();
        let d = Document::load_mem(&out).unwrap();
        let pages = d.get_pages();
        assert_eq!(pages.len(), 2);
        let rot = |n: u32| d.get_object(pages[&n]).unwrap().as_dict().unwrap().get(b"Rotate").unwrap().as_i64().unwrap();
        assert_eq!(rot(1), 90);
        assert_eq!(rot(2), 270);
        assert!(edit_pdf(&data, &BTreeMap::new(), &[1, 2, 3]).is_err());
        assert!(edit_pdf(&data, &BTreeMap::from([(9, 90)]), &[]).is_err());

        // Seitenbaum im Kreis: Fehler statt Endlosschleife
        doc.objects.get_mut(&pages_id).unwrap().as_dict_mut().unwrap().set("Parent", pages_id);
        let mut data = Vec::new();
        doc.save_to(&mut data).unwrap();
        assert!(edit_pdf(&data, &BTreeMap::new(), &[1]).is_err());
    }
}
