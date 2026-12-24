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
/// Liegt dort schon dieselbe Datei aus demselben Bereich, wird die ältere Fassung vorher endgültig
/// entfernt – sie ist inhaltlich gleich. Dokumente anderer Bereiche bleiben immer unberührt, auch
/// bei gleicher Datei oder Paperless-Nummer. Gibt die IDs der entfernten zurück, damit der
/// Aufrufer nach dem Commit die Dateien löscht.
pub async fn move_in(tx: &mut sqlx::SqliteConnection, id: &str, user: &str) -> ApiResult<Vec<String>> {
    let gone: Vec<String> = sqlx::query_scalar(
        "SELECT o.id FROM documents o JOIN documents d ON d.id = ?1
         WHERE o.space_id = 'trash' AND o.id <> d.id AND d.space_id <> 'trash'
           AND o.trashed_from = d.space_id AND substr(o.sha256, 1, 64) = substr(d.sha256, 1, 64)",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    for g in &gone {
        purge_row(tx, g).await?;
    }
    // Alle teilen sich den Bereich „trash“, dort muss die Prüfsumme eindeutig sein → ID anhängen
    sqlx::query("UPDATE documents SET sha256 = substr(sha256, 1, 64) || '@' || id, trashed_from = space_id, trashed_at = ?, trashed_by = ?, space_id = 'trash' WHERE id = ? AND space_id <> 'trash'")
        .bind(now())
        .bind(user)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    Ok(gone)
}

/// Wort für Wort dasselbe wie ein vorhandenes Dokument (z. B. dasselbe Blatt zweimal gescannt)?
/// Dann das neuere selbst in den Papierkorb legen – mit Begründung, 30 Tage wiederherstellbar.
/// Ist der Text nur ähnlich, bleibt es beim Hinweis am Dokument.
pub async fn trash_duplicate(state: &AppState, newer: &str, older: &str, locked: bool) -> anyhow::Result<bool> {
    let row: Option<(String, String, Option<String>, String)> =
        sqlx::query_as("SELECT space_id, content, created_by, title FROM documents WHERE id = ?").bind(newer).fetch_optional(&state.db).await?;
    let Some((space, content, created_by, title)) = row else { return Ok(false) };
    let other: Option<(String, String, String)> = sqlx::query_as("SELECT space_id, content, title FROM documents WHERE id = ?").bind(older).fetch_optional(&state.db).await?;
    let Some((other_space, other_content, other_title)) = other else { return Ok(false) };
    if space == "trash" || space != other_space || !crate::smart::same_text(&content, &other_content) {
        return Ok(false);
    }
    let dismissed: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM notices_dismissed WHERE key = ?)").bind(format!("similar:{newer}")).fetch_one(&state.db).await?;
    if dismissed {
        return Ok(false);
    }
    let gone = {
        let _write = if locked { None } else { Some(state.write_lock.lock().await) };
        let mut tx = state.db.begin().await?;
        let gone = move_in(&mut tx, newer, created_by.as_deref().unwrap_or("")).await.map_err(|e| anyhow::anyhow!("{e}"))?;
        sqlx::query("UPDATE documents SET trashed_reason = ? WHERE id = ?").bind(format!("Doppelt – derselbe Inhalt wie „{other_title}“")).bind(newer).execute(&mut *tx).await?;
        tx.commit().await?;
        gone
    };
    remove_files(state, &gone).await;
    crate::audit::log(&state.db, None, Some(&space), "document.duplicate", newer, &title).await;
    crate::mirror::touch(state);
    tracing::info!("Dokument {newer} („{title}“) ist Wort für Wort gleich wie {older} – in den Papierkorb gelegt");
    Ok(true)
}

/// Einmal beim Start: schon markierte Duplikate mit Wort für Wort gleichem Inhalt aussortieren
/// (aus Versionen, die nur einen Hinweis gezeigt haben).
pub async fn sweep_duplicates(state: AppState) {
    tokio::time::sleep(std::time::Duration::from_secs(60)).await;
    let pairs: Vec<(String, String)> = sqlx::query_as("SELECT id, similar_to FROM documents WHERE similar_to IS NOT NULL AND space_id <> 'trash' AND status = 'done'")
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();
    let mut n = 0;
    for (newer, older) in pairs {
        match trash_duplicate(&state, &newer, &older, false).await {
            Ok(true) => n += 1,
            Ok(false) => {}
            Err(e) => tracing::warn!("Duplikat {newer}: {e:#}"),
        }
    }
    if n > 0 {
        tracing::info!("{n} doppelte Dokumente in den Papierkorb gelegt");
    }
}

