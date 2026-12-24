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
    slots::{Full, Slots},
    spaces::{insert_meta_new, set_rule, MatchRule, Meta},
    state::{new_id, now, AppState},
};
use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::{
    de::{DeserializeOwned, IgnoredAny, SeqAccess, Visitor},
    Deserialize, Deserializer, Serialize,
};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    marker::PhantomData,
    time::{Duration, Instant},
};
use tokio::sync::watch;

const MAX_FILE: usize = 200 * 1024 * 1024;
/// Dokumentseiten (25 Stück mit komplettem Text) bzw. Listen von Tags, Absendern … (100 Stück)
const MAX_DOCS_JSON: usize = 64 * 1024 * 1024;
const MAX_LIST_JSON: usize = 8 * 1024 * 1024;
/// So viele Tags, Absender usw. (je Art) übernehmen wir höchstens
const MAX_ITEMS: usize = 20_000;
/// Wie bei der eigenen Texterkennung und beim Bearbeiten von Notizen
const MAX_TEXT_CHARS: usize = 2_000_000;
const MAX_NOTES_BYTES: usize = 20_000;

/// Ein Import hält große Dateien im Speicher: auf der ganzen Installation höchstens zwei
/// gleichzeitig, je Benutzer einer. Der Platz gilt vom ersten Abruf bis zum Ende des Imports.
static SLOTS: Slots = Slots::new(2, 1);
/// Ein Import darf lange dauern (große Archive), aber nicht ewig einen Platz belegen.
const MAX_DURATION: Duration = Duration::from_secs(3 * 86400);
/// So lange darf er ohne ein einziges fertiges Dokument bleiben.
const MAX_IDLE: Duration = Duration::from_secs(30 * 60);

// ------------------------------------------------------------------ Antworten von Paperless
// Nur die Felder, die wir brauchen – und begrenzt, denn die Gegenseite bestimmt den Inhalt.

#[derive(Deserialize)]
#[serde(bound = "T: DeserializeOwned")]
struct Page<T> {
    #[serde(default)]
    count: Option<i64>,
    #[serde(default)]
    next: Option<IgnoredAny>,
    #[serde(default = "Vec::new", deserialize_with = "page_items")]
    results: Vec<T>,
}

#[derive(Deserialize)]
struct Item {
    #[serde(default)]
    id: Option<i64>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    matching_algorithm: Option<i64>,
    #[serde(default, rename = "match")]
    match_text: Option<String>,
    #[serde(default)]
    is_insensitive: Option<bool>,
    #[serde(default)]
    is_inbox_tag: Option<bool>,
}

#[derive(Deserialize)]
struct Doc {
    #[serde(default)]
    id: Option<i64>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    created: Option<String>,
    #[serde(default)]
    created_date: Option<String>,
    #[serde(default)]
    added: Option<String>,
    #[serde(default)]
    original_file_name: Option<String>,
    #[serde(default)]
    archived_file_name: Option<String>,
    #[serde(default)]
    correspondent: Option<i64>,
    #[serde(default)]
    document_type: Option<i64>,
    #[serde(default)]
    storage_path: Option<i64>,
    #[serde(default, deserialize_with = "some_items")]
    tags: Vec<i64>,
    #[serde(default, deserialize_with = "some_items")]
    notes: Vec<Note>,
}

#[derive(Deserialize)]
struct Note {
    #[serde(default)]
    note: Option<String>,
}

/// Liste mit höchstens 1000 Einträgen. `strict`: mehr ist ein Fehler, sonst wird der Rest überlesen.
struct Bounded<T>(bool, PhantomData<T>);

impl<'de, T: Deserialize<'de>> Visitor<'de> for Bounded<T> {
    type Value = Vec<T>;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("eine Liste")
    }
    fn visit_unit<E>(self) -> Result<Vec<T>, E> {
        Ok(vec![])
    }
    /// Sehr alte Paperless-Versionen liefern Notizen als Text – die übernehmen wir wie bisher nicht.
    fn visit_str<E>(self, _: &str) -> Result<Vec<T>, E> {
        Ok(vec![])
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
        let mut out = Vec::new();
        while out.len() < 1000 {
            match seq.next_element()? {
                Some(x) => out.push(x),
                None => return Ok(out),
            }
        }
        while seq.next_element::<IgnoredAny>()?.is_some() {
            if self.0 {
                return Err(serde::de::Error::custom("zu viele Einträge auf einer Seite"));
            }
        }
        Ok(out)
    }
}

