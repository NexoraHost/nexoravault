//! Umzug aus Paperless-ngx über dessen REST-API.
//!
//! Übernommen werden: Originaldatei, durchsuchbare Archivversion, Titel, Datum, erkannter Text,
//! Tags (mit Farbe), Korrespondenten, Dokumentarten und Notizen. Doppelte Dokumente
//! (gleiche Datei oder schon importiert) werden übersprungen – der Import lässt sich also
//! gefahrlos wiederholen, z. B. nach einem Abbruch.
//!
//! Das API-Token wird nur für die Dauer des Imports im Speicher gehalten, nie gespeichert.

use crate::{
    auth::{require_space, CurrentUser, Role},
    documents::{ingest, Ingested, NewDoc},
    error::{bad, ApiError, ApiResult},
    spaces::{insert_meta_new, set_rule, MatchRule, Meta},
    state::{new_id, now, AppState},
};
use axum::{
    extract::{Query, State},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::HashMap, time::Duration};

const MAX_FILE: usize = 200 * 1024 * 1024;
const MAX_JSON: usize = 64 * 1024 * 1024;

#[derive(Deserialize)]
pub struct StartBody {
    space_id: String,
    url: String,
    token: String,
}

#[derive(Clone)]
struct Client {
    http: reqwest::Client,
    base: String,
    token: String,
}

impl Client {
    async fn new(url: &str, token: &str, allow_internal: bool) -> ApiResult<Self> {
        let base = url.trim().trim_end_matches('/').trim_end_matches("/api").to_string();
        let parsed = reqwest::Url::parse(&base).map_err(|_| bad("Ungültige Adresse, z. B. https://paperless.example.com"))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(bad("Adresse muss mit http:// oder https:// beginnen"));
        }
        if token.trim().is_empty() {
            return Err(bad("API-Token fehlt"));
        }
        // Ziel prüfen und die geprüften Adressen festnageln; keine Weiterleitungen (sonst könnte
        // ein präparierter Server auf interne Dienste umleiten).
        let addrs = crate::net::check(&parsed, allow_internal).await.map_err(bad)?;
        let mut builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(300))
            .connect_timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .user_agent("NexoraVault-Import");
        if let Some(host) = parsed.host_str().filter(|h| h.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_err()) {
            builder = builder.resolve_to_addrs(host, &addrs);
        }
        let http = builder.build().map_err(anyhow::Error::from)?;
        Ok(Self { http, base, token: token.trim().to_string() })
    }

    async fn json(&self, path: &str) -> anyhow::Result<Value> {
        let res = self.http.get(format!("{}{}", self.base, path)).header("Authorization", format!("Token {}", self.token)).header("Accept", "application/json").send().await?;
        match res.status().as_u16() {
            200 => {
                // Antwort begrenzen (Listen mit 100 Einträgen inkl. Text sind wenige MB)
                let mut res = res;
                let mut body = Vec::new();
                while let Some(chunk) = res.chunk().await? {
                    body.extend_from_slice(&chunk);
                    anyhow::ensure!(body.len() <= MAX_JSON, "Antwort von Paperless ist zu groß");
                }
                Ok(serde_json::from_slice(&body)?)
            }
            301 | 302 | 303 | 307 | 308 => anyhow::bail!("Paperless leitet weiter – bitte die endgültige Adresse eingeben (z. B. mit https://)"),
            401 | 403 => anyhow::bail!("Paperless lehnt das Token ab (HTTP {})", res.status().as_u16()),
            404 => anyhow::bail!("Unter dieser Adresse wurde keine Paperless-API gefunden"),
            s => anyhow::bail!("Paperless antwortet mit HTTP {s}"),
        }
    }

    async fn bytes(&self, path: &str) -> anyhow::Result<Vec<u8>> {
        let mut res = self.http.get(format!("{}{}", self.base, path)).header("Authorization", format!("Token {}", self.token)).send().await?;
        anyhow::ensure!(res.status().is_success(), "Paperless antwortet beim Herunterladen mit HTTP {}", res.status().as_u16());
        let mut out = Vec::new();
        while let Some(chunk) = res.chunk().await? {
            out.extend_from_slice(&chunk);
            anyhow::ensure!(out.len() <= MAX_FILE, "Datei größer als 200 MB");
        }
        Ok(out)
    }

    /// Alle Seiten einer Liste (Tags, Korrespondenten …).
    async fn all(&self, path: &str) -> anyhow::Result<Vec<Value>> {
        let mut out = Vec::new();
        for page in 1..=1000 {
            let v = self.json(&format!("{path}?page_size=100&page={page}")).await?;
            let results = v["results"].as_array().cloned().unwrap_or_default();
            out.extend(results);
            if v["next"].is_null() {
                break;
            }
        }
        Ok(out)
    }
}

