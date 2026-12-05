//! Ordner-Ansicht: Dokumente sortieren sich selbst in Ordner (z. B. Absender › Jahr),
//! nach dem Ordner-Aufbau des Bereichs. Rein virtuell – nichts wird verschoben, und es
//! funktioniert genauso mit verschlüsselter Ablage.

use crate::{
    auth::{require_space, CurrentUser, Role},
    error::{bad, ApiResult},
    mirror::{self, Doc},
    state::AppState,
};
use axum::{
    extract::{Path, Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Deserialize)]
pub struct FolderQuery {
    space: Option<String>,
    /// Ordner-Pfad, Ebenen mit `/` getrennt (bei „Alle Bereiche“ zuerst die Bereichs-ID)
    path: Option<String>,
}

type Row = (String, String, String, String, String, Option<String>, Option<String>, Option<String>, String, Option<String>, String, String, bool, String);

/// Unterordner und Dokumente an einer Stelle des Ordnerbaums
pub async fn list(State(state): State<AppState>, user: CurrentUser, Query(q): Query<FolderQuery>) -> ApiResult<Json<Value>> {
    let space = q.space.filter(|s| !s.is_empty());
    if let Some(s) = &space {
        require_space(&state, &user, s, Role::Viewer).await?;
    }
    let (count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM space_members WHERE user_id = ?").bind(&user.id).fetch_one(&state.db).await?;
    // Über alle Bereiche: oberste Ebene sind die Bereiche selbst
    let multi = space.is_none() && count > 1;
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT d.id, s.id, s.name, COALESCE(sp.path, s.mirror_template), d.title, c.name, t.name, d.doc_date, d.added_at,
                (SELECT group_concat(name, ', ') FROM (SELECT tg.name FROM document_tags x JOIN tags tg ON tg.id = x.tag_id WHERE x.document_id = d.id ORDER BY tg.name COLLATE NOCASE)),
                d.original_name, d.mime, d.has_thumb, d.status
         FROM documents d
         JOIN spaces s ON s.id = d.space_id
         JOIN space_members m ON m.space_id = s.id AND m.user_id = ?
         LEFT JOIN storage_paths sp ON sp.id = d.storage_path_id
         LEFT JOIN correspondents c ON c.id = d.correspondent_id
         LEFT JOIN doc_types t ON t.id = d.doc_type_id
         WHERE (? IS NULL OR d.space_id = ?)",
    )
    .bind(&user.id)
    .bind(&space)
    .bind(&space)
    .fetch_all(&state.db)
    .await?;

    let want: Vec<String> = q.path.as_deref().unwrap_or("").split('/').filter(|s| !s.is_empty()).map(String::from).collect();
    let mut subs: HashMap<String, (String, i64)> = HashMap::new();
    let mut docs = Vec::new();
    let mut crumbs: Vec<String> = Vec::new();
    for (id, space_id, space_name, template, title, corr, ty, date, added, tags, orig, mime, has_thumb, status) in rows {
        let d = Doc { title: title.clone(), correspondent: corr.clone(), doc_type: ty.clone(), doc_date: date.clone(), added_at: added.clone(), tags, original_name: orig, mime: mime.clone(), space: space_name.clone() };
        // (Schlüssel für den Pfad, angezeigter Name)
        let mut parts: Vec<(String, String)> = Vec::new();
        if multi {
            parts.push((space_id.clone(), space_name.clone()));
        }
        parts.extend(mirror::folders(&template, &d).into_iter().map(|f| (f.clone(), f)));
        if parts.len() < want.len() || parts.iter().zip(&want).any(|(p, w)| &p.0 != w) {
            continue;
        }
        if crumbs.is_empty() {
            crumbs = parts[..want.len()].iter().map(|p| p.1.clone()).collect();
        }
        if parts.len() == want.len() {
            docs.push(json!({"id": id, "title": title, "correspondent": corr, "doc_type": ty, "doc_date": date, "added_at": added, "mime": mime, "has_thumb": has_thumb, "status": status, "space_name": space_name}));
        } else {
            let (key, name) = parts[want.len()].clone();
            subs.entry(key).or_insert((name, 0)).1 += 1;
        }
    }
    if !want.is_empty() && crumbs.is_empty() {
        // Ordner gibt es nicht (mehr) – z. B. nach Umbenennen
        return Ok(Json(json!({"path": [], "folders": [], "documents": [], "missing": true})));
    }
    let mut folders: Vec<(String, String, i64)> = subs.into_iter().map(|(k, (n, c))| (k, n, c)).collect();
    // Jahre und Monate: neueste zuerst; sonst alphabetisch, „Ohne …“ ans Ende
    let numeric = !folders.is_empty() && folders.iter().all(|f| f.1.chars().all(|c| c.is_ascii_digit()));
    folders.sort_by(|a, b| {
        if numeric {
            b.1.cmp(&a.1)
        } else {
            let none = |s: &str| s.starts_with("Ohne ") || s == "_";
            none(&a.1).cmp(&none(&b.1)).then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
        }
    });
    docs.sort_by(|a, b| {
        let k = |v: &Value| v["doc_date"].as_str().or(v["added_at"].as_str()).unwrap_or("").to_string();
        k(b).cmp(&k(a))
    });
    let path: Vec<Value> = want.iter().zip(&crumbs).map(|(k, n)| json!({"key": k, "name": n})).collect();
    Ok(Json(json!({
        "path": path,
        "folders": folders.into_iter().map(|(k, n, c)| json!({"key": k, "name": n, "count": c})).collect::<Vec<_>>(),
        "documents": docs,
    })))
}

#[derive(Deserialize)]
pub struct LayoutBody {
    template: String,
}

/// Ordner-Aufbau eines Bereichs ändern (gilt für die Ordner-Ansicht und den Ablage-Ordner)
pub async fn set_layout(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>, Json(b): Json<LayoutBody>) -> ApiResult<Json<Value>> {
    require_space(&state, &user, &id, Role::Owner).await?;
    let template = b.template.trim();
    mirror::validate(template).map_err(bad)?;
    sqlx::query("UPDATE spaces SET mirror_template = ? WHERE id = ?").bind(template).bind(&id).execute(&state.db).await?;
    crate::audit::log(&state.db, Some(&user.id), Some(&id), "space.folders", &id, template).await;
    mirror::touch(&state);
    Ok(Json(json!({"ok": true})))
}