fn page_items<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    d.deserialize_any(Bounded(true, PhantomData))
}

fn some_items<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    d.deserialize_any(Bounded(false, PhantomData))
}

/// Der Import soll nicht weiterlaufen (abgebrochen, Rechte entzogen, zu lange). Text für die Oberfläche.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
struct Stop(String);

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
    /// Wird gesetzt, wenn der laufende Import enden soll (siehe [`watch_job`])
    stop: Option<watch::Receiver<Option<Stop>>>,
}

impl Client {
    async fn new(url: &str, token: &str, allow_internal: bool) -> ApiResult<Self> {
        let base = url.trim().trim_end_matches('/').trim_end_matches("/api").to_string();
        let parsed = reqwest::Url::parse(&base).map_err(|_| bad("Ungültige Adresse, z. B. https://paperless.example.com"))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(bad("Adresse muss mit http:// oder https:// beginnen"));
        }
        if parsed.query().is_some() || parsed.fragment().is_some() || !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(bad("Bitte nur die Adresse eingeben – ohne ?, # und ohne Zugangsdaten, z. B. https://paperless.example.com"));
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
        Ok(Self { http, base, token: token.trim().to_string(), stop: None })
    }

    /// Abruf, der sofort endet, wenn der Import enden soll – auch mitten in einer langsamen Antwort.
    async fn or_stop<T>(&self, work: impl std::future::Future<Output = anyhow::Result<T>>) -> anyhow::Result<T> {
        let Some(mut stop) = self.stop.clone() else { return work.await };
        let stopped = async {
            match stop.wait_for(|s| s.is_some()).await {
                Ok(s) => s.clone().unwrap_or_else(|| Stop(String::new())),
                Err(_) => Stop("Der Import wurde beendet.".into()),
            }
        };
        tokio::select! {
            r = work => r,
            s = stopped => Err(s.into()),
        }
    }

    async fn json<T: DeserializeOwned>(&self, path: &str, max: usize) -> anyhow::Result<T> {
        self.or_stop(async {
            let mut res = self.http.get(format!("{}{}", self.base, path)).header("Authorization", format!("Token {}", self.token)).header("Accept", "application/json").send().await?;
            match res.status().as_u16() {
                200 => {
                    let mut body = Vec::new();
                    while let Some(chunk) = res.chunk().await? {
                        anyhow::ensure!(body.len() + chunk.len() <= max, "Paperless schickt eine zu große Antwort");
                        body.extend_from_slice(&chunk);
                    }
                    Ok(serde_json::from_slice(&body)?)
                }
                301 | 302 | 303 | 307 | 308 => anyhow::bail!("Paperless leitet weiter – bitte die endgültige Adresse eingeben (z. B. mit https://)"),
                401 | 403 => anyhow::bail!("Paperless lehnt das Token ab (HTTP {})", res.status().as_u16()),
                404 => anyhow::bail!("Unter dieser Adresse wurde keine Paperless-API gefunden"),
                s => anyhow::bail!("Paperless antwortet mit HTTP {s}"),
            }
        })
        .await
    }

    async fn bytes(&self, path: &str) -> anyhow::Result<Vec<u8>> {
        self.or_stop(async {
            let mut res = self.http.get(format!("{}{}", self.base, path)).header("Authorization", format!("Token {}", self.token)).send().await?;
            anyhow::ensure!(res.status().is_success(), "Paperless antwortet beim Herunterladen mit HTTP {}", res.status().as_u16());
            let mut out = Vec::new();
            while let Some(chunk) = res.chunk().await? {
                anyhow::ensure!(out.len() + chunk.len() <= MAX_FILE, "Datei größer als 200 MB");
                out.extend_from_slice(&chunk);
            }
            Ok(out)
        })
        .await
    }

    /// Alle Seiten einer Liste (Tags, Korrespondenten …).
    async fn all(&self, path: &str) -> anyhow::Result<Vec<Item>> {
        let mut out: Vec<Item> = Vec::new();
        for page in 1..=1000 {
            let v: Page<Item> = self.json(&format!("{path}?page_size=100&page={page}"), MAX_LIST_JSON).await?;
            let done = v.next.is_none() || v.results.is_empty();
            anyhow::ensure!(out.len() + v.results.len() <= MAX_ITEMS, "Paperless liefert mehr als {MAX_ITEMS} Einträge in einer Liste");
            // Lange Texte gleich hier kürzen, nicht erst nach der letzten Seite
            out.extend(v.results.into_iter().map(|i| Item {
                name: i.name.map(|n| cut(n.trim(), 60)),
                color: i.color.map(|c| cut(&c, 20)),
                path: i.path.map(|p| cut(p.trim(), 400)),
                match_text: i.match_text.map(|m| cut(&m, 1000)),
                ..i
            }));
            if done {
                break;
            }
        }
        Ok(out)
    }
}

