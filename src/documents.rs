//! Dokumente: hochladen, suchen, ansehen, bearbeiten, löschen.

use crate::{
    auth::{require_space, CurrentUser, Role},
    crypto::sha256_hex,
    error::{bad, ApiError, ApiResult},
    gate::Gate,
    spaces::{insert_meta, Meta},
    state::{new_id, now, AppState},
    storage::{self, Variant},
};
use axum::{
    body::Body,
    extract::{Multipart, Path, Query, State},
    http::{header, HeaderValue},
    response::Response,
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{QueryBuilder, Sqlite};
use std::{sync::LazyLock, time::Duration};

/// Was beim Anlegen eines Dokuments schon bekannt ist (Upload oder Import).
#[derive(Default)]
pub struct NewDoc {
    pub title: Option<String>,
    pub doc_date: Option<String>,
    pub correspondent_id: Option<String>,
    pub doc_type_id: Option<String>,
    pub storage_path_id: Option<String>,
    pub tag_ids: Vec<String>,
    pub notes: String,
    pub source: &'static str,
    pub paperless_id: Option<i64>,
    /// Text liegt schon vor (Paperless) – keine erneute Texterkennung nötig.
    pub content: Option<String>,
    pub added_at: Option<String>,
    /// Durchsuchbares PDF liegt schon vor (Paperless-Archivversion).
    pub archive: Option<Vec<u8>>,
}

pub enum Ingested {
    Created(String),
    Duplicate(String),
}

pub fn guess_mime(name: &str, data: &[u8]) -> String {
    if data.starts_with(b"%PDF") {
        return "application/pdf".into();
    }
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return "image/jpeg".into();
    }
    if data.starts_with(b"\x89PNG") {
        return "image/png".into();
    }
    // Nach der Endung – die kann jeder wählen. Wer Bilder verarbeitet, prüft deshalb selbst mit [`is_image`].
    mime_guess::from_path(name).first_or_octet_stream().essence_str().to_string()
}

/// Bildformate, die tesseract selbst liest. Alles andere hält es für eine Liste von Bildpfaden und
/// öffnet diese – deshalb bekommt es nie etwas anderes zu sehen.
pub fn is_ocr_image(d: &[u8]) -> bool {
    d.starts_with(&[0xFF, 0xD8, 0xFF])
        || d.starts_with(b"\x89PNG\r\n\x1a\n")
        || d.starts_with(b"GIF87a")
        || d.starts_with(b"GIF89a")
        || d.starts_with(b"II*\0")
        || d.starts_with(b"MM\0*")
        || d.starts_with(b"BM")
        || d.starts_with(b"\0\0\0\x0cjP  \r\n")
        || (d.len() > 12 && d.starts_with(b"RIFF") && d[8..].starts_with(b"WEBP"))
        || (d.first() == Some(&b'P') && d.get(1).is_some_and(|c| (b'1'..=b'6').contains(c)) && d.get(2).is_some_and(u8::is_ascii_whitespace))
}

/// Wie [`is_ocr_image`], dazu Handyfotos im Format HEIC/AVIF
pub fn is_image(d: &[u8]) -> bool {
    is_ocr_image(d) || (d.len() > 8 && d[4..].starts_with(b"ftyp"))
}

pub(crate) fn title_from_name(name: &str) -> String {
    let stem = std::path::Path::new(name).file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    let t: String = stem.replace(['_', '-'], " ").split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() { "Dokument".into() } else { t.chars().take(200).collect() }
}

pub fn clean_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let s: String = base.chars().filter(|c| !c.is_control() && *c != '"').take(200).collect();
    if s.trim().is_empty() { "dokument".into() } else { s }
}

/// Speichert eine Datei als neues Dokument und stößt die Verarbeitung an.
pub async fn ingest(state: &AppState, space: &str, user: Option<&str>, name: &str, data: Vec<u8>, meta: NewDoc) -> ApiResult<Ingested> {
    if data.is_empty() {
        return Err(bad(format!("{name}: Datei ist leer")));
    }
    let name = clean_filename(name);
    // Eigene Aufgabe: Bricht der Aufrufer ab, bleiben keine Dateien ohne Eintrag (oder umgekehrt) zurück
    let (state, space, user) = (state.clone(), space.to_string(), user.map(String::from));
    tokio::spawn(async move { store(&state, &space, user.as_deref(), name, data, meta).await }).await.map_err(anyhow::Error::from)?
}

async fn store(state: &AppState, space: &str, user: Option<&str>, name: String, data: Vec<u8>, meta: NewDoc) -> ApiResult<Ingested> {
    let (sha, data) = tokio::task::spawn_blocking(move || (sha256_hex(&data), data)).await.map_err(anyhow::Error::from)?;
    if let Some(existing) = sqlx::query_scalar::<_, String>("SELECT id FROM documents WHERE space_id = ? AND sha256 = ?").bind(space).bind(&sha).fetch_optional(&state.db).await? {
        return Ok(Ingested::Duplicate(existing));
    }
    let id = new_id();
    // Anmelden, bevor die erste Datei liegt – sonst hält das Aufräumen sie für verwaist
    let _arriving = storage::arriving(&id);
    let res = store_as(state, space, user, &id, &name, &sha, data, meta).await;
    if res.is_err() && !sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM documents WHERE id = ?)").bind(&id).fetch_one(&state.db).await.unwrap_or(true) {
        storage::remove_all(state, &id).await;
    }
    res?;
    // Auch bei vorhandenem Text (Import) ein Vorschaubild erzeugen lassen.
    state.worker.notify_one();
    Ok(Ingested::Created(id))
}

#[allow(clippy::too_many_arguments)]
async fn store_as(state: &AppState, space: &str, user: Option<&str>, id: &str, name: &str, sha: &str, data: Vec<u8>, meta: NewDoc) -> ApiResult<()> {
    let mime = guess_mime(name, &data);
    storage::write(state, id, Variant::Original, &data).await?;
    let has_archive = match &meta.archive {
        Some(a) if a.starts_with(b"%PDF") => {
            storage::write(state, id, Variant::Archive, a).await?;
            true
        }
        _ => false,
    };
    let title = meta.title.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| title_from_name(name));
    // Immer „pending“: Auch importierte Dokumente mit fertigem Text brauchen ein Vorschaubild.
    let status = "pending";
    let added = meta.added_at.unwrap_or_else(now);
    // Importierte Dokumente sind schon zugeordnet; neue werden nach der Texterkennung zugeordnet.
    let imported = meta.paperless_id.is_some();
    // Alle Schreibvorgänge in einem Rutsch (eine Transaktion, kein Warten auf andere Schreiber)
    let _write = state.write_lock.lock().await;
    let mut tx = state.db.begin().await?;
    sqlx::query(
        "INSERT INTO documents (id, space_id, title, correspondent_id, doc_type_id, storage_path_id, doc_date, added_at, updated_at, original_name, mime, size, sha256, content, status, notes, source, paperless_id, created_by, has_archive, matched, seq)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, (SELECT COALESCE(MAX(seq), 0) + 1 FROM documents))",
    )
    .bind(id)
    .bind(space)
    .bind(&title)
    .bind(&meta.correspondent_id)
    .bind(&meta.doc_type_id)
    .bind(&meta.storage_path_id)
    .bind(&meta.doc_date)
    .bind(&added)
    .bind(now())
    .bind(name)
    .bind(&mime)
    .bind(data.len() as i64)
    .bind(sha)
    .bind(meta.content.as_deref().unwrap_or(""))
    .bind(status)
    .bind(&meta.notes)
    .bind(meta.source)
    .bind(meta.paperless_id)
    .bind(user)
    .bind(has_archive)
    .bind(imported)
    .execute(&mut *tx)
    .await?;
    for tag in &meta.tag_ids {
        sqlx::query("INSERT OR IGNORE INTO document_tags (document_id, tag_id) VALUES (?, ?)").bind(id).bind(tag).execute(&mut *tx).await?;
    }
    if !imported {
        // Posteingang-Tags: neue Dokumente sind „noch zu prüfen“
        sqlx::query("INSERT OR IGNORE INTO document_tags (document_id, tag_id) SELECT ?, id FROM tags WHERE space_id = ? AND is_inbox = 1").bind(id).bind(space).execute(&mut *tx).await?;
    }
    reindex_conn(&mut tx, id).await?;
    tx.commit().await?;
    Ok(())
}