/// Verbindung prüfen, Job anlegen und Import im Hintergrund starten.
pub async fn start(State(state): State<AppState>, user: CurrentUser, Json(b): Json<StartBody>) -> ApiResult<Json<Value>> {
    if b.space_id.trim().is_empty() {
        return Err(bad("Bitte einen Bereich auswählen"));
    }
    require_space(&state, &user, &b.space_id, Role::Owner).await?;
    let running: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM import_jobs WHERE space_id = ? AND status = 'running')").bind(&b.space_id).fetch_one(&state.db).await?;
    if running {
        return Err(ApiError::Conflict("In diesen Bereich läuft schon ein Import".into()));
    }
    // Ein Import hält große Dateien im Speicher: auf der ganzen Installation höchstens zwei gleichzeitig
    let all: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM import_jobs WHERE status = 'running'").fetch_one(&state.db).await?;
    if all >= 2 {
        return Err(ApiError::Conflict("Gerade laufen schon zwei Importe – bitte warte, bis einer fertig ist".into()));
    }
    let client = Client::new(&b.url, &b.token, user.is_admin).await?;
    let probe = client.json("/api/documents/?page_size=1").await.map_err(|e| bad(format!("Verbindung zu Paperless fehlgeschlagen: {}", crate::net::explain(&e))))?;
    let total = probe["count"].as_i64().ok_or_else(|| bad("Das sieht nicht nach Paperless-ngx aus (keine Dokumentenliste)"))?;
    let id = new_id();
    sqlx::query("INSERT INTO import_jobs (id, space_id, kind, source, total, created_by, created_at) VALUES (?, ?, 'paperless', ?, ?, ?, ?)")
        .bind(&id)
        .bind(&b.space_id)
        .bind(&client.base)
        .bind(total)
        .bind(&user.id)
        .bind(now())
        .execute(&state.db)
        .await?;
    crate::audit::log(&state.db, Some(&user.id), Some(&b.space_id), "import.paperless", &id, &client.base).await;
    let (st, job, space, uid) = (state.clone(), id.clone(), b.space_id.clone(), user.id.clone());
    tokio::spawn(async move {
        let result = run(&st, &job, &space, &uid, client).await;
        let (status, msg) = match result {
            Ok(()) => ("done", String::new()),
            Err(e) => {
                tracing::warn!("Paperless-Import: {e:#}");
                let ours = e.chain().count() == 1 && e.to_string().starts_with("Paperless");
                ("failed", if ours { e.to_string() } else { format!("Der Import wurde abgebrochen – Verbindung zu Paperless: {} Starte den Import einfach noch einmal – schon übernommene Dokumente werden übersprungen.", crate::net::explain(&e)) })
            }
        };
        let _ = sqlx::query("UPDATE import_jobs SET status = ?, message = ?, finished_at = ? WHERE id = ?").bind(status).bind(msg).bind(now()).bind(&job).execute(&st.db).await;
    });
    Ok(Json(json!({"id": id, "total": total})))
}

fn id_of(v: &Value) -> Option<i64> {
    v.as_i64()
}

/// Paperless: 0 keine, 1 irgendein Wort, 2 alle Wörter, 3 exakt, 4 Regex, 5 ungefähr, 6 automatisch.
fn paperless_rule(item: &Value) -> Option<MatchRule> {
    let algo = match item["matching_algorithm"].as_i64()? {
        0 => "none",
        1 => "any",
        2 => "all",
        3 => "literal",
        4 => "regex",
        5 => "fuzzy",
        6 => "auto",
        _ => return None,
    };
    Some(MatchRule {
        match_algo: algo.into(),
        match_text: item["match"].as_str().unwrap_or("").chars().take(1000).collect(),
        match_insensitive: item["is_insensitive"].as_bool().unwrap_or(true),
        is_inbox: item["is_inbox_tag"].as_bool().unwrap_or(false),
    })
}