fn cut(s: &str, chars: usize) -> String {
    s.chars().take(chars).collect()
}

/// Wie viele Bytes von `s` höchstens `max` sind, ohne ein Zeichen zu zerschneiden
fn cut_bytes(mut s: String, max: usize) -> String {
    if s.len() > max {
        let mut end = max;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
    }
    s
}

/// Darf der Import noch in den Bereich schreiben? Nicht mehr, wenn er abgebrochen wurde oder der
/// Benutzer gesperrt bzw. kein Besitzer mehr ist. Vor jedem Schreiben geprüft.
async fn still_allowed(state: &AppState, job: &str, space: &str, user: &str) -> anyhow::Result<()> {
    let status: Option<String> = sqlx::query_scalar("SELECT status FROM import_jobs WHERE id = ?").bind(job).fetch_optional(&state.db).await?;
    if status.as_deref() != Some("running") {
        return Err(Stop("Der Import wurde abgebrochen.".into()).into());
    }
    let owner: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM space_members m JOIN users u ON u.id = m.user_id WHERE m.space_id = ? AND m.user_id = ? AND m.role = 'owner' AND u.disabled = 0)")
        .bind(space)
        .bind(user)
        .fetch_one(&state.db)
        .await?;
    if !owner {
        return Err(Stop("Der Import wurde beendet, weil der Benutzer nicht mehr Besitzer dieses Bereichs ist.".into()).into());
    }
    Ok(())
}