/// SQL-Ausdruck für die Stammdaten eines Dokuments (Tags, Absender, Art) als Suchtext.
const META_SQL: &str = "COALESCE((SELECT group_concat(t.name, ' ') FROM document_tags x JOIN tags t ON t.id = x.tag_id WHERE x.document_id = d.id), '') || ' ' ||
     COALESCE((SELECT name FROM correspondents WHERE id = d.correspondent_id), '') || ' ' || COALESCE((SELECT name FROM doc_types WHERE id = d.doc_type_id), '')";

/// Volltextindex (Wörter + Wortteile) eines Dokuments neu schreiben – innerhalb einer
/// laufenden Transaktion. Der Index-Eintrag hat dieselbe Nummer wie das Dokument (`seq`),
/// so findet SQLite den alten Eintrag sofort, statt den ganzen Index zu durchsuchen.
pub async fn reindex_conn(c: &mut sqlx::SqliteConnection, id: &str) -> Result<(), sqlx::Error> {
    for table in ["documents_fts", "documents_tri"] {
        sqlx::query(&format!("DELETE FROM {table} WHERE rowid = (SELECT seq FROM documents WHERE id = ?)")).bind(id).execute(&mut *c).await?;
        sqlx::query(&format!("INSERT INTO {table} (rowid, doc_id, title, content, notes, meta) SELECT d.seq, d.id, d.title, d.content, d.notes, {META_SQL} FROM documents d WHERE d.id = ?"))
            .bind(id)
            .execute(&mut *c)
            .await?;
    }
    Ok(())
}

/// Wie [`reindex_conn`], als eigene Transaktion.
pub async fn reindex(db: &sqlx::SqlitePool, id: &str) -> ApiResult<()> {
    let mut tx = db.begin().await?;
    reindex_conn(&mut tx, id).await?;
    tx.commit().await?;
    Ok(())
}

/// So viel Text höchstens in einem Schreibvorgang neu indizieren – danach kommen andere dran
const BATCH_CHARS: i64 = 1_000_000;
const BATCH_DOCS: usize = 25;

/// Dokumente (Schlüssel, Zeichenzahl) in Häppchen für je eine kurze Transaktion teilen
fn batches<T>(docs: Vec<(T, i64)>) -> Vec<Vec<T>> {
    let mut out: Vec<Vec<T>> = Vec::new();
    let mut chars = 0;
    for (d, n) in docs {
        match out.last_mut() {
            Some(b) if b.len() < BATCH_DOCS && chars + n <= BATCH_CHARS => b.push(d),
            _ => {
                out.push(vec![d]);
                chars = 0;
            }
        }
        chars += n;
    }
    out
}

/// Suchindex eines Bereichs auffrischen (nach Umbenennen eines Tags o. Ä.); `None` = alles.
/// Neu geschrieben werden nur Dokumente, deren Stammdaten im Index fehlen oder veraltet sind –
/// in kurzen Schritten, damit andere dazwischen schreiben können.
pub async fn reindex_space(db: &sqlx::SqlitePool, space: Option<&str>) -> ApiResult<()> {
    if space.is_none() {
        unindex_orphans(db).await?;
    }
    let filter = if space.is_some() { "d.space_id = ? AND" } else { "" };
    let sql = format!(
        "SELECT d.id, d.chars FROM documents d LEFT JOIN documents_fts f ON f.rowid = d.seq
         WHERE {filter} (f.rowid IS NULL OR f.meta IS NOT ({META_SQL}) OR NOT EXISTS (SELECT 1 FROM documents_tri t WHERE t.rowid = d.seq))"
    );
    let mut q = sqlx::query_as::<_, (String, i64)>(&sql);
    if let Some(s) = space {
        q = q.bind(s);
    }
    for batch in batches(q.fetch_all(db).await?) {
        let mut tx = db.begin().await?;
        for id in &batch {
            reindex_conn(&mut tx, id).await?;
        }
        tx.commit().await?;
    }
    Ok(())
}

/// Index-Einträge ohne Dokument entfernen (nach Löschen eines Bereichs oder Nutzers)
pub async fn unindex_orphans(db: &sqlx::SqlitePool) -> Result<(), sqlx::Error> {
    for table in ["documents_fts", "documents_tri"] {
        // Erst suchen (ohne Schreibsperre), dann in kurzen Schritten löschen
        let gone: Vec<i64> = sqlx::query_scalar(&format!("SELECT rowid FROM {table} EXCEPT SELECT seq FROM documents")).fetch_all(db).await?;
        for chunk in gone.chunks(BATCH_DOCS) {
            let mut tx = db.begin().await?;
            for n in chunk {
                // Die Nummer kann inzwischen ein neues Dokument bekommen haben
                sqlx::query(&format!("DELETE FROM {table} WHERE rowid = ?1 AND NOT EXISTS (SELECT 1 FROM documents WHERE seq = ?1)")).bind(n).execute(&mut *tx).await?;
            }
            tx.commit().await?;
        }
    }
    Ok(())
}

/// Aufbereitete Suchanfrage.
///
/// Syntax wie gewohnt: Wörter (alle müssen vorkommen, auch als Wortteil), „genaue Phrase“ in
/// Anführungszeichen, `-wort` schließt aus. Ab 3 Zeichen wird mit Trigrammen gesucht, d. h.
/// „versicherung“ findet auch „Hausratversicherung“; kürzere Begriffe als Wortanfang.
#[derive(Debug, Default, PartialEq)]
pub struct Search {
    /// Ausdruck für `documents_tri MATCH`
    pub tri: Option<String>,
    /// Ausdruck für `documents_fts MATCH` (kurze Begriffe)
    pub word: Option<String>,
    /// Gesuchte Begriffe (ohne ausgeschlossene) – für Textausschnitt und Hervorhebung
    pub terms: Vec<String>,
}

fn quote(term: &str) -> String {
    format!("\"{}\"", term.replace('"', ""))
}

pub fn parse_search(q: &str) -> Search {
    let mut terms: Vec<(bool, String)> = Vec::new(); // (ausschließen, Begriff)
    let mut rest = q.trim();
    while !rest.is_empty() && terms.len() < 16 {
        let neg = rest.starts_with('-') && rest.len() > 1;
        if neg {
            rest = &rest[1..];
        }
        let (term, next) = if let Some(r) = rest.strip_prefix('"') {
            match r.find('"') {
                Some(end) => (&r[..end], &r[end + 1..]),
                None => (r, ""),
            }
        } else {
            match rest.find(char::is_whitespace) {
                Some(end) => (&rest[..end], &rest[end..]),
                None => (rest, ""),
            }
        };
        let term: String = term.chars().filter(|c| !c.is_control() && *c != '"').collect::<String>().trim().to_string();
        if !term.is_empty() {
            terms.push((neg, term));
        }
        rest = next.trim_start();
    }
    let long: Vec<&(bool, String)> = terms.iter().filter(|(_, t)| t.chars().count() >= 3).collect();
    let short: Vec<&(bool, String)> = terms.iter().filter(|(neg, t)| !neg && t.chars().count() < 3).collect();
    let mut s = Search { terms: terms.iter().filter(|(neg, _)| !neg).map(|(_, t)| t.clone()).collect(), ..Default::default() };
    let pos: Vec<String> = long.iter().filter(|(neg, _)| !neg).map(|(_, t)| quote(t)).collect();
    if !pos.is_empty() {
        let mut expr = pos.join(" AND ");
        for (_, t) in long.iter().filter(|(neg, _)| *neg) {
            expr = format!("({expr}) NOT {}", quote(t));
        }
        s.tri = Some(expr);
    }
    let short: Vec<String> = short.iter().filter_map(|(_, t)| {
        let w: String = t.chars().filter(|c| c.is_alphanumeric()).collect();
        (!w.is_empty()).then(|| format!("{}*", quote(&w)))
    }).collect();
    if !short.is_empty() {
        s.word = Some(short.join(" "));
    }
    s
}