async fn map_meta(state: &AppState, client: &Client, space: &str, user: &str, path: &str, meta: Meta) -> anyhow::Result<(HashMap<i64, String>, usize)> {
    let mut map = HashMap::new();
    let mut new = 0;
    for item in client.all(path).await? {
        let (Some(pid), Some(name)) = (id_of(&item["id"]), item["name"].as_str()) else { continue };
        let name: String = name.trim().chars().take(60).collect();
        if name.is_empty() {
            continue;
        }
        let color = item["color"].as_str();
        let (ours, created) = insert_meta_new(&state.db, space, meta, &name, color).await.map_err(|e| anyhow::anyhow!("{e}"))?;
        new += created as usize;
        // Schon vorhandener Speicherpfad mit Standardvorlage: Vorlage aus Paperless übernehmen
        if let (false, Meta::Paths, Some(path)) = (created, meta, item["path"].as_str()) {
            let path = path.trim();
            if path != crate::mirror::DEFAULT_TEMPLATE && crate::mirror::validate(path).is_ok() {
                sqlx::query("UPDATE storage_paths SET path = ? WHERE id = ? AND path = ?").bind(path).bind(&ours).bind(crate::mirror::DEFAULT_TEMPLATE).execute(&state.db).await?;
            }
        }
        // Zuordnungsregel aus Paperless übernehmen (nur bei neu angelegten Einträgen)
        if created {
            // Speicherpfad: Vorlage übernehmen, wenn wir sie verstehen
            if let (Meta::Paths, Some(path)) = (meta, item["path"].as_str()) {
                let path = path.trim();
                let path = if crate::mirror::validate(path).is_ok() { path } else { crate::mirror::DEFAULT_TEMPLATE };
                sqlx::query("UPDATE storage_paths SET path = ? WHERE id = ?").bind(path).bind(&ours).execute(&state.db).await?;
            }
            if let Some(rule) = paperless_rule(&item) {
                if let Err(e) = set_rule(&state.db, meta, &ours, &rule).await {
                    tracing::warn!("Regel für {name} nicht übernommen: {e}");
                }
            }
            if let Meta::Tags = meta {
                if let Err(e) = crate::spaces::sync_tag(&state.db, user, space, &ours, None).await {
                    tracing::warn!("Tag {name} nicht in die anderen Bereiche übernommen: {e:?}");
                }
            }
        }
        map.insert(pid, ours);
    }
    Ok((map, new))
}

async fn bump(state: &AppState, job: &str, col: &str) {
    let _ = sqlx::query(&format!("UPDATE import_jobs SET {col} = {col} + 1 WHERE id = ?")).bind(job).execute(&state.db).await;
}

