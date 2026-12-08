//! Papierkorb: Löschen verschiebt Dokumente in den Bereich `trash` (ohne Mitglieder).
//!
//! Weil alle Listen, Suchen und Zugriffe über die Mitgliedschaft im Bereich gehen, ist ein
//! Dokument im Papierkorb automatisch überall unsichtbar. Sehen und wiederherstellen kann es,
//! wer im ursprünglichen Bereich Bearbeitungsrechte hat. Nach [`KEEP_DAYS`] Tagen wird es
//! endgültig gelöscht.

use crate::{
    auth::{require_space, CurrentUser, Role},
    error::{bad, ApiError, ApiResult},
    state::{now, AppState},
    storage,
};
use axum::{
    extract::{Path, State},
    Json,
};
use serde::Serialize;
use serde_json::{json, Value};

pub const KEEP_DAYS: i64 = 30;

/// Dokument in den Papierkorb legen (innerhalb einer laufenden Transaktion).
/// Liegt dort schon dieselbe Datei (gleiche Prüfsumme oder Paperless-Nummer), wird die ältere
/// Fassung vorher endgültig entfernt – sie ist inhaltlich gleich. Gibt deren IDs zurück, damit
/// der Aufrufer nach dem Commit die Dateien löscht.
pub async fn move_in(tx: &mut sqlx::SqliteConnection, id: &str, user: &str) -> ApiResult<Vec<String>> {
    let gone: Vec<String> = sqlx::query_scalar(
        "SELECT o.id FROM documents o JOIN documents d ON d.id = ?1
         WHERE o.space_id = 'trash' AND o.id <> d.id
           AND (o.sha256 = d.sha256 OR (d.paperless_id IS NOT NULL AND o.paperless_id = d.paperless_id))",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    for g in &gone {
        purge_row(tx, g).await?;
    }
    sqlx::query("UPDATE documents SET trashed_from = space_id, trashed_at = ?, trashed_by = ?, space_id = 'trash' WHERE id = ? AND space_id <> 'trash'")
        .bind(now())
        .bind(user)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    Ok(gone)
}

/// Zeile samt Suchindex entfernen (Dateien löscht der Aufrufer nach dem Commit).
async fn purge_row(tx: &mut sqlx::SqliteConnection, id: &str) -> ApiResult<()> {
    for table in ["documents_fts", "documents_tri"] {
        sqlx::query(&format!("DELETE FROM {table} WHERE rowid = (SELECT seq FROM documents WHERE id = ?)")).bind(id).execute(&mut *tx).await?;
    }
    sqlx::query("DELETE FROM documents WHERE id = ?").bind(id).execute(&mut *tx).await?;
    Ok(())
}

/// Endgültig löschen (Zeile, Index, Dateien).
async fn purge(state: &AppState, ids: &[String]) -> ApiResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    {
        let _write = state.write_lock.lock().await;
        let mut tx = state.db.begin().await?;
        for id in ids {
            purge_row(&mut tx, id).await?;
        }
        tx.commit().await?;
    }
    for id in ids {
        storage::remove_all(state, id).await;
    }
    Ok(())
}

pub async fn remove_files(state: &AppState, ids: &[String]) {
    for id in ids {
        storage::remove_all(state, id).await;
    }
}

/// Täglich: abgelaufene Einträge und solche, deren Bereich nicht mehr existiert, endgültig löschen.
pub async fn expire(state: &AppState) {
    let cutoff = (chrono::Utc::now() - chrono::Duration::days(KEEP_DAYS)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM documents WHERE space_id = 'trash'
           AND (trashed_at < ? OR trashed_from IS NULL OR trashed_from NOT IN (SELECT id FROM spaces))",
    )
    .bind(&cutoff)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    if let Err(e) = purge(state, &ids).await {
        tracing::warn!("Papierkorb leeren fehlgeschlagen: {e:?}");
    } else if !ids.is_empty() {
        tracing::info!("Papierkorb: {} abgelaufene Dokumente endgültig gelöscht", ids.len());
    }
}