/// Läuft neben dem Import und liefert den Grund, wenn er enden soll.
async fn watch_job(state: &AppState, job: &str, space: &str, user: &str) -> Stop {
    let start = Instant::now();
    let mut progress = (0i64, Instant::now());
    loop {
        tokio::time::sleep(Duration::from_secs(3)).await;
        if let Err(e) = still_allowed(state, job, space, user).await {
            if let Ok(stop) = e.downcast::<Stop>() {
                return stop;
            }
        }
        let done: i64 = sqlx::query_scalar("SELECT imported + skipped FROM import_jobs WHERE id = ?").bind(job).fetch_optional(&state.db).await.ok().flatten().unwrap_or(progress.0);
        if done != progress.0 {
            progress = (done, Instant::now());
        }
        if progress.1.elapsed() > MAX_IDLE {
            return Stop("Paperless hat zu lange kein Dokument mehr geliefert. Starte den Import einfach noch einmal – schon übernommene Dokumente werden übersprungen.".into());
        }
        if start.elapsed() > MAX_DURATION {
            return Stop("Der Import lief länger als drei Tage und wurde beendet. Starte ihn einfach noch einmal – schon übernommene Dokumente werden übersprungen.".into());
        }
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
    // Platz schon vor dem ersten Abruf belegen – sonst kämen viele Starts gleichzeitig durch
    let slot = SLOTS.take(&user.id).map_err(|full| {
        ApiError::Conflict(match full {
            Full::User => "Bei dir läuft schon ein Import – bitte warte, bis er fertig ist, oder brich ihn ab".into(),
            Full::All => "Gerade laufen schon zwei Importe – bitte warte, bis einer fertig ist".into(),
        })
    })?;
    let mut client = Client::new(&b.url, &b.token, user.is_admin).await?;
    let probe: Page<IgnoredAny> =
        client.json("/api/documents/?page_size=1", MAX_LIST_JSON).await.map_err(|e| bad(format!("Verbindung zu Paperless fehlgeschlagen: {}", crate::net::explain(&e))))?;
    let total = probe.count.ok_or_else(|| bad("Das sieht nicht nach Paperless-ngx aus (keine Dokumentenliste)"))?;
    let id = new_id();
    let created = sqlx::query(
        "INSERT INTO import_jobs (id, space_id, kind, source, total, created_by, created_at)
         SELECT ?, ?, 'paperless', ?, ?, ?, ? WHERE NOT EXISTS (SELECT 1 FROM import_jobs WHERE space_id = ? AND status = 'running')",
    )
    .bind(&id)
    .bind(&b.space_id)
    .bind(&client.base)
    .bind(total)
    .bind(&user.id)
    .bind(now())
    .bind(&b.space_id)
    .execute(&state.db)
    .await?;
    if created.rows_affected() == 0 {
        return Err(ApiError::Conflict("In diesen Bereich läuft schon ein Import".into()));
    }
    crate::audit::log(&state.db, Some(&user.id), Some(&b.space_id), "import.paperless", &id, &client.base).await;
    let (st, job, space, uid) = (state.clone(), id.clone(), b.space_id.clone(), user.id.clone());
    let (tx, rx) = watch::channel(None);
    client.stop = Some(rx);
    tokio::spawn(async move {
        let _slot = slot;
        let work = run(&st, &job, &space, &uid, client);
        let watcher = async {
            tx.send_replace(Some(watch_job(&st, &job, &space, &uid).await));
            std::future::pending::<()>().await
        };
        let result = tokio::select! {
            r = work => r,
            _ = watcher => unreachable!(),
        };
        let (status, msg) = match result {
            Ok(()) => ("done", String::new()),
            Err(e) => {
                tracing::warn!("Paperless-Import: {e:#}");
                let ours = e.is::<Stop>() || (e.chain().count() == 1 && e.to_string().starts_with("Paperless"));
                ("failed", if ours { e.to_string() } else { format!("Der Import wurde abgebrochen – Verbindung zu Paperless: {} Starte den Import einfach noch einmal – schon übernommene Dokumente werden übersprungen.", crate::net::explain(&e)) })
            }
        };
        // Bei „Abbrechen“ steht der Grund schon drin; Hinweise zu einzelnen Dokumenten bleiben stehen
        let _ = sqlx::query("UPDATE import_jobs SET status = ?, message = CASE WHEN ? = '' THEN message ELSE ? END, finished_at = ? WHERE id = ? AND status = 'running'")
            .bind(status)
            .bind(&msg)
            .bind(&msg)
            .bind(now())
            .bind(&job)
            .execute(&st.db)
            .await;
    });
    Ok(Json(json!({"id": id, "total": total})))
}

/// Laufenden Import abbrechen: Besitzer des Bereichs oder Administrator. Schon übernommene
/// Dokumente bleiben.
pub async fn cancel(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let space: String = sqlx::query_scalar("SELECT space_id FROM import_jobs WHERE id = ?").bind(&id).fetch_optional(&state.db).await?.ok_or(ApiError::NotFound)?;
    if !user.is_admin {
        require_space(&state, &user, &space, Role::Owner).await?;
    }
    let done = sqlx::query("UPDATE import_jobs SET status = 'failed', message = 'Der Import wurde abgebrochen.', finished_at = ? WHERE id = ? AND status = 'running'").bind(now()).bind(&id).execute(&state.db).await?;
    if done.rows_affected() > 0 {
        crate::audit::log(&state.db, Some(&user.id), Some(&space), "import.cancel", &id, "").await;
    }
    Ok(Json(json!({"ok": true})))
}

/// Paperless: 0 keine, 1 irgendein Wort, 2 alle Wörter, 3 exakt, 4 Regex, 5 ungefähr, 6 automatisch.
fn paperless_rule(item: &Item) -> Option<MatchRule> {
    let algo = match item.matching_algorithm? {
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
        match_text: item.match_text.clone().unwrap_or_default(),
        match_insensitive: item.is_insensitive.unwrap_or(true),
        is_inbox: item.is_inbox_tag.unwrap_or(false),
    })
}

