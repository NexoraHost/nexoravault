//! Hinweise, die NexoraVault von selbst gibt – jeweils einzeln abschaltbar:
//! - **Fehlt etwas?** Ein Absender schickt regelmäßig (monatlich, vierteljährlich, jährlich),
//!   aber das nächste Dokument ist überfällig.
//! - **Preiserhöhung:** Der Betrag ist gegenüber den letzten Malen deutlich gestiegen.
//! - **Doppelt?** Derselbe Brief wurde zweimal (leicht anders) eingescannt.

use crate::{
    auth::{require_space, CurrentUser, Role},
    error::{bad, ApiResult},
    features,
    matching::normalize,
    state::{now, AppState},
};
use axum::{
    extract::{Query, State},
    Json,
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

// ---------- Fingerabdruck für ähnliche Dokumente ----------

fn fnv1a_parts(parts: &[&str]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            h ^= b' ' as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        for b in p.bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    h
}

/// SimHash über Dreiergruppen von Wörtern: ähnliche Texte → fast gleiche 64 Bit.
/// `None` bei zu wenig Text (dann wäre der Vergleich nicht aussagekräftig).
/// Inhalt ohne Leerzeichen, Satzzeichen und Groß-/Kleinschreibung – zwei Dokumente mit gleichem
/// Schlüssel haben Wort für Wort denselben Text.
pub fn text_key(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Wort für Wort derselbe Text (und genug davon, damit leere Scans nicht als gleich gelten)
pub fn same_text(a: &str, b: &str) -> bool {
    let (x, y) = (text_key(a), text_key(b));
    x.chars().count() >= 40 && x == y
}

/// Wie viel Prozent der Wörter beide Texte gemeinsam haben (für den Hinweis „98 % gleich“)
pub fn similarity_pct(a: &str, b: &str) -> u8 {
    let words = |t: &str| -> std::collections::HashSet<String> {
        t.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 2).map(str::to_lowercase).collect()
    };
    let (x, y) = (words(a), words(b));
    let union = x.union(&y).count();
    if union == 0 {
        return 0;
    }
    if same_text(a, b) {
        return 100;
    }
    // nie 100 %, wenn der Text nicht wirklich gleich ist
    ((x.intersection(&y).count() * 100 / union) as u8).min(99)
}

pub fn simhash(text: &str) -> Option<i64> {
    // Die ersten ~30 000 Zeichen reichen, um zwei Scans desselben Briefs zu erkennen
    let end = text.char_indices().nth(30_000).map_or(text.len(), |(i, _)| i);
    let norm = normalize(&text[..end]);
    let words: Vec<&str> = norm.split(' ').filter(|w| w.len() > 1).take(5_000).collect();
    if words.len() < 30 {
        return None;
    }
    let mut v = [0i32; 64];
    for w in words.windows(3) {
        // Dreiergruppe ohne Zwischen-String hashen
        let h = fnv1a_parts(w);
        for (i, slot) in v.iter_mut().enumerate() {
            *slot += if h >> i & 1 == 1 { 1 } else { -1 };
        }
    }
    let mut out: u64 = 0;
    for (i, slot) in v.iter().enumerate() {
        if *slot > 0 {
            out |= 1 << i;
        }
    }
    Some(out as i64)
}

/// Ab so vielen abweichenden Bits gilt ein Dokument nicht mehr als „fast gleich“ (OCR-Fehler
/// verändern einige Bits). Zusätzlich müssen Datum und Betrag gleich sein – sonst sähen
/// z. B. zwei Monatsrechnungen desselben Absenders wie Duplikate aus.
const SIMILAR_BITS: u32 = 10;
/// Ohne Datum auf beiden Seiten: nur fast identischer Text
const SIMILAR_BITS_NO_DATE: u32 = 4;

/// Sucht im selben Bereich ein älteres, fast gleiches Dokument.
pub async fn find_similar(db: &sqlx::SqlitePool, space: &str, id: &str, hash: i64, date: Option<&str>, amount: Option<i64>) -> anyhow::Result<Option<String>> {
    // Nur Kandidaten mit gleichem Datum (bzw. beide ohne) – nicht das ganze Archiv
    let rows: Vec<(String, i64, Option<String>, Option<i64>)> = sqlx::query_as(
        "SELECT id, simhash, doc_date, amount_cents FROM documents WHERE space_id = ? AND id <> ? AND simhash IS NOT NULL AND doc_date IS ? ORDER BY added_at LIMIT 500",
    )
    .bind(space)
    .bind(id)
    .bind(date)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .find(|(_, h, d, a)| {
            let bits = ((*h ^ hash) as u64).count_ones();
            let same_amount = a.is_none() || amount.is_none() || *a == amount;
            match (date, d.as_deref()) {
                (Some(x), Some(y)) => x == y && same_amount && bits <= SIMILAR_BITS,
                (None, None) => same_amount && bits <= SIMILAR_BITS_NO_DATE,
                _ => false,
            }
        })
        .map(|(id, ..)| id))
}