#[derive(Deserialize)]
pub struct ListQuery {
    space: Option<String>,
    q: Option<String>,
    /// Tags: `a,b;c` = (a oder b) und c – so lassen sich gleichnamige Tags
    /// mehrerer Bereiche zusammen filtern. `none` = ohne Tag.
    tag: Option<String>,
    /// Ohne diese Tags (Komma-Liste)
    not_tag: Option<String>,
    /// Komma-Listen; `none` = nicht zugeordnet
    correspondent: Option<String>,
    doc_type: Option<String>,
    storage_path: Option<String>,
    from: Option<String>,
    to: Option<String>,
    added_from: Option<String>,
    added_to: Option<String>,
    status: Option<String>,
    sort: Option<String>,
    /// asc | desc
    dir: Option<String>,
    page: Option<i64>,
    per_page: Option<i64>,
    /// Ähnliche Dokumente zu dieser ID (nach den prägendsten Wörtern)
    more_like: Option<String>,
}

/// Komma-Liste in IDs zerlegen (höchstens 100); `none` getrennt melden.
fn id_list(v: &str) -> (Vec<String>, bool) {
    let mut none = false;
    let ids = v
        .split(',')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .filter(|x| {
            if *x == "none" {
                none = true;
                false
            } else {
                true
            }
        })
        .take(100)
        .map(str::to_string)
        .collect();
    (ids, none)
}

/// `AND (spalte IN (…) OR spalte IS NULL)`
fn push_in(b: &mut QueryBuilder<Sqlite>, column: &str, v: &str) {
    let (ids, none) = id_list(v);
    if ids.is_empty() && !none {
        return;
    }
    b.push(" AND (");
    if !ids.is_empty() {
        b.push(format!("{column} IN ("));
        let mut sep = b.separated(", ");
        for id in ids {
            sep.push_bind(id);
        }
        b.push(")");
    }
    if none {
        b.push(if b.sql().ends_with(" AND (") { "" } else { " OR " });
        b.push(format!("{column} IS NULL"));
    }
    b.push(")");
}

#[derive(Serialize, sqlx::FromRow)]
pub struct DocRow {
    id: String,
    space_id: String,
    space_name: String,
    title: String,
    correspondent_id: Option<String>,
    correspondent: Option<String>,
    doc_type_id: Option<String>,
    doc_type: Option<String>,
    doc_date: Option<String>,
    added_at: String,
    original_name: String,
    mime: String,
    size: i64,
    has_thumb: bool,
    status: String,
    tag_ids: Option<String>,
    snippet: Option<String>,
    storage_path_id: Option<String>,
    storage_path: Option<String>,
    notes: String,
    /// Erkannte Zeichen
    chars: i64,
    /// Fertig, aber mit Hinweis (z. B. kein Text erkannt)
    has_note: bool,
}

pub async fn list(State(state): State<AppState>, user: CurrentUser, Query(q): Query<ListQuery>) -> ApiResult<Json<Value>> {
    let per_page = q.per_page.unwrap_or(50).clamp(1, 200);
    let page = q.page.unwrap_or(1).max(1);
    let mut search = q.q.as_deref().map(parse_search).unwrap_or_default();
    let mut ranked: Vec<Term> = search.terms.iter().filter_map(|t| Term::searched(t)).collect();
    // „Ähnliche Dokumente“: nur zu einem Dokument, das der Nutzer selbst sehen darf
    if let Some(src) = q.more_like.as_deref().filter(|s| !s.is_empty()) {
        access(&state, &user, src, Role::Viewer).await?;
        let (title, content): (String, String) = sqlx::query_as("SELECT title, content FROM documents WHERE id = ?").bind(src).fetch_one(&state.db).await?;
        let terms = crate::docextra::top_terms(&title, &content);
        ranked = terms.iter().map(|t| Term { table: "documents_fts", expr: quote(t), text: t.clone(), weight: 1.0, in_text: true }).collect();
        search = Search { word: Some(if terms.is_empty() { "\"\u{1}\"".into() } else { terms.iter().map(|t| quote(t)).collect::<Vec<_>>().join(" OR ") }), ..Default::default() };
    }
    // Haupttabelle für Treffer-Ausschnitt und Rangfolge
    let main = if search.tri.is_some() { Some("documents_tri") } else if search.word.is_some() { Some("documents_fts") } else { None };

    // Rangfolge nur aus Dokumenten, die der Nutzer sehen darf. bm25() von FTS5 zählt den ganzen
    // Index mit – daran ließe sich ablesen, welche Wörter in fremden Dokumenten vorkommen.
    let by_rank = main.is_some() && q.sort.as_deref().is_none_or(str::is_empty);
    if by_rank {
        weigh(&state.db, &user.id, &mut ranked).await?;
    }
    let build = |count: bool, few: bool| {
        let mut b: QueryBuilder<Sqlite> = QueryBuilder::new(if count {
            "SELECT COUNT(*) FROM documents d"
        } else {
            "SELECT d.id, d.space_id, s.name AS space_name, d.title, d.correspondent_id, c.name AS correspondent, d.doc_type_id, t.name AS doc_type,
                    d.doc_date, d.added_at, d.original_name, d.mime, d.size, d.has_thumb, d.status, d.storage_path_id, p.name AS storage_path, substr(d.notes, 1, 300) AS notes, d.chars, (d.status = 'done' AND d.error <> '') AS has_note,
                    (SELECT group_concat(tag_id) FROM document_tags x WHERE x.document_id = d.id) AS tag_ids, "
        });
        if !count {
            if let (Some(_), Some(term)) = (main, search.terms.first()) {
                // Ausschnitt rund um die erste Fundstelle. Viel billiger als snippet() von FTS5,
                // das jedes Treffer-Dokument komplett neu zerlegen müsste.
                b.push("substr(d.content, max(1, instr(lower(d.content), lower(").push_bind(term.clone()).push(")) - 70), 220) AS snippet FROM documents d");
            } else {
                b.push("NULL AS snippet FROM documents d");
            }
            b.push(" JOIN spaces s ON s.id = d.space_id LEFT JOIN correspondents c ON c.id = d.correspondent_id LEFT JOIN doc_types t ON t.id = d.doc_type_id LEFT JOIN storage_paths p ON p.id = d.storage_path_id");
        }
        if let Some(t) = main {
            b.push(format!(" JOIN {t} ON {t}.rowid = d.seq"));
        }
        // Zugriff: nur Bereiche, in denen der Nutzer Mitglied ist.
        b.push(" WHERE d.space_id IN (SELECT space_id FROM space_members WHERE user_id = ").push_bind(user.id.clone()).push(")");
        if let Some(space) = &q.space {
            b.push(" AND d.space_id = ").push_bind(space.clone());
        }
        if let Some(src) = q.more_like.as_deref().filter(|s| !s.is_empty()) {
            b.push(" AND d.id <> ").push_bind(src.to_string());
        }
        if let Some(f) = &search.tri {
            b.push(" AND documents_tri MATCH ").push_bind(f.clone());
        }
        if let Some(f) = &search.word {
            if search.tri.is_some() {
                b.push(" AND d.seq IN (SELECT rowid FROM documents_fts WHERE documents_fts MATCH ").push_bind(f.clone()).push(")");
            } else {
                b.push(" AND documents_fts MATCH ").push_bind(f.clone());
            }
        }
        if let Some(tag) = q.tag.as_deref().filter(|t| !t.is_empty()) {
            if tag == "none" {
                b.push(" AND NOT EXISTS (SELECT 1 FROM document_tags x WHERE x.document_id = d.id)");
            } else {
                for group in tag.split(';').take(20) {
                    let (ids, _) = id_list(group);
                    if ids.is_empty() {
                        continue;
                    }
                    b.push(" AND d.id IN (SELECT document_id FROM document_tags WHERE tag_id IN (");
                    let mut sep = b.separated(", ");
                    for id in ids {
                        sep.push_bind(id);
                    }
                    b.push("))");
                }
            }
        }
        if let Some(not) = q.not_tag.as_deref() {
            let (ids, _) = id_list(not);
            if !ids.is_empty() {
                b.push(" AND d.id NOT IN (SELECT document_id FROM document_tags WHERE tag_id IN (");
                let mut sep = b.separated(", ");
                for id in ids {
                    sep.push_bind(id);
                }
                b.push("))");
            }
        }
        if let Some(c) = &q.correspondent {
            push_in(&mut b, "d.correspondent_id", c);
        }
        if let Some(t) = &q.doc_type {
            push_in(&mut b, "d.doc_type_id", t);
        }
        if let Some(t) = &q.storage_path {
            push_in(&mut b, "d.storage_path_id", t);
        }
        if let Some(v) = q.added_from.as_deref().filter(|v| !v.is_empty()) {
            b.push(" AND substr(d.added_at, 1, 10) >= ").push_bind(v.to_string());
        }
        if let Some(v) = q.added_to.as_deref().filter(|v| !v.is_empty()) {
            b.push(" AND substr(d.added_at, 1, 10) <= ").push_bind(v.to_string());
        }
        if let Some(from) = q.from.as_deref().filter(|v| !v.is_empty()) {
            b.push(" AND COALESCE(d.doc_date, substr(d.added_at, 1, 10)) >= ").push_bind(from.to_string());
        }
        if let Some(to) = q.to.as_deref().filter(|v| !v.is_empty()) {
            b.push(" AND COALESCE(d.doc_date, substr(d.added_at, 1, 10)) <= ").push_bind(to.to_string());
        }
        if let Some(st) = q.status.as_deref().filter(|v| !v.is_empty()) {
            b.push(" AND d.status = ").push_bind(st.to_string());
        }
        if !count {
            // Richtung: Standard je Spalte sinnvoll (Text A–Z, Datum neueste zuerst)
            let dir = |default_desc: bool| match (q.dir.as_deref(), default_desc) {
                (Some("asc"), _) | (None | Some(""), false) => "ASC",
                _ => "DESC",
            };
            let order = match (q.sort.as_deref(), main) {
                (Some("title"), _) => format!(" ORDER BY d.title COLLATE NOCASE {}", dir(false)),
                (Some("correspondent"), _) => format!(" ORDER BY c.name IS NULL, c.name COLLATE NOCASE {}, d.added_at DESC", dir(false)),
                (Some("doc_type"), _) => format!(" ORDER BY t.name IS NULL, t.name COLLATE NOCASE {}, d.added_at DESC", dir(false)),
                (Some("storage_path"), _) => format!(" ORDER BY p.name IS NULL, p.name COLLATE NOCASE {}, d.added_at DESC", dir(false)),
                (Some("size"), _) => format!(" ORDER BY d.size {}", dir(true)),
                (Some("chars"), _) => format!(" ORDER BY d.chars {}, d.added_at DESC", dir(true)),
                (Some("mime"), _) => format!(" ORDER BY d.mime {}, d.added_at DESC", dir(false)),
                (Some("date"), _) => format!(" ORDER BY COALESCE(d.doc_date, substr(d.added_at, 1, 10)) {0}, d.added_at {0}", dir(true)),
                (None | Some(""), Some(_)) => {
                    b.push(" ORDER BY ");
                    push_score(&mut b, &ranked, few);
                    " DESC, COALESCE(d.doc_date, substr(d.added_at, 1, 10)) DESC, d.added_at DESC, d.id".to_string()
                }
                _ => format!(" ORDER BY d.added_at {}", dir(true)),
            };
            b.push(order);
            b.push(" LIMIT ").push_bind(per_page).push(" OFFSET ").push_bind((page - 1) * per_page);
        }
        b
    };

    let total: i64 = build(true, false).build_query_scalar().fetch_one(&state.db).await?;
    // Wie oft ein Begriff im Text steht, nur bei überschaubar vielen Treffern zählen
    let mut rows: Vec<DocRow> = build(false, total <= 2000).build_query_as().fetch_all(&state.db).await?;
    for r in &mut rows {
        r.snippet = r.snippet.take().map(|s| snippet(&s, &search.terms)).filter(|s| !s.is_empty());
    }
    Ok(Json(json!({"total": total, "page": page, "per_page": per_page, "items": rows})))
}

