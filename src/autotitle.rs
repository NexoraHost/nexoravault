//! Automatische Titel in der Datenbank: ersetzt nichtssagende Titel („Scan 2026-12-01“,
//! „IMG_4711“, „intrum“) durch einen passenden („Intrum – Mahnung Dezember 2026“).
//! Der alte Titel bleibt in `title_before` und lässt sich zurückholen. Titel, die jemand
//! von Hand vergeben hat (`title_locked`), oder Titel aus Paperless bleiben immer.

use crate::{
    auth::{AdminUser, CurrentUser, Role},
    error::{bad, ApiResult},
    state::AppState,
};
use axum::{
    extract::{Path, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(sqlx::FromRow)]
struct Row {
    id: String,
    space_id: String,
    title: String,
    original_name: String,
    content: String,
    source: String,
    doc_date: Option<String>,
    extracted: String,
    correspondent: Option<String>,
    doc_type: Option<String>,
    correspondent_id: Option<String>,
    doc_type_id: Option<String>,
    created_by: Option<String>,
}

const SELECT: &str = "SELECT d.id, d.space_id, d.title, d.original_name, d.content, d.source, d.doc_date, d.extracted,
    c.name AS correspondent, t.name AS doc_type, d.correspondent_id, d.doc_type_id, d.created_by
    FROM documents d LEFT JOIN correspondents c ON c.id = d.correspondent_id LEFT JOIN doc_types t ON t.id = d.doc_type_id";

/// Kommt für einen automatischen Titel in Frage (ohne den Text anzusehen)
const CANDIDATE: &str = "d.space_id <> 'trash' AND d.title_locked = 0 AND d.title_before IS NULL AND d.source <> 'paperless'";

/// Neuer Titel für ein Dokument – oder None, wenn der jetzige bleiben soll.
/// `examples`: eigene Titel desselben Absenders (neueste zuerst) – deren Muster hat Vorrang.
fn propose(r: &Row, own: &[String], examples: &[String]) -> Option<String> {
    if r.content.chars().filter(|c| c.is_alphanumeric()).count() < 40 {
        return None;
    }
    // Nur Titel, die automatisch entstanden sind (Dateiname, Betreff der Mail) – nie von Hand vergebene
    if r.source != "mail" && r.title != crate::documents::title_from_name(&r.original_name) {
        return None;
    }
    let detected;
    let sender = match &r.correspondent {
        Some(c) => Some(c.as_str()),
        None => {
            detected = crate::detect::sender(&r.content, own);
            detected.as_deref()
        }
    };
    if !crate::title::is_weak(&r.title, sender) {
        return None;
    }
    // So, wie du solche Dokumente selbst benennst
    if let Some(t) = crate::title::learned(examples, &r.content, r.doc_date.as_deref()) {
        return (t != r.title).then_some(t);
    }
    let ex: crate::extract::Extracted = serde_json::from_str(&r.extracted).unwrap_or_default();
    let detected_type;
    let doc_type = match &r.doc_type {
        Some(t) => Some(t.as_str()),
        None => {
            detected_type = crate::detect::doc_type(&r.title, &r.content, &ex.kind);
            detected_type
        }
    };
    let new = crate::title::generate(&crate::title::Input { text: &r.content, sender, doc_type, date: r.doc_date.as_deref(), ex: &ex, own })?;
    // Nicht durch etwas ebenso Nichtssagendes ersetzen
    (new != r.title && !crate::title::is_weak(&new, None)).then_some(new)
}

async fn load(state: &AppState, filter: &str, bind: Option<&str>) -> ApiResult<Vec<Row>> {
    let q = format!("{SELECT} WHERE {CANDIDATE} {filter}");
    let mut query = sqlx::query_as::<_, Row>(&q);
    if let Some(b) = bind {
        query = query.bind(b.to_string());
    }
    Ok(query.fetch_all(&state.db).await?)
}

/// Eigene Titel desselben Absenders (gleiche Art bevorzugt), neueste zuerst – für alle Dokumente
/// dieses Absenders gleich (das Dokument selbst hat ja einen nichtssagenden Titel und fällt raus). Nur Titel, die
/// jemand selbst vergeben hat: keine automatischen, keine nichtssagenden („Scan …“).
async fn examples(state: &AppState, r: &Row) -> Vec<String> {
    let Some(cid) = &r.correspondent_id else { return Vec::new() };
    let rows: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT title, doc_type_id FROM documents WHERE space_id = ? AND correspondent_id = ? AND status = 'done' AND title_before IS NULL
         ORDER BY COALESCE(doc_date, substr(added_at, 1, 10)) DESC, added_at DESC LIMIT 40",
    )
    .bind(&r.space_id)
    .bind(cid)
    .fetch_all(&state.db)
    .await
    .map_err(|e| tracing::warn!("Titel-Beispiele: {e}"))
    .unwrap_or_default();
    let sender = r.correspondent.as_deref();
    let good: Vec<(String, Option<String>)> = rows.into_iter().filter(|(t, _)| !crate::title::is_weak(t, sender)).collect();
    let same: Vec<String> = good.iter().filter(|(_, t)| r.doc_type_id.is_some() && *t == r.doc_type_id).map(|(t, _)| t.clone()).collect();
    if same.len() >= 2 { same } else { good.into_iter().map(|(t, _)| t).collect() }
}

