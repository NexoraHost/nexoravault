//! Papier sparen: erkennt, was per Post kam (gescannt) und was digital, schlägt Absender zum
//! Umstellen auf Online-Post vor, sagt je Dokument, ob das Papier weg kann, und zählt mit.

use crate::{
    auth::{require_space, CurrentUser, Role},
    error::{bad, ApiResult},
    state::{now, AppState},
};
use axum::{
    extract::{Query, State},
    Json,
};
use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::OnceLock;

/// Datum, nach dem gezählt wird: das Briefdatum, sonst der Tag des Hochladens – so landen
/// nachträglich eingescannte alte Briefe im richtigen Jahr
const WHEN: &str = "COALESCE(d.doc_date, substr(d.added_at, 1, 10))";

/// Kam per Post: gescannt (Texterkennung nötig) oder als Foto – nicht aus dem E-Mail-Import
pub const PAPER: &str = "(d.source <> 'mail' AND (d.has_archive = 1 OR d.mime LIKE 'image/%'))";

/// Firma, Bank, Versicherung, Kasse … – die bieten fast immer Online-Post an
pub fn is_company(name: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = R.get_or_init(|| {
        Regex::new(r"(?i)\b(gmbh|ag|se|kg|kgaa|ohg|eg|mbh|ltd|inc|bank|sparkasse|volksbank|raiffeisen|stadtwerke|versicherung\w*|krankenkasse|aok|barmer|dak|ikk|bkk|telekom|vodafone|o2|1&1|e\.on|vattenfall|rundfunk|beitragsservice|finanzamt|rentenversicherung)\b").expect("Regex")
    });
    r.is_match(name) || crate::contracts::guess_category(name) != "sonstiges"
}

/// Muss das Original aufbewahrt werden? Dann der Grund, sonst `None` (Scan reicht).
pub fn keep_original(title: &str, content: &str) -> Option<&'static str> {
    const KEEP: &[(&str, &str)] = &[
        (r"geburtsurkunde|heiratsurkunde|eheurkunde|sterbeurkunde|abstammungsurkunde|lebenspartnerschaftsurkunde", "Urkunde vom Standesamt"),
        (r"testament|erbschein|erbvertrag", "Testament oder Erbschein"),
        (r"notari|urkundenrolle|beurkundet", "notarielle Urkunde"),
        (r"grundbuch|grundschuld|hypothek|auflassung", "Grundbuch und Grundschuld"),
        (r"zulassungsbescheinigung\s+teil\s+(?:ii|2)|fahrzeugbrief", "Fahrzeugbrief (Zulassungsbescheinigung Teil II)"),
        (r"\bzeugnis\b|arbeitszeugnis|abiturzeugnis|abschlusszeugnis|diplom|bachelorurkunde|masterurkunde|meisterbrief|gesellenbrief", "Zeugnis oder Abschluss"),
        (r"vorsorgevollmacht|generalvollmacht|patientenverfügung|betreuungsverfügung", "Vollmacht oder Verfügung"),
        (r"bürgschaft|schuldschein|schuldanerkenntnis", "Bürgschaft oder Schuldschein"),
        (r"lebensversicherung|rentenversicherung.*versicherungsschein|versicherungsschein.*(?:lebens|renten)", "Versicherungsschein (wird bei Auszahlung oft im Original verlangt)"),
        (r"einbürgerung|staatsangehörigkeitsausweis|aufenthaltstitel", "Ausweis- oder Einbürgerungsdokument"),
        (r"sparbuch|aktienurkunde|wertpapier\w*urkunde", "Sparbuch oder Wertpapier"),
        (r"\bkaufvertrag\b.*(?:grundstück|wohnung|immobilie)|(?:grundstück|immobilie)\w*\s+kaufvertrag", "Immobilien-Kaufvertrag"),
        (r"rentenbescheid|versicherungsverlauf", "Rentenbescheid (bis zur Rente aufheben)"),
    ];
    static RS: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    let rs = RS.get_or_init(|| KEEP.iter().map(|(p, l)| (Regex::new(&format!("(?is){p}")).expect("Regex"), *l)).collect());
    let head: String = format!("{title}\n{}", content.chars().take(3000).collect::<String>());
    rs.iter().find(|(r, _)| r.is_match(&head)).map(|(_, l)| *l)
}

#[derive(Deserialize)]
pub struct Q {
    space: Option<String>,
}

#[derive(sqlx::FromRow)]
struct SenderRow {
    name: String,
    n: i64,
    last: String,
}