// ---------- Hinweise ----------

#[derive(Debug, Clone, Serialize)]
pub struct Notice {
    pub key: String,
    /// missing | price | similar | contract_price
    pub kind: &'static str,
    pub space_id: String,
    pub title: String,
    pub detail: String,
    /// Zugehöriges Dokument (zum Öffnen)
    pub document_id: String,
    pub date: String,
}

pub fn eur(cents: i64) -> String {
    let euros = cents / 100;
    let mut s = euros.to_string();
    let mut i = s.len() as i64 - 3;
    while i > 0 {
        s.insert(i as usize, '.');
        i -= 3;
    }
    format!("{s},{:02} €", (cents % 100).abs())
}

fn de(d: NaiveDate) -> String {
    d.format("%d.%m.%Y").to_string()
}

#[derive(sqlx::FromRow)]
struct Row {
    id: String,
    space_id: String,
    title: String,
    correspondent_id: String,
    correspondent: String,
    doc_type_id: Option<String>,
    doc_type: Option<String>,
    doc_date: String,
    amount_cents: Option<i64>,
}

/// (Name, Toleranz in Tagen) für einen typischen Abstand – sonst kein Rhythmus
fn cadence(gap: i64) -> Option<(&'static str, i64)> {
    Some(match gap {
        26..=35 => ("jeden Monat", 12),
        55..=66 => ("alle zwei Monate", 15),
        84..=98 => ("jedes Vierteljahr", 20),
        172..=192 => ("jedes halbe Jahr", 30),
        345..=385 => ("jedes Jahr", 35),
        _ => return None,
    })
}

fn median(mut v: Vec<i64>) -> i64 {
    v.sort_unstable();
    v[v.len() / 2]
}

/// Fehlende Dokumente und Preiserhöhungen aus den Dokumenten einer Gruppe (Absender + Art)
fn analyse(group: &[Row], today: NaiveDate, f: &features::Features, out: &mut Vec<Notice>) {
    let dated: Vec<(NaiveDate, &Row)> = group.iter().filter_map(|r| NaiveDate::parse_from_str(&r.doc_date, "%Y-%m-%d").ok().map(|d| (d, r))).collect();
    let Some(&(last_date, last)) = dated.last() else { return };
    let what = last.doc_type.clone().unwrap_or_else(|| "Dokument".into());

    if f.missing {
        let mut days: Vec<NaiveDate> = dated.iter().map(|(d, _)| *d).collect();
        days.dedup();
        if days.len() >= 3 {
            let gaps: Vec<i64> = days.windows(2).map(|w| (w[1] - w[0]).num_days()).collect();
            let m = median(gaps.clone());
            if let Some((label, tol)) = cadence(m) {
                let regular = gaps.iter().filter(|g| (**g - m).abs() * 4 <= m).count();
                let plus = |days: i64| last_date.checked_add_signed(chrono::Duration::days(days)).unwrap_or(NaiveDate::MAX);
                let expected = plus(m);
                // Regelmäßig genug, überfällig – aber nicht ewig (dann ist der Vertrag wohl beendet)
                if regular * 3 >= gaps.len() * 2 && today > plus(m + tol) && today <= plus(m * 3 + tol) {
                    out.push(Notice {
                        key: format!("missing:{}:{}:{}", last.correspondent_id, last.doc_type_id.as_deref().unwrap_or("-"), last.doc_date),
                        kind: "missing",
                        space_id: last.space_id.clone(),
                        title: format!("{}: {} fehlt", last.correspondent, what),
                        detail: format!("Kommt sonst {label} – das letzte ist vom {}. Das nächste wäre um den {} fällig gewesen.", de(last_date), de(expected)),
                        document_id: last.id.clone(),
                        date: expected.to_string(),
                    });
                }
            }
        }
    }

    if f.price {
        let amounts: Vec<(NaiveDate, &Row, i64)> = dated.iter().filter_map(|(d, r)| r.amount_cents.map(|a| (*d, *r, a))).collect();
        if let Some((&(d, r, a), before)) = amounts.split_last() {
            if !before.is_empty() && (today - d).num_days() <= 120 {
                let prev = median(before.iter().rev().take(3).map(|x| x.2).collect());
                if prev > 0 && a * 100 > prev * 105 && a - prev >= 100 {
                    let pct = ((a - prev) as f64 / prev as f64 * 100.0).round() as i64;
                    out.push(Notice {
                        key: format!("price:{}", r.id),
                        kind: "price",
                        space_id: r.space_id.clone(),
                        title: format!("{}: {} um {pct} % gestiegen", r.correspondent, if what == "Dokument" { "Betrag".to_string() } else { what.clone() }),
                        detail: format!("Bisher {}, jetzt {} – laut „{}“ vom {}.", eur(prev), eur(a), r.title, de(d)),
                        document_id: r.id.clone(),
                        date: r.doc_date.clone(),
                    });
                }
            }
        }
    }
}

