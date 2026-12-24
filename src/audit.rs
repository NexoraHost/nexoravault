//! Protokoll, wer wann welche Dokumente geöffnet, geändert oder gelöscht hat.

use crate::{auth::{require_space, CurrentUser, Role}, error::ApiResult, state::{now, AppState}};
use axum::{extract::{Path, State}, Json};
use serde::Serialize;
use sqlx::SqlitePool;

pub async fn log(db: &SqlitePool, user: Option<&str>, space: Option<&str>, action: &str, target: &str, detail: &str) {
    let res = sqlx::query("INSERT INTO audit_log (at, user_id, space_id, action, target, detail) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(now())
        .bind(user)
        .bind(space)
        .bind(action)
        .bind(target)
        .bind(detail)
        .execute(db)
        .await;
    if let Err(e) = res {
        tracing::warn!("Protokoll nicht geschrieben: {e}");
    }
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Entry {
    at: String,
    username: Option<String>,
    action: String,
    target: String,
    title: Option<String>,
}

/// Letzte Einträge eines Bereichs – nur für Besitzer. Die Grenze gilt je Person und getrennt für bloßes
/// Ansehen: So kann niemand durch viele Zugriffe andere Einträge aus der Ansicht drängen.
pub async fn list(State(state): State<AppState>, user: CurrentUser, Path(space): Path<String>) -> ApiResult<Json<Vec<Entry>>> {
    require_space(&state, &user, &space, Role::Owner).await?;
    let rows = sqlx::query_as(
        "SELECT a.at, u.username, a.action, a.target, COALESCE(d.title, c.title) AS title
         FROM audit_log a
         LEFT JOIN users u ON u.id = a.user_id
         LEFT JOIN documents d ON d.id = a.target AND d.space_id = a.space_id
         LEFT JOIN contracts c ON c.id = a.target AND c.space_id = a.space_id
         WHERE a.id IN (SELECT id FROM (SELECT id, ROW_NUMBER() OVER (PARTITION BY user_id, action = 'document.view' ORDER BY id DESC) AS n FROM audit_log WHERE space_id = ?) WHERE n <= 500)
         ORDER BY a.id DESC",
    )
    .bind(&space)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(rows))
}