/// Absender, die dir regelmäßig Papier schicken (mind. 3 Briefe in 12 Monaten), ohne die
/// erledigten oder unmöglichen. `scope`: SQL-Bedingung auf `d` mit zwei Platzhaltern (Nutzer, Bereich).
async fn senders(state: &AppState, user: &str, space: Option<&str>) -> ApiResult<Vec<Value>> {
    let since = (chrono::Local::now().date_naive() - chrono::Duration::days(365)).format("%Y-%m-%d").to_string();
    let rows: Vec<SenderRow> = sqlx::query_as(&format!(
        "SELECT MIN(c.name) AS name, COUNT(*) AS n, MAX(COALESCE(d.doc_date, substr(d.added_at, 1, 10))) AS last
         FROM documents d JOIN correspondents c ON c.id = d.correspondent_id
         WHERE d.space_id IN (SELECT space_id FROM space_members WHERE user_id = ?1) AND (?2 IS NULL OR d.space_id = ?2)
           AND {PAPER} AND {WHEN} >= ?3
         GROUP BY lower(c.name) HAVING COUNT(*) >= 3 ORDER BY n DESC, last DESC"
    ))
    .bind(user)
    .bind(space)
    .bind(&since)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::new();
    for r in rows {
        if !is_company(&r.name) {
            continue;
        }
        let hint: Option<(String, String)> = sqlx::query_as("SELECT state, at FROM paper_hints WHERE user_id = ? AND name = ?").bind(user).bind(&r.name).fetch_optional(&state.db).await?;
        let again = match hint {
            Some((s, _)) if s == "impossible" => continue,
            Some((_, at)) => {
                // Umgestellt – kommt trotzdem weiter Papier? Ab 2 neuen Briefen wieder zeigen
                let after: i64 = sqlx::query_scalar(&format!(
                    "SELECT COUNT(*) FROM documents d JOIN correspondents c ON c.id = d.correspondent_id
                     WHERE d.space_id IN (SELECT space_id FROM space_members WHERE user_id = ?) AND c.name = ? COLLATE NOCASE AND {PAPER} AND d.added_at > ?"
                ))
                .bind(user)
                .bind(&r.name)
                .bind(&at)
                .fetch_one(&state.db)
                .await?;
                if after < 2 {
                    continue;
                }
                true
            }
            None => false,
        };
        out.push(json!({"name": r.name, "count": r.n, "last": r.last, "again": again}));
        if out.len() >= 5 {
            break;
        }
    }
    Ok(out)
}

/// Überblick: Papier und digital je Monat (12 Monate), dieses Jahr, Absender zum Umstellen
pub async fn overview(State(state): State<AppState>, user: CurrentUser, Query(q): Query<Q>) -> ApiResult<Json<Value>> {
    if !crate::features::load(&state).await.paper {
        return Ok(Json(json!({"enabled": false})));
    }
    if let Some(s) = &q.space {
        require_space(&state, &user, s, Role::Viewer).await?;
    }
    let since = (chrono::Local::now().date_naive() - chrono::Duration::days(335)).format("%Y-%m-01").to_string();
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let months: Vec<(String, i64, i64)> = sqlx::query_as(&format!(
        "SELECT substr({WHEN}, 1, 7) AS m, COALESCE(SUM({PAPER}), 0), COUNT(*)
         FROM documents d WHERE d.space_id IN (SELECT space_id FROM space_members WHERE user_id = ?1) AND (?2 IS NULL OR d.space_id = ?2)
           AND {WHEN} >= ?3 AND {WHEN} <= ?4
         GROUP BY m ORDER BY m"
    ))
    .bind(&user.id)
    .bind(&q.space)
    .bind(&since)
    .bind(&today)
    .fetch_all(&state.db)
    .await?;
    // Jahre zum Vergleich: erst ab dem Jahr, in dem das erste Dokument ins Archiv kam (auch in
    // Paperless) – ältere Briefe sind nachträglich eingescannte Unterlagen (Geburtsurkunde,
    // alte Verträge) und sagen nichts darüber, wie viel Post noch auf Papier kommt.
    // Nur Jahre mit Dokumenten; Briefe mit Datum in der Zukunft zählen nicht.
    let years: Vec<(String, i64, i64)> = sqlx::query_as(&format!(
        "SELECT substr({WHEN}, 1, 4) AS y, COALESCE(SUM({PAPER}), 0), COUNT(*)
         FROM documents d WHERE d.space_id IN (SELECT space_id FROM space_members WHERE user_id = ?1) AND (?2 IS NULL OR d.space_id = ?2) AND {WHEN} <= ?3
           AND substr({WHEN}, 1, 4) >= (SELECT MIN(substr(e.added_at, 1, 4)) FROM documents e
                                        WHERE e.space_id IN (SELECT space_id FROM space_members WHERE user_id = ?1) AND (?2 IS NULL OR e.space_id = ?2))
         GROUP BY y HAVING COUNT(*) > 0 ORDER BY y"
    ))
    .bind(&user.id)
    .bind(&q.space)
    .bind(&today)
    .fetch_all(&state.db)
    .await?;
    let year = chrono::Local::now().format("%Y").to_string();
    let (paper, total) = years.iter().find(|(y, _, _)| *y == year).map_or((0, 0), |(_, p, t)| (*p, *t));
    let switched: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM paper_hints WHERE user_id = ? AND state = 'switched'").bind(&user.id).fetch_one(&state.db).await?;
    Ok(Json(json!({
        "enabled": true,
        "year": {"year": year, "paper": paper, "digital": total - paper},
        "years": years.into_iter().map(|(y, p, t)| json!({"year": y, "paper": p, "digital": t - p})).collect::<Vec<_>>(),
        "months": months.into_iter().map(|(m, p, t)| json!({"month": m, "paper": p, "digital": t - p})).collect::<Vec<_>>(),
        "senders": senders(&state, &user.id, q.space.as_deref()).await?,
        "switched": switched,
    })))
}

