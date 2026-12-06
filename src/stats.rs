//! Kleine Statistik für die Übersicht: wie viele Dokumente, welche Dateitypen, wie viel Text
//! erkannt, wie viel Speicher, wo es hakt. Nur über Bereiche, in denen der Nutzer Mitglied ist.

use crate::{auth::CurrentUser, error::ApiResult, state::AppState};
use axum::{
    extract::{Query, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub struct StatsQuery {
    space: Option<String>,
}

/// Dateityp lesbar aus dem MIME-Typ (gleiche Einteilung wie in der Dokumentenliste)
const KIND_SQL: &str = "CASE
    WHEN d.mime = 'application/pdf' THEN 'PDF'
    WHEN d.mime IN ('image/jpeg', 'image/jpg') THEN 'JPEG'
    WHEN d.mime = 'image/png' THEN 'PNG'
    WHEN d.mime IN ('image/heic', 'image/heif') THEN 'HEIC'
    WHEN d.mime = 'image/tiff' THEN 'TIFF'
    WHEN d.mime LIKE 'image/%' THEN 'Bild'
    WHEN d.mime LIKE 'text/%' THEN 'Text'
    WHEN d.mime LIKE '%officedocument%' OR d.mime LIKE '%msword%' OR d.mime LIKE '%opendocument%' THEN 'Office'
    ELSE 'Andere' END";

pub async fn stats(State(state): State<AppState>, user: CurrentUser, Query(q): Query<StatsQuery>) -> ApiResult<Json<Value>> {
    // Zugriff: nur eigene Bereiche; ein fremder Bereich im Filter ergibt schlicht nichts
    let scope = "d.space_id IN (SELECT space_id FROM space_members WHERE user_id = ?1) AND (?2 IS NULL OR d.space_id = ?2)";
    let space = q.space.filter(|s| !s.is_empty());

    let (total, size, chars, no_text, pending, failed, with_sender, with_type, this_month): (i64, i64, i64, i64, i64, i64, i64, i64, i64) = sqlx::query_as(&format!(
        "SELECT COUNT(*), COALESCE(SUM(d.size), 0), COALESCE(SUM(d.chars), 0),
                COALESCE(SUM(d.status = 'done' AND d.chars < 40 AND (d.mime = 'application/pdf' OR d.mime LIKE 'image/%')), 0),
                COALESCE(SUM(d.status IN ('pending', 'processing')), 0),
                COALESCE(SUM(d.status = 'failed'), 0),
                COALESCE(SUM(d.correspondent_id IS NOT NULL), 0),
                COALESCE(SUM(d.doc_type_id IS NOT NULL), 0),
                COALESCE(SUM(d.added_at >= strftime('%Y-%m-01', 'now')), 0)
         FROM documents d WHERE {scope}"
    ))
    .bind(&user.id)
    .bind(&space)
    .fetch_one(&state.db)
    .await?;

    let kinds: Vec<(String, i64, i64)> = sqlx::query_as(&format!(
        "SELECT {KIND_SQL} AS kind, COUNT(*), COALESCE(SUM(d.size), 0) FROM documents d WHERE {scope} GROUP BY kind ORDER BY COUNT(*) DESC"
    ))
    .bind(&user.id)
    .bind(&space)
    .fetch_all(&state.db)
    .await?;

    let senders: Vec<(String, i64)> = sqlx::query_as(&format!(
        "SELECT c.name, COUNT(*) AS n FROM documents d JOIN correspondents c ON c.id = d.correspondent_id WHERE {scope} GROUP BY c.id ORDER BY n DESC, c.name LIMIT 6"
    ))
    .bind(&user.id)
    .bind(&space)
    .fetch_all(&state.db)
    .await?;

    let types: Vec<(String, i64)> = sqlx::query_as(&format!(
        "SELECT t.name, COUNT(*) AS n FROM documents d JOIN doc_types t ON t.id = d.doc_type_id WHERE {scope} GROUP BY t.id ORDER BY n DESC, t.name LIMIT 6"
    ))
    .bind(&user.id)
    .bind(&space)
    .fetch_all(&state.db)
    .await?;

    // Neu hinzugekommen je Monat, die letzten 12 Monate (fehlende Monate mit 0) – dazu dieselben
    // Monate ein Jahr davor zum Vergleich
    let months_raw: Vec<(String, i64)> = sqlx::query_as(&format!(
        "SELECT substr(d.added_at, 1, 7) AS m, COUNT(*) FROM documents d WHERE {scope} AND d.added_at >= date('now', 'start of month', '-23 months') GROUP BY m"
    ))
    .bind(&user.id)
    .bind(&space)
    .fetch_all(&state.db)
    .await?;
    let today = chrono::Utc::now().date_naive();
    let months: Vec<Value> = (0..12)
        .rev()
        .filter_map(|back| {
            let d = today.checked_sub_months(chrono::Months::new(back))?;
            let key = d.format("%Y-%m").to_string();
            let prev = d.checked_sub_months(chrono::Months::new(12))?.format("%Y-%m").to_string();
            let n = months_raw.iter().find(|(m, _)| *m == key).map_or(0, |(_, n)| *n);
            let p = months_raw.iter().find(|(m, _)| *m == prev).map_or(0, |(_, n)| *n);
            Some(json!({"month": key, "count": n, "prev": p}))
        })
        .collect();

    // Je Jahr; dazu dieses Jahr bis heute gegen denselben Zeitraum im Vorjahr
    let years: Vec<(String, i64)> = sqlx::query_as(&format!("SELECT substr(d.added_at, 1, 4) AS y, COUNT(*) FROM documents d WHERE {scope} GROUP BY y ORDER BY y"))
        .bind(&user.id)
        .bind(&space)
        .fetch_all(&state.db)
        .await?;
    let (ytd, ytd_prev): (i64, i64) = sqlx::query_as(&format!(
        "SELECT COALESCE(SUM(d.added_at >= date('now', 'start of year')), 0),
                COALESCE(SUM(d.added_at >= date('now', 'start of year', '-1 year') AND d.added_at < date('now', '-1 year', '+1 day')), 0)
         FROM documents d WHERE {scope}"
    ))
    .bind(&user.id)
    .bind(&space)
    .fetch_one(&state.db)
    .await?;

    Ok(Json(json!({
        "total": total,
        "size": size,
        "chars": chars,
        "no_text": no_text,
        "pending": pending,
        "failed": failed,
        "with_sender": with_sender,
        "with_type": with_type,
        "this_month": this_month,
        "kinds": kinds.into_iter().map(|(kind, count, size)| json!({"kind": kind, "count": count, "size": size})).collect::<Vec<_>>(),
        "senders": senders.into_iter().map(|(name, count)| json!({"name": name, "count": count})).collect::<Vec<_>>(),
        "types": types.into_iter().map(|(name, count)| json!({"name": name, "count": count})).collect::<Vec<_>>(),
        "months": months,
        "years": years.into_iter().map(|(year, count)| json!({"year": year, "count": count})).collect::<Vec<_>>(),
        "ytd": {"count": ytd, "prev": ytd_prev},
    })))
}
