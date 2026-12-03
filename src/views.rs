//! Gespeicherte Ansichten der Dokumentenliste (je Nutzer), z. B. „Posteingang“,
//! „Rechnungen 2025“ – erscheinen in der Seitenleiste und auf der Übersicht.

use crate::{
    auth::CurrentUser,
    error::{bad, ApiError, ApiResult},
    state::{new_id, now, AppState},
};
use axum::{
    extract::{Path, State},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Serialize, sqlx::FromRow)]
pub struct View {
    id: String,
    name: String,
    query: String,
    on_overview: bool,
    in_sidebar: bool,
    position: i64,
}

pub async fn list(State(state): State<AppState>, user: CurrentUser) -> ApiResult<Json<Vec<View>>> {
    let rows = sqlx::query_as("SELECT id, name, query, on_overview, in_sidebar, position FROM saved_views WHERE user_id = ? ORDER BY position, created_at").bind(&user.id).fetch_all(&state.db).await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
pub struct Body {
    name: String,
    query: String,
    on_overview: bool,
    in_sidebar: bool,
    position: Option<i64>,
}

fn check(b: &Body) -> ApiResult<()> {
    let n = b.name.trim();
    if n.is_empty() || n.chars().count() > 60 {
        return Err(bad("Name: 1–60 Zeichen"));
    }
    if b.query.len() > 2000 {
        return Err(bad("Filter zu lang"));
    }
    Ok(())
}

pub async fn create(State(state): State<AppState>, user: CurrentUser, Json(b): Json<Body>) -> ApiResult<Json<Value>> {
    check(&b)?;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM saved_views WHERE user_id = ?").bind(&user.id).fetch_one(&state.db).await?;
    if count >= 50 {
        return Err(bad("Höchstens 50 Ansichten"));
    }
    let id = new_id();
    sqlx::query("INSERT INTO saved_views (id, user_id, name, query, on_overview, in_sidebar, position, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)")
        .bind(&id)
        .bind(&user.id)
        .bind(b.name.trim())
        .bind(&b.query)
        .bind(b.on_overview)
        .bind(b.in_sidebar)
        .bind(b.position.unwrap_or(count))
        .bind(now())
        .execute(&state.db)
        .await?;
    Ok(Json(json!({"id": id})))
}

pub async fn update(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>, Json(b): Json<Body>) -> ApiResult<Json<Value>> {
    check(&b)?;
    let n = sqlx::query("UPDATE saved_views SET name = ?, query = ?, on_overview = ?, in_sidebar = ?, position = COALESCE(?, position) WHERE id = ? AND user_id = ?")
        .bind(b.name.trim())
        .bind(&b.query)
        .bind(b.on_overview)
        .bind(b.in_sidebar)
        .bind(b.position)
        .bind(&id)
        .bind(&user.id)
        .execute(&state.db)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(Json(json!({"ok": true})))
}

pub async fn delete(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    sqlx::query("DELETE FROM saved_views WHERE id = ? AND user_id = ?").bind(&id).bind(&user.id).execute(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}