/// Zeile samt Suchindex entfernen (Dateien löscht der Aufrufer nach dem Commit).
async fn purge_row(tx: &mut sqlx::SqliteConnection, id: &str) -> ApiResult<()> {
    for table in ["documents_fts", "documents_tri"] {
        sqlx::query(&format!("DELETE FROM {table} WHERE rowid = (SELECT seq FROM documents WHERE id = ?)")).bind(id).execute(&mut *tx).await?;
    }
    sqlx::query("DELETE FROM documents WHERE id = ?").bind(id).execute(&mut *tx).await?;
    Ok(())
}

/// Endgültig löschen (Zeile, Index, Dateien) – aber nur, was jetzt noch im Papierkorb liegt: Bis die
/// Schreibsperre frei ist, kann jemand das Dokument wiederhergestellt haben. `ids` je mit dem
/// Zeitpunkt des Wegwerfens; stimmt er nicht mehr, wurde es zwischendurch zurückgeholt.
/// Liefert die Zahl der wirklich gelöschten Dokumente.
async fn purge(state: &AppState, ids: Vec<(String, String)>) -> ApiResult<usize> {
    if ids.is_empty() {
        return Ok(0);
    }
    let state = state.clone();
    // Eigene Aufgabe: Bricht die Verbindung ab, bleiben sonst Dateien ohne Eintrag liegen
    tokio::spawn(async move {
        let mut gone = Vec::with_capacity(ids.len());
        {
            let _write = state.write_lock.lock().await;
            let mut tx = state.db.begin_with("BEGIN IMMEDIATE").await?;
            for (id, at) in ids {
                let still: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM documents WHERE id = ? AND space_id = 'trash' AND COALESCE(trashed_at, '') = ?)").bind(&id).bind(&at).fetch_one(&mut *tx).await?;
                if still {
                    purge_row(&mut tx, &id).await?;
                    gone.push(id);
                }
            }
            tx.commit().await?;
        }
        remove_files(&state, &gone).await;
        Ok(gone.len())
    })
    .await
    .map_err(anyhow::Error::from)?
}

pub async fn remove_files(state: &AppState, ids: &[String]) {
    for id in ids {
        storage::remove_all(state, id).await;
    }
}