/// (Paperless-Nummer → unser Eintrag, neu angelegt, wegen der Obergrenze nicht übernommen)
type Mapped = (HashMap<i64, String>, usize, usize);

async fn map_meta(state: &AppState, client: &Client, job: &str, space: &str, user: &str, path: &str, meta: Meta) -> anyhow::Result<Mapped> {
    let mut map = HashMap::new();
    let (mut new, mut full) = (0, 0);
    for item in client.all(path).await? {
        let (Some(pid), Some(name)) = (item.id, item.name.clone()) else { continue };
        if name.is_empty() {
            continue;
        }
        still_allowed(state, job, space, user).await?;
        let color = item.color.as_deref();
        let (ours, created) = match insert_meta_new(&state.db, space, meta, &name, color).await {
            Ok(x) => x,
            // Bereich voll: Die Dokumente kommen trotzdem, nur ohne diesen Eintrag
            Err(ApiError::BadRequest(_)) => {
                full += 1;
                continue;
            }
            Err(e) => return Err(anyhow::anyhow!("{e}")),
        };
        new += created as usize;
        // Schon vorhandener Speicherpfad mit Standardvorlage: Vorlage aus Paperless übernehmen
        if let (false, Meta::Paths, Some(path)) = (created, meta, item.path.as_deref()) {
            let path = path.trim();
            if path != crate::mirror::DEFAULT_TEMPLATE && crate::mirror::validate(path).is_ok() {
                sqlx::query("UPDATE storage_paths SET path = ? WHERE id = ? AND path = ?").bind(path).bind(&ours).bind(crate::mirror::DEFAULT_TEMPLATE).execute(&state.db).await?;
            }
        }
        // Zuordnungsregel aus Paperless übernehmen (nur bei neu angelegten Einträgen)
        if created {
            // Speicherpfad: Vorlage übernehmen, wenn wir sie verstehen
            if let (Meta::Paths, Some(path)) = (meta, item.path.as_deref()) {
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
    Ok((map, new, full))
}

async fn bump(state: &AppState, job: &str, col: &str) {
    let _ = sqlx::query(&format!("UPDATE import_jobs SET {col} = {col} + 1 WHERE id = ?")).bind(job).execute(&state.db).await;
}

async fn run(state: &AppState, job: &str, space: &str, user: &str, client: Client) -> anyhow::Result<()> {
    let (tags, nt, ft) = map_meta(state, &client, job, space, user, "/api/tags/", Meta::Tags).await?;
    let (correspondents, nc, fc) = map_meta(state, &client, job, space, user, "/api/correspondents/", Meta::Correspondents).await?;
    let (types, ny, fy) = map_meta(state, &client, job, space, user, "/api/document_types/", Meta::Types).await?;
    // Ältere Paperless-Versionen kennen keine Speicherpfade
    let (paths, np, fp) = map_meta(state, &client, job, space, user, "/api/storage_paths/", Meta::Paths).await.or_else(|e| if e.is::<Stop>() { Err(e) } else { Ok(Default::default()) })?;
    let mut summary = format!(
        "Zugeordnet: {} Tags ({nt} neu), {} Absender ({nc} neu), {} Dokumentarten ({ny} neu), {} Speicherpfade ({np} neu)",
        tags.len(),
        correspondents.len(),
        types.len(),
        paths.len()
    );
    let full = ft + fc + fy + fp;
    if full > 0 {
        summary.push_str(&format!(
            ". Nicht übernommen: {full} {}, weil der Bereich schon {} Einträge dieser Art hat",
            if full == 1 { "Eintrag" } else { "Einträge" },
            crate::matching::MAX_ENTRIES
        ));
    }
    let _ = sqlx::query("UPDATE import_jobs SET summary = ? WHERE id = ?").bind(&summary).bind(job).execute(&state.db).await;
    let mut errors = Vec::new();
    for page in 1..=100_000 {
        let v: Page<Doc> = client.json(&format!("/api/documents/?page_size=25&page={page}&ordering=id"), MAX_DOCS_JSON).await?;
        let last = v.next.is_none() || v.results.is_empty();
        for d in v.results {
            let Some(pid) = d.id else { continue };
            let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM documents WHERE space_id = ? AND paperless_id = ?)").bind(space).bind(pid).fetch_one(&state.db).await?;
            if exists {
                bump(state, job, "skipped").await;
                continue;
            }
            match import_one(state, &client, job, space, user, d, pid, &tags, &correspondents, &types, &paths).await {
                Ok(true) => bump(state, job, "imported").await,
                Ok(false) => bump(state, job, "skipped").await,
                Err(e) if e.is::<Stop>() => return Err(e),
                Err(e) => {
                    if errors.len() < 20 {
                        tracing::warn!("Paperless-Dokument {pid}: {e:#}");
                        errors.push(format!("Paperless-Dokument Nr. {pid} konnte nicht übernommen werden."));
                    }
                    bump(state, job, "failed").await;
                }
            }
        }
        if last {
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
    job: &str,
    space: &str,
    user: &str,
    d: Doc,
    pid: i64,
    tags: &HashMap<i64, String>,
    correspondents: &HashMap<i64, String>,
    types: &HashMap<i64, String>,
    paths: &HashMap<i64, String>,
) -> anyhow::Result<bool> {
    let original = client.bytes(&format!("/api/documents/{pid}/download/?original=true")).await?;
    let archive = if d.archived_file_name.is_some_and(|s| !s.is_empty()) {
        match client.bytes(&format!("/api/documents/{pid}/download/")).await {
            Err(e) if e.is::<Stop>() => return Err(e),
            r => r.ok(),
        }
    } else {
        None
    };
    let name = d.original_file_name.filter(|s| !s.is_empty()).unwrap_or_else(|| format!("paperless-{pid}.pdf"));
    let date = d.created_date.or(d.created).map(|s| cut(&s, 10)).filter(|s| crate::documents::valid_date(s));
    let notes = d.notes.into_iter().filter_map(|n| n.note).collect::<Vec<_>>().join("\n\n");
    let content = d.content.filter(|c| !c.trim().is_empty()).map(|c| if c.len() > MAX_TEXT_CHARS { cut(&c, MAX_TEXT_CHARS) } else { c });
    let meta = NewDoc {
        title: d.title.map(|t| cut(&t, 200)),
        doc_date: date,
        correspondent_id: d.correspondent.and_then(|c| correspondents.get(&c).cloned()),
        doc_type_id: d.document_type.and_then(|t| types.get(&t).cloned()),
        storage_path_id: d.storage_path.and_then(|t| paths.get(&t).cloned()),
        tag_ids: d.tags.iter().filter_map(|t| tags.get(t).cloned()).collect(),
        notes: cut_bytes(notes, MAX_NOTES_BYTES),
        source: "paperless",
        paperless_id: Some(pid),
        content,
        added_at: d.added.as_deref().and_then(|a| chrono::DateTime::parse_from_rfc3339(a).ok()).map(|a| a.to_utc().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
        archive,
    };
    // Das Herunterladen kann Minuten dauern – Rechte direkt vor dem Schreiben noch einmal prüfen
    still_allowed(state, job, space, user).await?;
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
    /// Laufender Import in einem fremden Bereich (nur für Administratoren, ohne Einzelheiten)
    foreign: bool,
}

#[derive(Deserialize)]
pub struct JobsQuery {
    space: Option<String>,
}

pub async fn jobs(State(state): State<AppState>, user: CurrentUser, Query(q): Query<JobsQuery>) -> ApiResult<Json<Vec<JobRow>>> {
    // Administratoren sehen zusätzlich, dass in fremden Bereichen etwas läuft – sonst könnten sie
    // einen festhängenden Import nicht beenden. Quelle und Meldungen bleiben verborgen.
    let rows = sqlx::query_as(
        "SELECT id, space_id, kind, CASE WHEN own THEN source ELSE '' END AS source, status, total, imported, skipped, failed,
                CASE WHEN own THEN message ELSE '' END AS message, CASE WHEN own THEN summary ELSE '' END AS summary, created_at, finished_at, NOT own AS \"foreign\"
         FROM (SELECT *, space_id IN (SELECT space_id FROM space_members WHERE user_id = ? AND role = 'owner') AS own FROM import_jobs)
         WHERE (own AND (? IS NULL OR space_id = ?)) OR (? AND NOT own AND status = 'running' AND ? IS NULL)
         ORDER BY created_at DESC LIMIT 20",
    )
    .bind(&user.id)
    .bind(&q.space)
    .bind(&q.space)
    .bind(user.is_admin)
    .bind(&q.space)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::get, Router};

    use crate::export::testkit::*;

    #[test]
    fn antworten_sind_begrenzt() {
        let page = |s: &str| serde_json::from_str::<Page<Doc>>(s);
        let p = page(r#"{"count": 2, "next": null, "results": [{"id": 1, "tags": [1, 2], "notes": [{"note": "x"}], "unbekannt": {"a": []}}, {"id": 2, "notes": "alt", "tags": null}]}"#).unwrap();
        assert!(p.next.is_none() && p.results.len() == 2 && p.results[0].tags == [1, 2] && p.results[1].notes.is_empty());
        assert!(page(&format!(r#"{{"next": "x", "results": [{}{{}}]}}"#, "{},".repeat(5000))).is_err());
        assert!(page(r#"{"results": [0, 0, 0]}"#).is_err());
        let many = page(&format!(r#"{{"results": [{{"id": 1, "tags": [{}0]}}]}}"#, "0,".repeat(5000))).unwrap();
        assert_eq!(many.results[0].tags.len(), 1000);
        assert_eq!(cut_bytes("aä".into(), 2), "a");
    }

    /// Nachgebautes Paperless: ein Dokument mit riesigem Text, danach ein Download, der hängt.
    async fn server() -> String {
        let docs = || async {
            Json(json!({"count": 2, "next": null, "results": [
                {"id": 1, "title": "Eins", "content": "x".repeat(MAX_TEXT_CHARS + 5), "notes": [{"note": "ä".repeat(MAX_NOTES_BYTES)}], "tags": [7]},
                {"id": 2, "title": "Zwei"},
            ]}))
        };
        let app = Router::new()
            .route("/api/documents/", get(docs))
            .route("/api/tags/", get(|| async { Json(json!({"next": null, "results": [{"id": 7, "name": "Steuer"}]})) }))
            .route("/api/correspondents/", get(|| async { Json(json!({"next": null, "results": []})) }))
            .route("/api/document_types/", get(|| async { Json(json!({"next": null, "results": []})) }))
            .route("/api/documents/1/download/", get(|| async { "Datei eins" }))
            .route("/api/documents/2/download/", get(|| async { std::future::pending::<String>().await }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        url
    }

    /// Bereich voll: Der Import läuft weiter, Vorhandenes wird zugeordnet, der Rest gezählt.
    #[tokio::test]
    async fn voller_bereich_bricht_den_import_nicht_ab() {
        let (st, _dir) = state().await;
        let (u, space) = user(&st, "alice").await;
        sqlx::query("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?) INSERT INTO correspondents (id, space_id, name) SELECT 'c' || i, ?, 'Firma ' || i FROM n")
            .bind(crate::matching::MAX_ENTRIES)
            .bind(&space)
            .execute(&st.db)
            .await
            .unwrap();
        let page = |r: Value| get(move || async move { Json(json!({"count": 1, "next": null, "results": r})) });
        let app = Router::new()
            .route("/api/documents/", page(json!([{"id": 1, "title": "Eins", "correspondent": 2}])))
            .route("/api/tags/", page(json!([])))
            .route("/api/correspondents/", page(json!([{"id": 1, "name": "Neu GmbH"}, {"id": 2, "name": "firma 5"}])))
            .route("/api/document_types/", page(json!([])))
            .route("/api/documents/1/download/", get(|| async { "Datei eins" }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let _ = start(State(st.clone()), me(&u, true), Json(StartBody { space_id: space, url, token: "t".into() })).await.unwrap();
        wait(&st, "SELECT EXISTS(SELECT 1 FROM import_jobs WHERE status <> 'running')").await;
        let (imported, summary): (i64, String) = sqlx::query_as("SELECT imported, summary FROM import_jobs").fetch_one(&st.db).await.unwrap();
        assert_eq!(imported, 1, "{summary}");
        assert!(summary.contains("1 Absender (0 neu)") && summary.contains("Nicht übernommen: 1 Eintrag, weil"), "{summary}");
        let sender: Option<String> = sqlx::query_scalar("SELECT correspondent_id FROM documents WHERE paperless_id = 1").fetch_one(&st.db).await.unwrap();
        assert_eq!(sender.as_deref(), Some("c5"));
    }

    async fn wait(st: &AppState, sql: &str) {
        for _ in 0..150 {
            if sqlx::query_scalar::<_, bool>(sql).fetch_one(&st.db).await.unwrap() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("Zeitüberschreitung: {sql}");
    }

    #[tokio::test]
    async fn import_begrenzt_abbrechbar_und_an_rechte_gebunden() {
        let (st, _dir) = state().await;
        let (u, space) = user(&st, "alice").await;
        let url = server().await;
        let go = |uid: String| start(State(st.clone()), me(&uid, true), Json(StartBody { space_id: space.clone(), url: url.clone(), token: "t".into() }));
        let first = go(u.clone()).await.unwrap().0;
        assert_eq!(first["total"], 2);
        assert!(matches!(go(u.clone()).await, Err(ApiError::Conflict(_))));
        wait(&st, "SELECT EXISTS(SELECT 1 FROM import_jobs WHERE imported = 1)").await;
        let (chars, notes, tags): (i64, String, i64) =
            sqlx::query_as("SELECT length(content), notes, (SELECT COUNT(*) FROM document_tags WHERE document_id = d.id) FROM documents d WHERE paperless_id = 1").fetch_one(&st.db).await.unwrap();
        assert_eq!((chars as usize, notes.len(), tags), (MAX_TEXT_CHARS, MAX_NOTES_BYTES, 1));

        // Andere Administratoren sehen, dass etwas läuft, aber nicht woher; andere Benutzer nichts
        let (admin, _) = user(&st, "bob").await;
        let list = |id: String, is_admin| jobs(State(st.clone()), me(&id, is_admin), Query(JobsQuery { space: None }));
        let seen = list(admin.clone(), true).await.unwrap().0;
        assert!(seen.len() == 1 && seen[0].foreign && seen[0].source.is_empty());
        assert!(list(admin.clone(), false).await.unwrap().0.is_empty());
        assert!(!list(u.clone(), false).await.unwrap().0[0].foreign);
        assert!(cancel(State(st.clone()), me(&admin, false), Path(first["id"].as_str().unwrap().into())).await.is_err());

        // Abbrechen gibt den Platz frei, obwohl der Download noch hängt
        let _ = cancel(State(st.clone()), me(&u, true), Path(first["id"].as_str().unwrap().into())).await.unwrap();
        let mut again = Err(ApiError::NotFound);
        for _ in 0..60 {
            again = go(u.clone()).await;
            if again.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(again.is_ok(), "{:?}", again.err());

        // Rechte entzogen: Import endet von selbst
        sqlx::query("UPDATE space_members SET role = 'viewer' WHERE user_id = ?").bind(&u).execute(&st.db).await.unwrap();
        wait(&st, "SELECT EXISTS(SELECT 1 FROM import_jobs WHERE message LIKE '%nicht mehr Besitzer%' AND status = 'failed')").await;
    }

    #[tokio::test]
    async fn adresse_ohne_zusaetze() {
        for url in ["http://8.8.8.8/x?y=", "http://8.8.8.8/#a", "http://a:b@8.8.8.8/", "ftp://8.8.8.8/"] {
            assert!(Client::new(url, "t", true).await.is_err(), "{url}");
        }
        assert!(Client::new("http://192.168.1.10:8000/api/", "t", true).await.is_ok());
        assert!(Client::new("http://192.168.1.10:8000/", "t", false).await.is_err());
    }
}