async fn proposals(state: &AppState, rows: Vec<Row>) -> Vec<(Row, String)> {
    let mut own_by_space: std::collections::HashMap<(String, Option<String>), Vec<String>> = Default::default();
    let mut items = Vec::with_capacity(rows.len());
    let mut cache: std::collections::HashMap<(String, Option<String>, Option<String>), Vec<String>> = Default::default();
    for r in rows {
        let who = (r.space_id.clone(), r.created_by.clone());
        if !own_by_space.contains_key(&who) {
            let names = crate::process::own_names(state, &r.space_id, r.created_by.as_deref()).await;
            own_by_space.insert(who, names);
        }
        // Gleicher Absender und gleiche Art: Beispiele nur einmal holen
        let key = (r.space_id.clone(), r.correspondent_id.clone(), r.doc_type_id.clone());
        let ex = match cache.get(&key) {
            Some(e) => e.clone(),
            None => {
                let e = examples(state, &r).await;
                cache.insert(key, e.clone());
                e
            }
        };
        items.push((r, ex));
    }
    tokio::task::spawn_blocking(move || {
        items
            .into_iter()
            .filter_map(|(r, ex)| {
                let own = own_by_space.get(&(r.space_id.clone(), r.created_by.clone())).cloned().unwrap_or_default();
                // Ein Dokument, an dem die Regeln scheitern, darf die anderen nicht mitreißen
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| propose(&r, &own, &ex))) {
                    Ok(t) => t.map(|t| (r, t)),
                    Err(_) => {
                        tracing::warn!("Titel für {}: Absturz beim Berechnen abgefangen", r.id);
                        None
                    }
                }
            })
            .collect()
    })
    .await
    .map_err(|e| tracing::warn!("Titelvorschläge: {e}"))
    .unwrap_or_default()
}

/// Titel setzen, nur wenn er sich seit dem Lesen nicht geändert hat. Der Aufrufer hält die Schreibsperre.
/// `user`: wer das ausgelöst hat (None = beim Verarbeiten)
async fn write(state: &AppState, r: &Row, new: &str, user: Option<&str>) -> ApiResult<bool> {
    let done = sqlx::query("UPDATE documents SET title_before = title, title = ? WHERE id = ? AND title = ? AND space_id = ? AND title_locked = 0 AND title_before IS NULL")
        .bind(new)
        .bind(&r.id)
        .bind(&r.title)
        .bind(&r.space_id)
        .execute(&state.db)
        .await?
        .rows_affected()
        == 1;
    if done {
        crate::documents::reindex(&state.db, &r.id).await?;
        crate::audit::log(&state.db, user, Some(&r.space_id), "document.title_auto", &r.id, &format!("{} → {new}", r.title)).await;
    }
    Ok(done)
}

/// Nach dem Lesen eines Dokuments (Verarbeitung). Rechnet ohne Schreibsperre und nimmt sie nur
/// zum Speichern – der Aufrufer darf sie nicht halten.
pub async fn apply(state: &AppState, id: &str) -> ApiResult<Option<String>> {
    let rows = load(state, "AND d.id = ?", Some(id)).await?;
    for (r, new) in proposals(state, rows).await {
        let _write = state.write_lock.lock().await;
        if write(state, &r, &new, None).await? {
            return Ok(Some(new));
        }
    }
    Ok(None)
}