/// Täglich: abgelaufene Einträge und solche, deren Bereich nicht mehr existiert, endgültig löschen.
pub async fn expire(state: &AppState) {
    let cutoff = (chrono::Utc::now() - chrono::Duration::days(KEEP_DAYS)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let ids: Vec<(String, String)> = sqlx::query_as(
        "SELECT id, COALESCE(trashed_at, '') FROM documents WHERE space_id = 'trash'
           AND (trashed_at < ? OR trashed_from IS NULL OR trashed_from NOT IN (SELECT id FROM spaces))",
    )
    .bind(&cutoff)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    match purge(state, ids).await {
        Err(e) => tracing::warn!("Papierkorb leeren fehlgeschlagen: {e:?}"),
        Ok(0) => {}
        Ok(n) => tracing::info!("Papierkorb: {n} abgelaufene Dokumente endgültig gelöscht"),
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
    /// z. B. „Doppelt – gleicher Inhalt wie …“, wenn NexoraVault selbst aussortiert hat
    trashed_reason: String,
}

/// Bereiche, in denen der Nutzer den Papierkorb sieht (Bearbeitungsrechte).
const MY_SPACES: &str = "SELECT space_id FROM space_members WHERE user_id = ? AND role IN ('owner', 'editor')";

pub async fn list(State(state): State<AppState>, user: CurrentUser) -> ApiResult<Json<Vec<TrashRow>>> {
    let rows = sqlx::query_as(&format!(
        "SELECT d.id, d.title, d.original_name, d.mime, d.size, d.doc_date, d.trashed_from, s.name AS space_name, d.trashed_at,
                (SELECT COALESCE(NULLIF(u.display_name, ''), u.username) FROM users u WHERE u.id = d.trashed_by) AS trashed_by,
                strftime('%Y-%m-%dT%H:%M:%SZ', d.trashed_at, '+{KEEP_DAYS} days') AS expires_at, d.trashed_reason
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
        // Als Duplikat aussortiert und zurückgeholt? Dann gilt es als „kein Duplikat“ und wird
        // nicht wieder aussortiert.
        let _ = sqlx::query("INSERT OR IGNORE INTO notices_dismissed (key, space_id, at) SELECT 'similar:' || id, trashed_from, ? FROM documents WHERE id = ? AND trashed_reason <> ''")
            .bind(now())
            .bind(&id)
            .execute(&state.db)
            .await;
        sqlx::query("UPDATE documents SET space_id = trashed_from, sha256 = substr(sha256, 1, 64),
                    paperless_id = CASE WHEN EXISTS(SELECT 1 FROM documents o WHERE o.space_id = documents.trashed_from AND o.paperless_id = documents.paperless_id) THEN NULL ELSE paperless_id END,
                    trashed_from = NULL, trashed_at = NULL, trashed_by = NULL, trashed_reason = '', updated_at = ? WHERE id = ? AND space_id = 'trash'")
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
    let (title, at): (String, String) =
        sqlx::query_as("SELECT title, COALESCE(trashed_at, '') FROM documents WHERE id = ? AND space_id = 'trash'").bind(&id).fetch_optional(&state.db).await?.ok_or(ApiError::NotFound)?;
    if purge(&state, vec![(id.clone(), at)]).await? == 0 {
        return Err(ApiError::NotFound);
    }
    crate::audit::log(&state.db, Some(&user.id), Some(&space), "document.purge", &id, &title).await;
    Ok(Json(json!({"ok": true})))
}

pub async fn empty(State(state): State<AppState>, user: CurrentUser) -> ApiResult<Json<Value>> {
    let ids: Vec<(String, String)> = sqlx::query_as(&format!("SELECT id, COALESCE(trashed_at, '') FROM documents WHERE space_id = 'trash' AND trashed_from IN ({MY_SPACES})"))
        .bind(&user.id)
        .fetch_all(&state.db)
        .await?;
    let deleted = purge(&state, ids).await?;
    crate::audit::log(&state.db, Some(&user.id), None, "trash.empty", "", &format!("{deleted} Dokumente")).await;
    Ok(Json(json!({"ok": true, "deleted": deleted})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::docs_sectest::T;
    use axum::http::StatusCode;

    #[tokio::test]
    async fn wiederhergestelltes_wird_nicht_endgueltig_geloescht() {
        let t = T::new().await;
        let (uid, a, space) = t.user("anna").await;
        let d = t.doc(&space, &uid, "a.txt", b"Wichtiger Brief").await;
        assert_eq!(t.json(&a, "DELETE", &format!("/documents/{d}"), None).await.0, StatusCode::OK);
        let at: String = sqlx::query_scalar("SELECT trashed_at FROM documents WHERE id = ?").bind(&d).fetch_one(&t.state.db).await.unwrap();
        // „Papierkorb leeren“ hat die Liste schon, wartet aber noch – da holt jemand das Dokument zurück
        assert_eq!(t.json(&a, "POST", &format!("/trash/{d}/restore"), None).await.0, StatusCode::OK);
        assert_eq!(purge(&t.state, vec![(d.clone(), at)]).await.unwrap(), 0);
        assert_eq!(storage::read(&t.state, &d, storage::Variant::Original).await.unwrap(), b"Wichtiger Brief");
        assert_eq!(t.json(&a, "GET", &format!("/documents/{d}"), None).await.0, StatusCode::OK);
        // Zurückgeholt und wieder weggeworfen: Die alte Liste gilt nicht mehr
        t.json(&a, "DELETE", &format!("/documents/{d}"), None).await;
        assert_eq!(purge(&t.state, vec![(d.clone(), "2020-01-01T00:00:00Z".into())]).await.unwrap(), 0);
        assert_eq!(t.json(&a, "POST", "/trash/empty", None).await.1["deleted"], 1);
    }

    #[tokio::test]
    async fn gleiche_paperless_nummer_verhindert_das_wiederherstellen_nicht() {
        let t = T::new().await;
        let (uid, a, space) = t.user("anna").await;
        let d = t.doc(&space, &uid, "a.txt", b"eins").await;
        let e = t.doc(&space, &uid, "b.txt", b"zwei").await;
        sqlx::query("UPDATE documents SET paperless_id = 7 WHERE id = ?").bind(&d).execute(&t.state.db).await.unwrap();
        t.json(&a, "DELETE", &format!("/documents/{d}"), None).await;
        sqlx::query("UPDATE documents SET paperless_id = 7 WHERE id = ?").bind(&e).execute(&t.state.db).await.unwrap();
        let r = t.json(&a, "POST", &format!("/trash/{d}/restore"), None).await;
        assert_eq!(r.0, StatusCode::OK, "{}", r.1);
    }
}