async fn run(state: &AppState, job: &str, space: &str, user: &str, client: Client) -> anyhow::Result<()> {
    let (tags, nt) = map_meta(state, &client, space, user, "/api/tags/", Meta::Tags).await?;
    let (correspondents, nc) = map_meta(state, &client, space, user, "/api/correspondents/", Meta::Correspondents).await?;
    let (types, ny) = map_meta(state, &client, space, user, "/api/document_types/", Meta::Types).await?;
    // Ältere Paperless-Versionen kennen keine Speicherpfade
    let (paths, np) = map_meta(state, &client, space, user, "/api/storage_paths/", Meta::Paths).await.unwrap_or_default();
    let summary = format!(
        "Zugeordnet: {} Tags ({nt} neu), {} Absender ({nc} neu), {} Dokumentarten ({ny} neu), {} Speicherpfade ({np} neu)",
        tags.len(),
        correspondents.len(),
        types.len(),
        paths.len()
    );
    let _ = sqlx::query("UPDATE import_jobs SET summary = ? WHERE id = ?").bind(&summary).bind(job).execute(&state.db).await;
    let mut errors = Vec::new();
    for page in 1..=100_000 {
        let v = client.json(&format!("/api/documents/?page_size=25&page={page}&ordering=id")).await?;
        let docs = v["results"].as_array().cloned().unwrap_or_default();
        for d in &docs {
            let Some(pid) = id_of(&d["id"]) else { continue };
            let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM documents WHERE space_id = ? AND paperless_id = ?)").bind(space).bind(pid).fetch_one(&state.db).await?;
            if exists {
                bump(state, job, "skipped").await;
                continue;
            }
            match import_one(state, &client, space, user, d, pid, &tags, &correspondents, &types, &paths).await {
                Ok(true) => bump(state, job, "imported").await,
                Ok(false) => bump(state, job, "skipped").await,
                Err(e) => {
                    tracing::warn!("Paperless-Dokument {pid}: {e:#}");
                    if errors.len() < 20 {
                        tracing::warn!("Paperless-Dokument {pid}: {e:#}");
                        errors.push(format!("Paperless-Dokument Nr. {pid} konnte nicht übernommen werden."));
                    }
                    bump(state, job, "failed").await;
                }
            }
        }
        if v["next"].is_null() || docs.is_empty() {
            break;
        }
    }
    if !errors.is_empty() {
        let _ = sqlx::query("UPDATE import_jobs SET message = ? WHERE id = ?").bind(errors.join("\n")).bind(job).execute(&state.db).await;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn import_one(
    state: &AppState,
    client: &Client,
    space: &str,
    user: &str,
    d: &Value,
    pid: i64,
    tags: &HashMap<i64, String>,
    correspondents: &HashMap<i64, String>,
    types: &HashMap<i64, String>,
    paths: &HashMap<i64, String>,
) -> anyhow::Result<bool> {
    let original = client.bytes(&format!("/api/documents/{pid}/download/?original=true")).await?;
    let archive = if d["archived_file_name"].as_str().is_some_and(|s| !s.is_empty()) { client.bytes(&format!("/api/documents/{pid}/download/")).await.ok() } else { None };
    let name = d["original_file_name"].as_str().filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| format!("paperless-{pid}.pdf"));
    let date = d["created_date"].as_str().or(d["created"].as_str()).map(|s| s.chars().take(10).collect::<String>()).filter(|s| crate::documents::valid_date(s));
    let notes = match &d["notes"] {
        Value::Array(items) => items.iter().filter_map(|n| n["note"].as_str()).collect::<Vec<_>>().join("\n\n"),
        _ => String::new(),
    };
    let meta = NewDoc {
        title: d["title"].as_str().map(|t| t.chars().take(200).collect()),
        doc_date: date,
        correspondent_id: id_of(&d["correspondent"]).and_then(|c| correspondents.get(&c).cloned()),
        doc_type_id: id_of(&d["document_type"]).and_then(|t| types.get(&t).cloned()),
        storage_path_id: id_of(&d["storage_path"]).and_then(|t| paths.get(&t).cloned()),
        tag_ids: d["tags"].as_array().map(|a| a.iter().filter_map(id_of).filter_map(|t| tags.get(&t).cloned()).collect()).unwrap_or_default(),
        notes,
        source: "paperless",
        paperless_id: Some(pid),
        content: d["content"].as_str().map(str::to_string).filter(|c| !c.trim().is_empty()),
        added_at: d["added"].as_str().and_then(|a| chrono::DateTime::parse_from_rfc3339(a).ok()).map(|a| a.to_utc().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
        archive,
    };
    match ingest(state, space, Some(user), &name, original, meta).await.map_err(|e| anyhow::anyhow!("{e}"))? {
        Ingested::Created(_) => Ok(true),
        Ingested::Duplicate(existing) => {
            // Gleiche Datei schon vorhanden (z. B. vorher hochgeladen): nur die Herkunft merken.
            let _ = sqlx::query("UPDATE documents SET paperless_id = ? WHERE id = ? AND paperless_id IS NULL").bind(pid).bind(existing).execute(&state.db).await;
            Ok(false)
        }
    }
}

#[derive(Serialize, sqlx::FromRow)]
pub struct JobRow {
    id: String,
    space_id: String,
    kind: String,
    source: String,
    status: String,
    total: i64,
    imported: i64,
    skipped: i64,
    failed: i64,
    message: String,
    summary: String,
    created_at: String,
    finished_at: Option<String>,
}

#[derive(Deserialize)]
pub struct JobsQuery {
    space: Option<String>,
}

pub async fn jobs(State(state): State<AppState>, user: CurrentUser, Query(q): Query<JobsQuery>) -> ApiResult<Json<Vec<JobRow>>> {
    let rows = sqlx::query_as(
        "SELECT id, space_id, kind, source, status, total, imported, skipped, failed, message, summary, created_at, finished_at FROM import_jobs
         WHERE space_id IN (SELECT space_id FROM space_members WHERE user_id = ? AND role = 'owner') AND (? IS NULL OR space_id = ?)
         ORDER BY created_at DESC LIMIT 20",
    )
    .bind(&user.id)
    .bind(&q.space)
    .bind(&q.space)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(rows))
}