/// Bereiche, in denen der Benutzer Mitglied ist
async fn own_spaces(state: &AppState, user: &str) -> ApiResult<std::collections::HashSet<String>> {
    let list: Vec<String> = sqlx::query_scalar("SELECT space_id FROM space_members WHERE user_id = ?").bind(user).fetch_all(&state.db).await?;
    Ok(list.into_iter().collect())
}

/// Vorschau für vorhandene Dokumente: was würde wie umbenannt. Titel nur aus den Bereichen, in denen
/// der Administrator Mitglied ist – aus allen anderen nur die Anzahl (`others`, in `total` enthalten).
pub async fn preview(State(state): State<AppState>, AdminUser(admin): AdminUser) -> ApiResult<Json<Value>> {
    let rows = load(&state, "AND d.status = 'done' ORDER BY d.added_at DESC", None).await?;
    let list = proposals(&state, rows).await;
    let total = list.len();
    let mine = own_spaces(&state, &admin.id).await?;
    let own: Vec<_> = list.into_iter().filter(|(r, _)| mine.contains(&r.space_id)).collect();
    Ok(Json(json!({
        "total": total,
        "others": total - own.len(),
        "items": own.into_iter().take(500).map(|(r, new)| json!({"id": r.id, "old": r.title, "new": new})).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub struct ApplyBody {
    /// Nur diese Dokumente; fehlt die Liste, alle in Frage kommenden
    ids: Option<Vec<String>>,
    /// Zusätzlich zu `ids`: alle aus Bereichen, in denen man nicht Mitglied ist (Vorschau zeigt nur die Anzahl)
    #[serde(default)]
    others: bool,
}

pub async fn apply_existing(State(state): State<AppState>, AdminUser(admin): AdminUser, Json(b): Json<ApplyBody>) -> ApiResult<Json<Value>> {
    if b.ids.as_ref().is_some_and(|v| v.len() > 10_000) {
        return Err(bad("Zu viele Dokumente auf einmal"));
    }
    let rows = load(&state, "AND d.status = 'done'", None).await?;
    let rows: Vec<Row> = match &b.ids {
        Some(ids) => {
            let set: std::collections::HashSet<&String> = ids.iter().collect();
            let mine = own_spaces(&state, &admin.id).await?;
            rows.into_iter().filter(|r| set.contains(&r.id) || (b.others && !mine.contains(&r.space_id))).collect()
        }
        None => rows,
    };
    let list = proposals(&state, rows).await;
    let mut changed = 0;
    for chunk in list.chunks(50) {
        // in Häppchen, damit Uploads dazwischen nicht warten
        let _write = state.write_lock.lock().await;
        for (r, new) in chunk {
            if write(&state, r, new, Some(&admin.id)).await? {
                changed += 1;
            }
        }
    }
    if changed > 0 {
        crate::mirror::touch(&state);
    }
    Ok(Json(json!({"changed": changed})))
}

/// Automatischen Titel zurücknehmen: alter Titel kommt zurück und wird nie wieder ersetzt
pub async fn restore(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let (space, _) = crate::documents::access(&state, &user, &id, Role::Editor).await?;
    let before: Option<String> = sqlx::query_scalar("SELECT title_before FROM documents WHERE id = ?").bind(&id).fetch_one(&state.db).await?;
    let Some(before) = before else {
        return Err(bad("Hier gibt es nichts zurückzunehmen – den Titel hat NexoraVault nicht automatisch geändert."));
    };
    {
        let _write = state.write_lock.lock().await;
        sqlx::query("UPDATE documents SET title = ?, title_before = NULL, title_locked = 1, updated_at = ? WHERE id = ?")
            .bind(&before)
            .bind(crate::state::now())
            .bind(&id)
            .execute(&state.db)
            .await?;
    }
    crate::documents::reindex(&state.db, &id).await?;
    crate::audit::log(&state.db, Some(&user.id), Some(&space), "document.title_restore", &id, &before).await;
    crate::mirror::touch(&state);
    Ok(Json(json!({"ok": true, "title": before})))
}