/// Ein Suchbegriff für die Rangfolge
struct Term {
    table: &'static str,
    /// Ausdruck für MATCH
    expr: String,
    text: String,
    /// Seltene Wörter zählen mehr (gemessen an den eigenen Dokumenten)
    weight: f64,
    /// Auch das bloße Vorkommen im Text zählt (bei „ähnliche Dokumente“, wo nicht alle Wörter passen müssen)
    in_text: bool,
}

impl Term {
    /// Gleiche Aufteilung wie in [`parse_search`]
    fn searched(t: &str) -> Option<Self> {
        let (table, expr) = if t.chars().count() >= 3 {
            ("documents_tri", quote(t))
        } else {
            let w: String = t.chars().filter(|c| c.is_alphanumeric()).collect();
            if w.is_empty() {
                return None;
            }
            ("documents_fts", format!("{}*", quote(&w)))
        };
        Some(Term { table, expr, text: t.to_string(), weight: 1.0, in_text: false })
    }
}

/// Gewichte wie bei bm25, aber gezählt nur in den Bereichen des Nutzers. Bei einem einzigen Wort egal.
async fn weigh(db: &sqlx::SqlitePool, user: &str, terms: &mut [Term]) -> ApiResult<()> {
    if terms.len() < 2 {
        return Ok(());
    }
    const MINE: &str = "d.space_id IN (SELECT space_id FROM space_members WHERE user_id = ?)";
    let all: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM documents d WHERE {MINE}")).bind(user).fetch_one(db).await?;
    for t in terms {
        let table = t.table;
        let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM documents d JOIN {table} ON {table}.rowid = d.seq WHERE {MINE} AND {table} MATCH ?")).bind(user).bind(&t.expr).fetch_one(db).await?;
        t.weight = (((all - n) as f64 + 0.5) / (n as f64 + 0.5) + 1.0).ln();
    }
    Ok(())
}

/// Punkte je Dokument: Treffer im Titel zählen am meisten, dann Tags/Absender/Art, Notizen und
/// (`few`) wie oft der Begriff am Anfang des Textes steht.
fn push_score(b: &mut QueryBuilder<Sqlite>, terms: &[Term], few: bool) {
    b.push("(0.0");
    for t in terms {
        for (column, points) in [("title", 10.0), ("meta", 5.0), ("notes", 3.0), ("content", 1.0)] {
            if column == "content" && !t.in_text {
                continue;
            }
            b.push(format!(" + (d.seq IN (SELECT rowid FROM {0} WHERE {0} MATCH ", t.table)).push_bind(format!("{{{column}}} : {}", t.expr)).push(")) * ").push_bind(points * t.weight);
        }
        if few {
            let len = t.text.chars().count() as i64;
            b.push(" + min(5, (length(substr(d.content, 1, 50000)) - length(replace(lower(substr(d.content, 1, 50000)), lower(").push_bind(t.text.clone()).push("), ''))) / ").push_bind(len).push(") * ").push_bind(0.4 * t.weight);
        }
    }
    b.push(")");
}