#[derive(Serialize, sqlx::FromRow)]
pub struct TrashRow {
    id: String,
    title: String,
    original_name: String,
    mime: String,
    size: i64,
    doc_date: Option<String>,
    trashed_from: String,
    space_name: String,
    trashed_at: String,
    trashed_by: Option<String>,
    expires_at: String,
}

/// Bereiche, in denen der Nutzer den Papierkorb sieht (Bearbeitungsrechte).
const MY_SPACES: &str = "SELECT space_id FROM space_members WHERE user_id = ? AND role IN ('owner', 'editor')";

pub async fn list(State(state): State<AppState>, user: CurrentUser) -> ApiResult<Json<Vec<TrashRow>>> {
    let rows = sqlx::query_as(&format!(
        "SELECT d.id, d.title, d.original_name, d.mime, d.size, d.doc_date, d.trashed_from, s.name AS space_name, d.trashed_at,
                (SELECT COALESCE(NULLIF(u.display_name, ''), u.username) FROM users u WHERE u.id = d.trashed_by) AS trashed_by,
                strftime('%Y-%m-%dT%H:%M:%SZ', d.trashed_at, '+{KEEP_DAYS} days') AS expires_at
         FROM documents d JOIN spaces s ON s.id = d.trashed_from
         WHERE d.space_id = 'trash' AND d.trashed_from IN ({MY_SPACES})
         ORDER BY d.trashed_at DESC LIMIT 2000"
    ))
    .bind(&user.id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(rows))
}

/// Ursprünglicher Bereich eines Dokuments im Papierkorb – mit Rechteprüfung.
async fn origin(state: &AppState, user: &CurrentUser, id: &str) -> ApiResult<String> {
    let from: Option<Option<String>> =
        sqlx::query_scalar("SELECT trashed_from FROM documents WHERE id = ? AND space_id = 'trash'").bind(id).fetch_optional(&state.db).await?;
    let from = from.flatten().ok_or(ApiError::NotFound)?;
    require_space(state, user, &from, Role::Editor).await?;
    Ok(from)
}

pub async fn restore(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let space = origin(&state, &user, &id).await?;
    let res = {
        let _write = state.write_lock.lock().await;
        sqlx::query("UPDATE documents SET space_id = trashed_from, trashed_from = NULL, trashed_at = NULL, trashed_by = NULL, updated_at = ? WHERE id = ? AND space_id = 'trash'")
            .bind(now())
            .bind(&id)
            .execute(&state.db)
            .await
    };
    if let Err(sqlx::Error::Database(e)) = &res {
        if e.is_unique_violation() {
            return Err(bad("Dieselbe Datei liegt in diesem Bereich schon wieder – das Dokument im Papierkorb wird nicht gebraucht."));
        }
    }
    res?;
    let title: String = sqlx::query_scalar("SELECT title FROM documents WHERE id = ?").bind(&id).fetch_one(&state.db).await?;
    crate::audit::log(&state.db, Some(&user.id), Some(&space), "document.restore", &id, &title).await;
    crate::mirror::touch(&state);
    Ok(Json(json!({"ok": true, "space_id": space})))
}

pub async fn delete(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let space = origin(&state, &user, &id).await?;
    let title: String = sqlx::query_scalar("SELECT title FROM documents WHERE id = ?").bind(&id).fetch_one(&state.db).await?;
    purge(&state, std::slice::from_ref(&id)).await?;
    crate::audit::log(&state.db, Some(&user.id), Some(&space), "document.purge", &id, &title).await;
    Ok(Json(json!({"ok": true})))
}

pub async fn empty(State(state): State<AppState>, user: CurrentUser) -> ApiResult<Json<Value>> {
    let ids: Vec<String> = sqlx::query_scalar(&format!("SELECT id FROM documents WHERE space_id = 'trash' AND trashed_from IN ({MY_SPACES})"))
        .bind(&user.id)
        .fetch_all(&state.db)
        .await?;
    purge(&state, &ids).await?;
    crate::audit::log(&state.db, Some(&user.id), None, "trash.empty", "", &format!("{} Dokumente", ids.len())).await;
    Ok(Json(json!({"ok": true, "deleted": ids.len()})))
}