#[derive(Deserialize)]
pub struct HintBody {
    name: String,
    /// switched | impossible | reset
    state: String,
}

/// Absender als „umgestellt“ / „geht nicht“ markieren (gilt nur für dich)
pub async fn set_hint(State(state): State<AppState>, user: CurrentUser, Json(b): Json<HintBody>) -> ApiResult<Json<Value>> {
    let name = b.name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(bad("Name fehlt"));
    }
    match b.state.as_str() {
        "reset" => {
            sqlx::query("DELETE FROM paper_hints WHERE user_id = ? AND name = ?").bind(&user.id).bind(name).execute(&state.db).await?;
        }
        "switched" | "impossible" => {
            sqlx::query("INSERT INTO paper_hints (user_id, name, state, at) VALUES (?, ?, ?, ?) ON CONFLICT (user_id, name) DO UPDATE SET state = excluded.state, at = excluded.at")
                .bind(&user.id)
                .bind(name)
                .bind(&b.state)
                .bind(now())
                .execute(&state.db)
                .await?;
        }
        _ => return Err(bad("Unbekannter Zustand")),
    }
    Ok(Json(json!({"ok": true})))
}

/// Für den Wochenüberblick: (Papierbriefe der letzten 7 Tage, davon von Absendern, die Online-Post anbieten)
pub async fn week_counts(state: &AppState, user: &str) -> anyhow::Result<(i64, i64, Vec<String>)> {
    let since = (chrono::Utc::now() - chrono::Duration::days(7)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let rows: Vec<(Option<String>,)> = sqlx::query_as(&format!(
        "SELECT c.name FROM documents d LEFT JOIN correspondents c ON c.id = d.correspondent_id
         WHERE d.space_id IN (SELECT space_id FROM space_members WHERE user_id = ?) AND {PAPER} AND d.added_at >= ?"
    ))
    .bind(user)
    .bind(&since)
    .fetch_all(&state.db)
    .await?;
    let impossible: Vec<String> = sqlx::query_scalar("SELECT lower(name) FROM paper_hints WHERE user_id = ? AND state = 'impossible'").bind(user).fetch_all(&state.db).await?;
    let mut names: Vec<String> = Vec::new();
    let mut digital = 0;
    for (n,) in &rows {
        if let Some(n) = n.as_deref().filter(|n| is_company(n) && !impossible.contains(&n.to_lowercase())) {
            digital += 1;
            if !names.iter().any(|x| x.eq_ignore_ascii_case(n)) {
                names.push(n.to_string());
            }
        }
    }
    Ok((rows.len() as i64, digital, names))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_and_company() {
        assert_eq!(keep_original("Geburtsurkunde Max", ""), Some("Urkunde vom Standesamt"));
        assert!(keep_original("Scan", "Zulassungsbescheinigung Teil II  Fahrzeug-Ident.-Nr.").is_some());
        assert!(keep_original("Rechnung Stadtwerke", "Abschlag Strom 64 €").is_none());
        assert!(is_company("Stadtwerke Musterstadt GmbH") && is_company("Allianz Versicherungs-AG") && is_company("Sparkasse Köln"));
        assert!(!is_company("Oma Erna") && !is_company("Dr. med. Müller"));
    }
}