/// Ausschnitt aufbereiten: Zeilenumbrüche glätten, an Wortgrenzen kürzen, Suchbegriffe
/// mit [[…]] markieren (wie bisher von FTS5 geliefert).
pub fn snippet(raw: &str, terms: &[String]) -> String {
    let flat: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut words: Vec<&str> = flat.split(' ').collect();
    let (mut pre, mut post) = (false, false);
    if words.len() > 4 {
        // Angeschnittene Wörter am Rand weglassen
        words.remove(0);
        words.pop();
        pre = true;
        post = true;
    }
    let text = words.join(" ");
    let chars: Vec<char> = text.chars().collect();
    let lower: Vec<char> = chars.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect();
    let mut marks = vec![false; chars.len()];
    for t in terms {
        let t: Vec<char> = t.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect();
        if t.is_empty() || t.len() > lower.len() {
            continue;
        }
        for i in 0..=lower.len() - t.len() {
            if lower[i..i + t.len()] == t[..] {
                marks[i..i + t.len()].iter_mut().for_each(|m| *m = true);
            }
        }
    }
    let mut out = String::with_capacity(text.len() + 16);
    if pre {
        out.push_str("… ");
    }
    for (i, c) in chars.iter().enumerate() {
        if marks[i] && (i == 0 || !marks[i - 1]) {
            out.push_str("[[");
        }
        out.push(*c);
        if marks[i] && (i + 1 == chars.len() || !marks[i + 1]) {
            out.push_str("]]");
        }
    }
    if post {
        out.push_str(" …");
    }
    out
}

/// Dokument laden und Zugriff prüfen; liefert (space_id, Rolle).
pub async fn access(state: &AppState, user: &CurrentUser, id: &str, min: Role) -> ApiResult<(String, Role)> {
    let space: Option<String> = sqlx::query_scalar("SELECT space_id FROM documents WHERE id = ?").bind(id).fetch_optional(&state.db).await?;
    let space = space.ok_or(ApiError::NotFound)?;
    let role = require_space(state, user, &space, min).await?;
    Ok((space, role))
}

/// Höchstens vier Dateien gleichzeitig im Speicher (acht, wenn genug da ist), je Person zwei
static UPLOADS: LazyLock<Gate> = LazyLock::new(|| Gate::new(if crate::gate::ram_mb() < 3000 { 4 } else { 8 }, 2));

/// Datei empfangen – wer hängen bleibt oder nur zum Schein sendet, gibt seinen Platz wieder frei.
async fn receive(mut field: axum::extract::multipart::Field<'_>, stall: Duration) -> Option<Vec<u8>> {
    let start = std::time::Instant::now();
    let mut data = Vec::new();
    while let Some(chunk) = tokio::time::timeout(stall, field.chunk()).await.ok()?.ok()? {
        data.extend_from_slice(&chunk);
        // Nach fünf Minuten müssen es im Schnitt wenigstens 4 KB/s sein
        let secs = start.elapsed().as_secs();
        if secs > 300 && (data.len() as u64) < secs * 4096 {
            return None;
        }
    }
    Some(data)
}

pub async fn upload(State(state): State<AppState>, user: CurrentUser, mut mp: Multipart) -> ApiResult<Json<Value>> {
    let mut space: Option<String> = None;
    let mut results = Vec::new();
    while let Some(field) = mp.next_field().await.map_err(|_| bad("Das Hochladen wurde unterbrochen. Bitte versuche es noch einmal."))? {
        match field.name() {
            Some("space_id") => {
                let s = field.text().await.map_err(|_| bad("Das Hochladen wurde unterbrochen. Bitte versuche es noch einmal."))?;
                require_space(&state, &user, &s, Role::Editor).await?;
                space = Some(s);
            }
            Some("file") => {
                let space = space.clone().ok_or_else(|| bad("Bitte wähle zuerst einen Bereich aus."))?;
                let name = field.file_name().unwrap_or("dokument").to_string();
                let _slot = UPLOADS.acquire(&user.id, 1, Duration::from_secs(600)).await.ok_or(ApiError::TooManyRequests)?;
                let data = receive(field, Duration::from_secs(60)).await.ok_or_else(|| bad(format!("{name}: Die Datei kam nicht vollständig an. Bitte noch einmal hochladen.")))?;
                let source = if name.starts_with("scan-") { "mobile" } else { "upload" };
                match ingest(&state, &space, Some(&user.id), &name, data, NewDoc { source, ..Default::default() }).await? {
                    Ingested::Created(id) => {
                        crate::audit::log(&state.db, Some(&user.id), Some(&space), "document.upload", &id, &name).await;
                        results.push(json!({"name": name, "id": id, "duplicate": false}));
                    }
                    Ingested::Duplicate(id) => results.push(json!({"name": name, "id": id, "duplicate": true})),
                }
            }
            _ => {}
        }
    }
    if results.is_empty() {
        return Err(bad("Keine Datei erhalten"));
    }
    Ok(Json(json!({"files": results})))
}

#[derive(Serialize, sqlx::FromRow)]
pub struct DocDetail {
    id: String,
    space_id: String,
    title: String,
    correspondent_id: Option<String>,
    doc_type_id: Option<String>,
    storage_path_id: Option<String>,
    doc_date: Option<String>,
    added_at: String,
    updated_at: String,
    original_name: String,
    mime: String,
    size: i64,
    has_archive: bool,
    has_thumb: bool,
    content: String,
    status: String,
    error: String,
    notes: String,
    source: String,
    extracted: String,
    needs_ocr: bool,
    similar_to: Option<String>,
    title_before: Option<String>,
}