pub async fn for_user(state: &AppState, user_id: &str, space: Option<&str>) -> anyhow::Result<Vec<Notice>> {
    let f = features::load(state).await;
    let mut out = Vec::new();
    let today = crate::contracts::today();
    if f.missing || f.price {
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT d.id, d.space_id, d.title, d.correspondent_id, c.name AS correspondent, d.doc_type_id, t.name AS doc_type, d.doc_date, d.amount_cents
             FROM documents d JOIN correspondents c ON c.id = d.correspondent_id LEFT JOIN doc_types t ON t.id = d.doc_type_id
             WHERE d.space_id IN (SELECT space_id FROM space_members WHERE user_id = ?) AND (? IS NULL OR d.space_id = ?)
               AND d.doc_date IS NOT NULL AND d.doc_date >= date('now', '-3 years') AND d.similar_to IS NULL
             ORDER BY d.space_id, d.correspondent_id, d.doc_type_id, d.doc_date",
        )
        .bind(user_id)
        .bind(space)
        .bind(space)
        .fetch_all(&state.db)
        .await?;
        let mut groups: BTreeMap<(String, String, String), Vec<Row>> = BTreeMap::new();
        for r in rows {
            groups.entry((r.space_id.clone(), r.correspondent_id.clone(), r.doc_type_id.clone().unwrap_or_default())).or_default().push(r);
        }
        for g in groups.values() {
            analyse(g, today, &f, &mut out);
        }
    }
    if f.similar {
        let rows: Vec<(String, String, String, Option<String>, String, Option<String>)> = sqlx::query_as(
            "SELECT d.id, d.space_id, d.title, d.doc_date, o.title, o.doc_date FROM documents d JOIN documents o ON o.id = d.similar_to AND o.space_id = d.space_id
             WHERE d.space_id IN (SELECT space_id FROM space_members WHERE user_id = ?) AND (? IS NULL OR d.space_id = ?)",
        )
        .bind(user_id)
        .bind(space)
        .bind(space)
        .fetch_all(&state.db)
        .await?;
        for (id, space_id, title, date, other, other_date) in rows {
            let when = other_date.and_then(|d| NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok()).map(|d| format!(" vom {}", de(d))).unwrap_or_default();
            out.push(Notice {
                key: format!("similar:{id}"),
                kind: "similar",
                space_id,
                title: format!("Doppelt? „{title}“"),
                detail: format!("Sieht fast genauso aus wie „{other}“{when}. Wenn es dasselbe ist, kannst du eines löschen."),
                document_id: id,
                date: date.unwrap_or_default(),
            });
        }
    }
    // Vertrag hat einen neuen Betrag bekommen (aus einem Brief übernommen, letzte 60 Tage)
    let changes: Vec<(i64, String, String, String)> = sqlx::query_as(
        "SELECT a.id, a.space_id, a.detail, a.at FROM audit_log a JOIN contracts c ON c.id = a.target AND c.space_id = a.space_id
         WHERE a.action = 'contract.price' AND a.at >= ? AND a.space_id IN (SELECT space_id FROM space_members WHERE user_id = ?) AND (? IS NULL OR a.space_id = ?)",
    )
    .bind((chrono::Utc::now() - chrono::Duration::days(60)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
    .bind(user_id)
    .bind(space)
    .bind(space)
    .fetch_all(&state.db)
    .await?;
    for (aid, space_id, detail, at) in changes {
        let Ok(v) = serde_json::from_str::<Value>(&detail) else { continue };
        let (old, new) = (v["old"].as_i64().unwrap_or(0), v["new"].as_i64().unwrap_or(0));
        let per = match v["interval"].as_str().unwrap_or("") {
            "yearly" => " im Jahr",
            "quarterly" => " im Quartal",
            "halfyearly" => " im Halbjahr",
            _ => " im Monat",
        };
        let pct = if old > 0 { ((new - old) as f64 / old as f64 * 100.0).round() as i64 } else { 0 };
        out.push(Notice {
            key: format!("cprice:{aid}"),
            kind: "contract_price",
            space_id,
            title: format!("{}: {} {} %", v["title"].as_str().unwrap_or("Vertrag"), if new > old { "teurer um" } else { "günstiger um" }, pct.abs()),
            detail: format!("Bisher {}{per}, jetzt {}{per} – im Vertrag schon eingetragen. Lohnt sich ein Wechsel oder eine Kündigung?", eur(old), eur(new)),
            document_id: v["document_id"].as_str().unwrap_or("").to_string(),
            date: v["date"].as_str().map(String::from).unwrap_or_else(|| at.chars().take(10).collect()),
        });
    }
    if !out.is_empty() {
        let dismissed: HashSet<(String, String)> = sqlx::query_as("SELECT key, space_id FROM notices_dismissed WHERE space_id IN (SELECT space_id FROM space_members WHERE user_id = ?)")
            .bind(user_id)
            .fetch_all(&state.db)
            .await?
            .into_iter()
            .collect();
        // Zählt nur, wenn im Bereich des Hinweises weggeklickt
        out.retain(|n| !dismissed.contains(&(n.key.clone(), n.space_id.clone())));
    }
    out.sort_by(|a, b| b.date.cmp(&a.date));
    Ok(out)
}

#[derive(Deserialize)]
pub struct NoticeQuery {
    space: Option<String>,
}

pub async fn list(State(state): State<AppState>, user: CurrentUser, Query(q): Query<NoticeQuery>) -> ApiResult<Json<Value>> {
    if let Some(s) = &q.space {
        require_space(&state, &user, s, Role::Viewer).await?;
    }
    Ok(Json(json!({"notices": for_user(&state, &user.id, q.space.as_deref()).await?})))
}

#[derive(Deserialize)]
pub struct DismissBody {
    key: String,
    space_id: String,
}

pub async fn dismiss(State(state): State<AppState>, user: CurrentUser, Json(b): Json<DismissBody>) -> ApiResult<Json<Value>> {
    require_space(&state, &user, &b.space_id, Role::Editor).await?;
    if b.key.len() > 200 || !["missing:", "price:", "similar:", "contract:", "task:", "cprice:"].iter().any(|p| b.key.starts_with(p)) {
        return Err(bad("Unbekannter Hinweis"));
    }
    // Hinweise zu einem Dokument: nur, wenn das Dokument in diesem Bereich liegt (sonst könnte
    // man Hinweise und automatische Verträge in fremden Bereichen abschalten)
    for p in ["similar:", "contract:", "task:", "price:"] {
        if let Some(doc) = b.key.strip_prefix(p) {
            let here: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM documents WHERE id = ? AND space_id = ?)").bind(doc).bind(&b.space_id).fetch_one(&state.db).await?;
            if !here {
                return Err(crate::error::ApiError::NotFound);
            }
        }
    }
    // „Fehlt etwas?“ gehört zu einem Absender dieses Bereichs
    if let Some(rest) = b.key.strip_prefix("missing:") {
        let sender = rest.split(':').next().unwrap_or("");
        let here: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM correspondents WHERE id = ? AND space_id = ?)").bind(sender).bind(&b.space_id).fetch_one(&state.db).await?;
        if !here {
            return Err(crate::error::ApiError::NotFound);
        }
    }
    if let Some(aid) = b.key.strip_prefix("cprice:") {
        let here: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM audit_log WHERE id = ? AND space_id = ?)").bind(aid.parse::<i64>().unwrap_or(-1)).bind(&b.space_id).fetch_one(&state.db).await?;
        if !here {
            return Err(crate::error::ApiError::NotFound);
        }
    }
    // „Doppelt?“ wegklicken heißt: ist kein Duplikat → Verknüpfung lösen (nur im eigenen Bereich)
    if let Some(id) = b.key.strip_prefix("similar:") {
        sqlx::query("UPDATE documents SET similar_to = NULL WHERE id = ? AND space_id = ?").bind(id).bind(&b.space_id).execute(&state.db).await?;
    }
    sqlx::query("INSERT OR IGNORE INTO notices_dismissed (key, space_id, at) VALUES (?, ?, ?)").bind(&b.key).bind(&b.space_id).bind(now()).execute(&state.db).await?;
    Ok(Json(json!({"ok": true})))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, date: &str, amount: Option<i64>) -> Row {
        Row {
            id: id.into(),
            space_id: "s".into(),
            title: format!("Rechnung {date}"),
            correspondent_id: "c".into(),
            correspondent: "Stadtwerke".into(),
            doc_type_id: Some("t".into()),
            doc_type: Some("Abschlag".into()),
            doc_date: date.into(),
            amount_cents: amount,
        }
    }

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn missing_monthly() {
        let g = vec![row("1", "2025-07-03", None), row("2", "2025-08-04", None), row("3", "2025-09-02", None), row("4", "2025-10-03", None)];
        let f = features::Features::default();
        let mut out = Vec::new();
        analyse(&g, d("2025-11-10"), &f, &mut out);
        assert!(out.is_empty(), "noch innerhalb der Toleranz");
        analyse(&g, d("2025-11-20"), &f, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].kind, "missing");
        out.clear();
        analyse(&g, d("2026-06-01"), &f, &mut out);
        assert!(out.is_empty(), "zu lange her – Vertrag wohl beendet");
        let off = features::Features { missing: false, ..Default::default() };
        analyse(&g, d("2025-11-20"), &off, &mut out);
        assert!(out.is_empty(), "abgeschaltet");
    }

    #[test]
    fn price_rise() {
        let g = vec![row("1", "2025-08-01", Some(8000)), row("2", "2025-09-01", Some(8000)), row("3", "2025-10-01", Some(8100)), row("4", "2025-11-01", Some(9200))];
        let mut out = Vec::new();
        analyse(&g, d("2025-11-05"), &features::Features { missing: false, ..Default::default() }, &mut out);
        assert_eq!(out.len(), 1);
        assert!(out[0].title.contains("15 %"), "{}", out[0].title);
        assert!(out[0].detail.contains("80,00 €") && out[0].detail.contains("92,00 €"));
        // kleine Schwankung → nichts
        let g = vec![row("1", "2025-09-01", Some(8000)), row("2", "2025-10-01", Some(8200))];
        out.clear();
        analyse(&g, d("2025-10-05"), &features::Features::default(), &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn similar_texts() {
        let a = "Sehr geehrte Damen und Herren, hiermit bestätigen wir den Eingang Ihrer Zahlung über 120 Euro für die Rechnung vom dritten November. \
                 Ihr Kundenkonto ist damit ausgeglichen. Bei Fragen erreichen Sie uns montags bis freitags von acht bis achtzehn Uhr unter der bekannten Rufnummer. \
                 Mit freundlichen Grüßen Ihre Stadtwerke Musterstadt Kundenservice Abteilung Abrechnung";
        let b = a.replace("dritten", "driften").replace("acht bis", "acht bls");
        let c = "Einladung zur Eigentümerversammlung am Dienstag um neunzehn Uhr im Gemeindesaal. Tagesordnung: Wahl des Verwalters, Jahresabrechnung, \
                 Wirtschaftsplan, Sanierung des Daches, Verschiedenes. Bitte bringen Sie diese Einladung mit und geben Sie eine Vollmacht ab, falls Sie verhindert sind.";
        let (ha, hb, hc) = (simhash(a).unwrap(), simhash(&b).unwrap(), simhash(c).unwrap());
        assert!(((ha ^ hb) as u64).count_ones() <= SIMILAR_BITS, "OCR-Fehler: {}", ((ha ^ hb) as u64).count_ones());
        assert!(((ha ^ hc) as u64).count_ones() > SIMILAR_BITS * 2);
        assert_eq!(simhash("zu kurz"), None);
        assert_eq!(eur(123456), "1.234,56 €");
        assert_eq!(eur(5), "0,05 €");
    }
}

#[cfg(test)]
mod duplicate_tests {
    use super::*;

    #[test]
    fn same_text_ignores_spacing_and_case() {
        let a = "Autohaus Erhardt GmbH\nRechnung Nr. 4711 vom 27.10.2026 – Inspektion 289,00 EUR";
        let b = "AUTOHAUS ERHARDT GmbH Rechnung Nr 4711 vom 27 10 2026 Inspektion 289,00 EUR ";
        assert!(same_text(a, b));
        assert_eq!(similarity_pct(a, b), 100);
        let c = "Autohaus Erhardt GmbH\nRechnung Nr. 4712 vom 27.11.2026 – Inspektion 289,00 EUR";
        assert!(!same_text(a, c));
        assert!(similarity_pct(a, c) < 100 && similarity_pct(a, c) > 50);
        assert!(!same_text("kurz", "kurz"));
    }
}