pub async fn get(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let (_, role) = access(&state, &user, &id, Role::Viewer).await?;
    let doc: DocDetail = sqlx::query_as(
        "SELECT id, space_id, title, correspondent_id, doc_type_id, storage_path_id, doc_date, added_at, updated_at, original_name, mime, size, has_archive, has_thumb, content, status, error, notes, source, extracted, needs_ocr, similar_to, title_before FROM documents WHERE id = ?",
    )
    .bind(&id)
    .fetch_one(&state.db)
    .await?;
    let tag_ids: Vec<String> = sqlx::query_scalar("SELECT tag_id FROM document_tags WHERE document_id = ?").bind(&id).fetch_all(&state.db).await?;
    let contracts: Vec<(String, String)> = sqlx::query_as("SELECT c.id, c.title FROM contracts c JOIN contract_documents x ON x.contract_id = c.id WHERE x.document_id = ?").bind(&id).fetch_all(&state.db).await?;
    let deadlines: Vec<(String, String, String, Option<String>)> =
        sqlx::query_as("SELECT id, title, due_date, done_at FROM deadlines WHERE document_id = ? ORDER BY due_date").bind(&id).fetch_all(&state.db).await?;
    // Erkannte Angaben als Objekt; Duplikat-Hinweis mit Titel (nur wenn abgeschaltet nicht)
    let f = crate::features::load(&state).await;
    let extracted: Value = if f.extract { serde_json::from_str(&doc.extracted).unwrap_or(Value::Null) } else { Value::Null };
    let similar: Option<(String, String, Option<String>, String)> = match (&doc.similar_to, f.similar) {
        (Some(other), true) => sqlx::query_as("SELECT id, title, doc_date, content FROM documents WHERE id = ? AND space_id = ?").bind(other).bind(&doc.space_id).fetch_optional(&state.db).await?,
        _ => None,
    };
    let dismissed: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM notices_dismissed WHERE key = ?)").bind(format!("similar:{id}")).fetch_one(&state.db).await?;
    let mirror_path: Option<String> = sqlx::query_scalar("SELECT path FROM mirror_files WHERE document_id = ?").bind(&id).fetch_optional(&state.db).await?;
    let owner: Option<String> = sqlx::query_scalar("SELECT COALESCE(NULLIF(u.display_name, ''), u.username) FROM documents d JOIN users u ON u.id = d.created_by WHERE d.id = ?").bind(&id).fetch_optional(&state.db).await?;
    let sha256: String = sqlx::query_scalar("SELECT sha256 FROM documents WHERE id = ?").bind(&id).fetch_one(&state.db).await?;
    // Kam per Post? Dann sagen, ob das Papier weg kann
    let scanned = doc.source != "mail" && (doc.has_archive || doc.mime.starts_with("image/"));
    let paper = (f.paper && scanned && doc.status == "done").then(|| json!({"keep": crate::paper::keep_original(&doc.title, &doc.content)}));
    Ok(Json(json!({
        "paper": paper,
        "custom_fields": crate::docextra::values_of(&state.db, &id).await?,
        "owner": owner,
        "sha256": sha256,
        "mirror_path": mirror_path,
        "extracted": extracted,
        "similar": similar.filter(|_| !dismissed).map(|(id, title, date, content)| json!({"id": id, "title": title, "doc_date": date, "percent": crate::smart::similarity_pct(&doc.content, &content)})),
        "document": doc,
        "tag_ids": tag_ids,
        "role": role,
        "contracts": contracts.into_iter().map(|(id, title)| json!({"id": id, "title": title})).collect::<Vec<_>>(),
        "deadlines": deadlines.into_iter().map(|(id, title, due, done)| json!({"id": id, "title": title, "due_date": due, "done_at": done})).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub struct UpdateBody {
    title: String,
    doc_date: Option<String>,
    correspondent_id: Option<String>,
    doc_type_id: Option<String>,
    tag_ids: Vec<String>,
    notes: String,
    space_id: Option<String>,
    #[serde(default)]
    storage_path_id: Option<String>,
}

/// Genau „JJJJ-MM-TT“. chrono selbst nähme auch Leerraum davor, Vorzeichen und Riesenjahre an.
pub fn valid_date(d: &str) -> bool {
    d.len() == 10 && d.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() }) && chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok()
}

async fn belongs(db: &sqlx::SqlitePool, table: &str, id: &str, space: &str) -> ApiResult<bool> {
    Ok(sqlx::query_scalar(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id = ? AND space_id = ?)")).bind(id).bind(space).fetch_one(db).await?)
}

pub async fn update(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>, Json(b): Json<UpdateBody>) -> ApiResult<Json<Value>> {
    let (space, _) = access(&state, &user, &id, Role::Editor).await?;
    let title = b.title.trim();
    if title.chars().any(char::is_control) {
        return Err(bad("Der Titel darf keine Zeilenumbrüche enthalten"));
    }
    if title.is_empty() || title.chars().count() > 200 {
        return Err(bad("Titel: 1–200 Zeichen"));
    }
    if b.notes.len() > 20_000 {
        return Err(bad("Notiz zu lang"));
    }
    let doc_date = b.doc_date.filter(|d| !d.is_empty());
    if doc_date.as_deref().is_some_and(|d| !valid_date(d)) {
        return Err(bad("Ungültiges Datum"));
    }
    // Zielbereich (Verschieben) – auch dort braucht es Bearbeitungsrechte.
    let target = match b.space_id.filter(|s| *s != space) {
        Some(t) => {
            require_space(&state, &user, &t, Role::Editor).await?;
            t
        }
        None => space.clone(),
    };
    let mut correspondent = b.correspondent_id.filter(|c| !c.is_empty());
    let mut doc_type = b.doc_type_id.filter(|c| !c.is_empty());
    let mut storage_path = b.storage_path_id.filter(|c| !c.is_empty());
    let mut tags = b.tag_ids;
    tags.sort();
    tags.dedup();
    if tags.len() > 500 {
        return Err(bad("Höchstens 500 Tags je Dokument"));
    }
    // Stammdaten müssen zum Bereich gehören. Beim Verschieben namensgleich im Ziel anlegen.
    if let Some(c) = correspondent.clone() {
        if !belongs(&state.db, "correspondents", &c, &space).await? {
            return Err(bad("Absender gehört nicht zu diesem Bereich"));
        }
        if target != space {
            let name: String = sqlx::query_scalar("SELECT name FROM correspondents WHERE id = ?").bind(&c).fetch_one(&state.db).await?;
            correspondent = Some(insert_meta(&state.db, &target, Meta::Correspondents, &name, None).await?);
        }
    }
    if let Some(t) = doc_type.clone() {
        if !belongs(&state.db, "doc_types", &t, &space).await? {
            return Err(bad("Dokumentart gehört nicht zu diesem Bereich"));
        }
        if target != space {
            let name: String = sqlx::query_scalar("SELECT name FROM doc_types WHERE id = ?").bind(&t).fetch_one(&state.db).await?;
            doc_type = Some(insert_meta(&state.db, &target, Meta::Types, &name, None).await?);
        }
    }
    if let Some(p) = storage_path.clone() {
        if !belongs(&state.db, "storage_paths", &p, &space).await? {
            return Err(bad("Speicherpfad gehört nicht zu diesem Bereich"));
        }
        if target != space {
            let (name, path): (String, String) = sqlx::query_as("SELECT name, path FROM storage_paths WHERE id = ?").bind(&p).fetch_one(&state.db).await?;
            let (new, created) = crate::spaces::insert_meta_new(&state.db, &target, Meta::Paths, &name, None).await?;
            if created {
                sqlx::query("UPDATE storage_paths SET path = ? WHERE id = ?").bind(path).bind(&new).execute(&state.db).await?;
            }
            storage_path = Some(new);
        }
    }
    let mut mapped = Vec::new();
    for t in &tags {
        if !belongs(&state.db, "tags", t, &space).await? {
            return Err(bad("Tag gehört nicht zu diesem Bereich"));
        }
        if target != space {
            let (name, color): (String, String) = sqlx::query_as("SELECT name, color FROM tags WHERE id = ?").bind(t).fetch_one(&state.db).await?;
            mapped.push(crate::spaces::insert_tag_by(&state.db, &user.id, &target, &name, &color).await?);
        }
    }
    if target != space {
        tags = mapped;
    }
    let _write = state.write_lock.lock().await;
    let mut tx = state.db.begin().await?;
    // Von Hand geänderter Titel: nie mehr automatisch ersetzen, kein „Zurücksetzen“ mehr
    let found = sqlx::query("UPDATE documents SET title_locked = title_locked OR title <> ?1, title_before = CASE WHEN title <> ?1 THEN NULL ELSE title_before END, title = ?1, doc_date = ?2, correspondent_id = ?3, doc_type_id = ?4, storage_path_id = ?5, notes = ?6, space_id = ?7, updated_at = ?8 WHERE id = ?9 AND space_id = ?10")
        .bind(title)
        .bind(&doc_date)
        .bind(&correspondent)
        .bind(&doc_type)
        .bind(&storage_path)
        .bind(&b.notes)
        .bind(&target)
        .bind(now())
        .bind(&id)
        .bind(&space)
        .execute(&mut *tx)
        .await
        .map_err(|e| match ApiError::from(e) {
            ApiError::Conflict(_) => ApiError::Conflict("Diese Datei liegt im Zielbereich schon".into()),
            other => other,
        })?
        .rows_affected();
    // Inzwischen von jemand anderem verschoben oder gelöscht: Rechte und Tags wurden für den alten Bereich geprüft
    if found == 0 {
        return Err(ApiError::NotFound);
    }
    sqlx::query("DELETE FROM document_tags WHERE document_id = ?").bind(&id).execute(&mut *tx).await?;
    for t in &tags {
        sqlx::query("INSERT OR IGNORE INTO document_tags (document_id, tag_id) VALUES (?, ?)").bind(&id).bind(t).execute(&mut *tx).await?;
    }
    if target != space {
        // Verknüpfungen in den alten Bereich lösen
        sqlx::query("DELETE FROM contract_documents WHERE document_id = ?").bind(&id).execute(&mut *tx).await?;
        sqlx::query("UPDATE deadlines SET document_id = NULL WHERE document_id = ? AND space_id <> ?").bind(&id).bind(&target).execute(&mut *tx).await?;
        // „Doppelt?“-Verweise über Bereichsgrenzen lösen (in beide Richtungen)
        sqlx::query("UPDATE documents SET similar_to = NULL WHERE id = ? OR similar_to = ?").bind(&id).bind(&id).execute(&mut *tx).await?;
        // Unterschriften-Vorgänge ziehen mit um – sonst könnte der alte Bereich das PDF darüber weiter
        // lesen. Bei fertigen Vorgängen entscheidet die unterschriebene Fassung (falls es sie noch gibt).
        sqlx::query("UPDATE sign_requests SET space_id = ?1 WHERE result_document_id = ?2 OR (document_id = ?2 AND (status <> 'done' OR result_document_id IS NULL))").bind(&target).bind(&id).execute(&mut *tx).await?;
    }
    reindex_conn(&mut tx, &id).await?;
    tx.commit().await?;
    drop(_write);
    crate::audit::log(&state.db, Some(&user.id), Some(&target), "document.update", &id, "").await;
    crate::mirror::touch(&state);
    Ok(Json(json!({"ok": true})))
}

pub async fn delete(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let (space, _) = access(&state, &user, &id, Role::Editor).await?;
    let title: String = sqlx::query_scalar("SELECT title FROM documents WHERE id = ?").bind(&id).fetch_one(&state.db).await?;
    // In den Papierkorb – endgültig gelöscht wird erst dort (oder nach 30 Tagen)
    // Eigene Aufgabe: Auch wenn die Seite gerade geschlossen wird, enden offene Unterschriften-Vorgänge mit
    tokio::spawn(async move {
        let gone = {
            let _write = state.write_lock.lock().await;
            let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
            // Inzwischen verschoben? Dann galten die geprüften Rechte für den alten Bereich
            let here: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM documents WHERE id = ? AND space_id = ?)").bind(&id).bind(&space).fetch_one(&mut *tx).await?;
            if !here {
                return Err(ApiError::NotFound);
            }
            let gone = crate::trash::move_in(&mut tx, &id, &user.id).await?;
            tx.commit().await?;
            gone
        };
        crate::trash::remove_files(&state, &gone).await;
        crate::sign::cancel_for_documents(&state, std::slice::from_ref(&id)).await;
        crate::audit::log(&state.db, Some(&user.id), Some(&space), "document.delete", &id, &title).await;
        crate::mirror::touch(&state);
        Ok(())
    })
    .await
    .map_err(anyhow::Error::from)??;
    Ok(Json(json!({"ok": true})))
}

pub async fn reprocess(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let (space, _) = access(&state, &user, &id, Role::Editor).await?;
    // „processing“ gehört dem, der gerade daran arbeitet (Texterkennung oder Seiten bearbeiten)
    let n = sqlx::query("UPDATE documents SET status = 'pending', error = '', attempts = 0, needs_ocr = 0, ocr_force = 1, matched = 0 WHERE id = ? AND space_id = ? AND status <> 'processing'").bind(&id).bind(&space).execute(&state.db).await?.rows_affected();
    if n == 0 {
        return Err(bad("Das Dokument wird gerade gelesen – bitte kurz warten"));
    }
    crate::audit::log(&state.db, Some(&user.id), Some(&space), "document.reprocess", &id, "").await;
    state.worker.notify_one();
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
pub struct FileQuery {
    variant: Option<String>,
    /// „1“/„true“ = herunterladen statt anzeigen
    download: Option<String>,
}

/// Inline nur für harmlose Formate; alles andere (HTML, SVG …) immer als Download.
pub(crate) fn safe_inline(mime: &str) -> bool {
    mime == "application/pdf" || matches!(mime, "image/jpeg" | "image/png" | "image/gif" | "image/webp" | "text/plain")
}

pub(crate) fn disposition(kind: &str, name: &str) -> String {
    let ascii: String = name.chars().map(|c| if c.is_ascii_graphic() || c == ' ' { c } else { '_' }).filter(|c| *c != '"' && *c != '\\').collect();
    let encoded: String = name
        .bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect();
    format!("{kind}; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

/// Lesezugriff protokollieren. Dasselbe innerhalb einer Stunde steht nur einmal da – sonst ließe sich
/// das Protokoll mit lauter gleichen Einträgen überschwemmen.
pub(crate) async fn log_read(state: &AppState, user: &CurrentUser, space: &str, action: &str, id: &str, detail: &str) {
    let since = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let known: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM audit_log WHERE target = ? AND at > ? AND user_id = ? AND space_id = ? AND action = ? AND detail = ?)")
        .bind(id)
        .bind(since)
        .bind(&user.id)
        .bind(space)
        .bind(action)
        .bind(detail)
        .fetch_one(&state.db)
        .await
        .unwrap_or(false);
    if !known {
        crate::audit::log(&state.db, Some(&user.id), Some(space), action, id, detail).await;
    }
}

pub async fn file(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>, Query(q): Query<FileQuery>) -> ApiResult<Response> {
    let (space, _) = access(&state, &user, &id, Role::Viewer).await?;
    let (name, mime, has_archive): (String, String, bool) = sqlx::query_as("SELECT original_name, mime, has_archive FROM documents WHERE id = ?").bind(&id).fetch_one(&state.db).await?;
    let archive = q.variant.as_deref() == Some("archive") && has_archive;
    let variant = if archive { Variant::Archive } else { Variant::Original };
    // Der Platz im Speicher bleibt belegt, bis die Datei abgeholt ist
    let memory = crate::gate::memory(&user.id, storage::stored_size(&state, &id, variant).await, Duration::from_secs(60)).await.ok_or(ApiError::TooManyRequests)?;
    let data = storage::read(&state, &id, variant).await?;
    let (mime, name) = if archive {
        let stem = std::path::Path::new(&name).file_stem().and_then(|s| s.to_str()).unwrap_or("dokument").to_string();
        ("application/pdf".to_string(), format!("{stem}.pdf"))
    } else {
        (mime, name)
    };
    let download = matches!(q.download.as_deref(), Some("1" | "true")) || !safe_inline(&mime);
    log_read(&state, &user, &space, if download { "document.download" } else { "document.view" }, &id, "").await;
    let len = data.len();
    let mut res = Response::new(crate::gate::body(data, memory));
    let h = res.headers_mut();
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    // Was nicht angezeigt wird, kommt als neutrale Datei: sonst ließe sich eine hochgeladene
    // .js-Datei von dieser Adresse als Skript laden (z. B. über eine künftige Lücke).
    let sent_type = if safe_inline(&mime) { mime.as_str() } else { "application/octet-stream" };
    h.insert(header::CONTENT_TYPE, HeaderValue::from_str(sent_type).unwrap_or(HeaderValue::from_static("application/octet-stream")));
    h.insert(header::CONTENT_DISPOSITION, HeaderValue::from_str(&disposition(if download { "attachment" } else { "inline" }, &name)).unwrap_or(HeaderValue::from_static("attachment")));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    // Kein Skript aus hochgeladenen Dateien. PDFs ohne `sandbox`, sonst zeigt Chrome sie nicht an.
    h.insert(
        "content-security-policy",
        HeaderValue::from_static(if mime == "application/pdf" { "default-src 'none'; img-src 'self' data:; style-src 'unsafe-inline'; object-src 'self'" } else { "sandbox; default-src 'none'; img-src 'self' data:; style-src 'unsafe-inline'" }),
    );
    Ok(res)
}

pub async fn thumb(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Response> {
    access(&state, &user, &id, Role::Viewer).await?;
    let has: bool = sqlx::query_scalar("SELECT has_thumb FROM documents WHERE id = ?").bind(&id).fetch_one(&state.db).await?;
    if !has {
        return Err(ApiError::NotFound);
    }
    let data = storage::read(&state, &id, Variant::Thumb).await?;
    let mut res = Response::new(Body::from(data));
    res.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
    res.headers_mut().insert(header::CACHE_CONTROL, // Nicht im Browser-Cache aufheben (gemeinsam genutzte Rechner, nach dem Abmelden)
    HeaderValue::from_static("private, no-store"));
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_syntax() {
        let s = parse_search("versicherung Stadtwerke");
        assert_eq!(s.tri.as_deref(), Some("\"versicherung\" AND \"Stadtwerke\""));
        assert_eq!(s.word, None);
        let s = parse_search("\"Kündigung zum\" -mahnung Vodafone");
        assert_eq!(s.tri.as_deref(), Some("(\"Kündigung zum\" AND \"Vodafone\") NOT \"mahnung\""));
        let s = parse_search("Kfz 24");
        assert_eq!(s.tri.as_deref(), Some("\"Kfz\""));
        assert_eq!(s.word.as_deref(), Some("\"24\"*"));
        // Sonderzeichen können den Ausdruck nicht aufbrechen
        let s = parse_search("\" OR 1=1 -- NEAR(");
        assert!(s.tri.unwrap().split('"').count() % 2 == 1);
        assert_eq!(parse_search("   "), Search::default());
        assert_eq!(snippet("ngs-\nnummer 4711 der Hausratversicherung für Sie. Bitte bea", &["versicherung".into()]), "… nummer 4711 der Hausrat[[versicherung]] für Sie. Bitte …");
    }

    #[test]
    fn titles_and_names() {
        assert_eq!(title_from_name("2024_Rechnung-Strom.pdf"), "2024 Rechnung Strom");
        assert_eq!(clean_filename("../../etc/passwd"), "passwd");
        assert_eq!(clean_filename("C:\\Users\\a\\b\"c.pdf"), "bc.pdf");
    }

    #[test]
    fn dangerous_types_are_downloaded() {
        assert!(safe_inline("application/pdf"));
        assert!(!safe_inline("text/html"));
        assert!(!safe_inline("image/svg+xml"));
    }
}

#[derive(Deserialize)]
pub struct BulkBody {
    ids: Vec<String>,
    /// add_tag | remove_tag | set_correspondent | set_doc_type | set_storage_path | reprocess | delete
    action: String,
    /// ID des Tags/Absenders/…; leer = Zuordnung entfernen
    #[serde(default)]
    value: Option<String>,
}

/// Mehrere Dokumente auf einmal bearbeiten (wie in Paperless).
pub async fn bulk(State(state): State<AppState>, user: CurrentUser, Json(b): Json<BulkBody>) -> ApiResult<Json<Value>> {
    if b.ids.is_empty() || b.ids.len() > 1000 {
        return Err(bad("1 bis 1000 Dokumente auswählen"));
    }
    let mut wanted = b.ids.clone();
    wanted.sort();
    wanted.dedup();
    // Zugriff: Bearbeitungsrecht auf jedes einzelne Dokument
    let mut spaces = std::collections::HashSet::new();
    let mut ids = Vec::new();
    for id in wanted {
        let (space, _) = access(&state, &user, &id, Role::Editor).await?;
        spaces.insert(space.clone());
        ids.push((id, space));
    }
    let value = b.value.clone().filter(|v| !v.is_empty());
    // Zuordnungen gehören zu einem Bereich → nur für Dokumente aus genau diesem Bereich
    let table = match b.action.as_str() {
        "add_tag" | "remove_tag" => Some("tags"),
        "set_correspondent" => Some("correspondents"),
        "set_doc_type" => Some("doc_types"),
        "set_storage_path" => Some("storage_paths"),
        "reprocess" | "delete" => None,
        _ => return Err(bad("Unbekannte Aktion")),
    };
    if let Some(table) = table {
        let needs_value = matches!(b.action.as_str(), "add_tag" | "remove_tag");
        if needs_value && value.is_none() {
            return Err(bad("Bitte ein Tag wählen"));
        }
        if let Some(v) = &value {
            let item_space: Option<String> = sqlx::query_scalar(&format!("SELECT space_id FROM {table} WHERE id = ?")).bind(v).fetch_optional(&state.db).await?;
            let item_space = item_space.ok_or(ApiError::NotFound)?;
            if spaces.len() != 1 || !spaces.contains(&item_space) {
                return Err(bad("Die ausgewählten Dokumente müssen im selben Bereich liegen wie der gewählte Eintrag"));
            }
        }
    }
    // Je Person eine Sammelaktion auf einmal
    static BULK: LazyLock<Gate> = LazyLock::new(|| Gate::new(3, 1));
    let slot = BULK.acquire(&user.id, 1, Duration::from_secs(120)).await.ok_or(ApiError::TooManyRequests)?;
    let count = ids.len();
    // Eigene Aufgabe: Wird die Seite geschlossen, läuft das Angefangene trotzdem ganz durch
    tokio::spawn(async move {
        let _slot = slot;
        bulk_run(&state, &user, &b.action, value.as_deref(), ids).await
    })
    .await
    .map_err(anyhow::Error::from)??;
    Ok(Json(json!({"ok": true, "count": count})))
}

/// `docs`: Dokumente mit dem Bereich, für den die Rechte geprüft wurden
async fn bulk_run(state: &AppState, user: &CurrentUser, action: &str, value: Option<&str>, docs: Vec<(String, String)>) -> ApiResult<()> {
    let spaces: std::collections::HashSet<String> = docs.iter().map(|d| d.1.clone()).collect();
    let mut sized = Vec::with_capacity(docs.len());
    for d in docs {
        let chars: i64 = sqlx::query_scalar("SELECT chars FROM documents WHERE id = ?").bind(&d.0).fetch_optional(&state.db).await?.unwrap_or(0);
        sized.push((d, chars));
    }
    // In Häppchen, damit andere dazwischen schreiben können
    for batch in batches(sized) {
        let mut deleted = Vec::new();
        let mut purged: Vec<String> = Vec::new();
        {
            let _write = state.write_lock.lock().await;
            // Gleich als Schreiber anfangen: Nach einem Lesen wäre „Datenbank belegt“ sonst endgültig
            let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
            for (id, space) in &batch {
                let now_in: Option<(String, String)> = sqlx::query_as("SELECT space_id, title FROM documents WHERE id = ?").bind(id).fetch_optional(&mut *tx).await?;
                // Inzwischen verschoben oder gelöscht
                let Some((_, title)) = now_in.filter(|(s, _)| s == space) else { continue };
                let changed = match action {
                    "add_tag" => sqlx::query("INSERT OR IGNORE INTO document_tags (document_id, tag_id) VALUES (?, ?)").bind(id).bind(value).execute(&mut *tx).await?.rows_affected() > 0,
                    "remove_tag" => sqlx::query("DELETE FROM document_tags WHERE document_id = ? AND tag_id = ?").bind(id).bind(value).execute(&mut *tx).await?.rows_affected() > 0,
                    "set_correspondent" | "set_doc_type" | "set_storage_path" => {
                        let col = match action {
                            "set_correspondent" => "correspondent_id",
                            "set_doc_type" => "doc_type_id",
                            _ => "storage_path_id",
                        };
                        sqlx::query(&format!("UPDATE documents SET {col} = ?1, updated_at = ?2 WHERE id = ?3 AND {col} IS NOT ?1")).bind(value).bind(now()).bind(id).execute(&mut *tx).await?.rows_affected() > 0
                    }
                    "reprocess" => {
                        sqlx::query("UPDATE documents SET status = 'pending', error = '', attempts = 0, needs_ocr = 0, ocr_force = 1, matched = 0 WHERE id = ? AND status <> 'processing'").bind(id).execute(&mut *tx).await?;
                        false
                    }
                    "delete" => {
                        purged.extend(crate::trash::move_in(&mut tx, id, &user.id).await?);
                        deleted.push((id.clone(), space.clone(), title));
                        false
                    }
                    _ => false,
                };
                // Unverändert: Der Suchindex stimmt schon
                if changed {
                    reindex_conn(&mut tx, id).await?;
                }
            }
            tx.commit().await?;
        }
        crate::trash::remove_files(state, &purged).await;
        crate::sign::cancel_for_documents(state, &deleted.iter().map(|d| d.0.clone()).collect::<Vec<_>>()).await;
        for (id, space, title) in &deleted {
            crate::audit::log(&state.db, Some(&user.id), Some(space), "document.delete", id, title).await;
        }
    }
    if action == "reprocess" {
        state.worker.notify_one();
    }
    for s in &spaces {
        crate::matching::forget(s);
    }
    crate::mirror::touch(state);
    Ok(())
}
