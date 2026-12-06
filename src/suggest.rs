//! „Zu erledigen“: Vorschläge aus den Dokumenten – ein Klick legt an, was der Brief verlangt.
//!
//! - **Vertrag erkannt**: Laufzeit/Kündigungsfrist im Text, aber noch kein Vertrag angelegt
//! - **Gehört zu Vertrag**: neuer Brief eines Anbieters, zu dem es schon einen Vertrag gibt
//! - **Kündigung bestätigt**: Vertrag als gekündigt markieren (mit Vertragsende)
//! - **Aufgabe**: bezahlen, unterschreiben, Unterlagen einreichen, antworten, Termin
//!
//! Wird bei jedem Aufruf aus den schon erkannten Angaben berechnet (kein eigener Speicher):
//! Wer ein Dokument nicht sehen darf, bekommt auch keinen Vorschlag dazu. Ausblenden merkt
//! sich der Bereich (wie bei den Hinweisen).

use crate::{
    auth::{require_space, CurrentUser, Role},
    contracts::{self, ContractRow},
    error::{bad, ApiError, ApiResult},
    extract::Extracted,
    smart::eur,
    state::{now, AppState},
};
use axum::{
    extract::{Query, State},
    Json,
};
use chrono::{Datelike, Days, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Serialize)]
pub struct Suggestion {
    pub key: String,
    /// contract | contract_link | contract_cancel | task
    pub kind: &'static str,
    pub space_id: String,
    pub document_id: String,
    pub document_title: String,
    pub title: String,
    pub detail: String,
    /// Wichtigstes Datum (Frist, Termin oder „kündbar bis“)
    pub date: Option<String>,
    /// Vorhandener Vertrag (bei „gehört zu“ und „gekündigt“)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract_id: Option<String>,
    /// Weitere Dokumente desselben Anbieters, die mit verknüpft werden
    pub more_documents: usize,
    /// Was angelegt würde (zum Anpassen vor dem Anlegen)
    pub draft: Value,
}

#[derive(sqlx::FromRow)]
struct Doc {
    id: String,
    space_id: String,
    title: String,
    correspondent_id: Option<String>,
    correspondent: Option<String>,
    doc_type: Option<String>,
    doc_date: Option<String>,
    added_at: String,
    extracted: String,
    has_contract: bool,
    has_deadline: bool,
}

fn de(d: &str) -> String {
    NaiveDate::parse_from_str(d, "%Y-%m-%d").map(|d| d.format("%d.%m.%Y").to_string()).unwrap_or_else(|_| d.to_string())
}

fn months(n: u32) -> String {
    match n {
        12 => "1 Jahr".into(),
        n if n % 12 == 0 => format!("{} Jahre", n / 12),
        1 => "1 Monat".into(),
        n => format!("{n} Monate"),
    }
}

fn unit(v: u32, u: &str) -> String {
    let (one, many) = match u {
        "days" => ("Tag", "Tage"),
        "weeks" => ("Woche", "Wochen"),
        _ => ("Monat", "Monate"),
    };
    format!("{v} {}", if v == 1 { one } else { many })
}

/// Name ohne Rechtsform, für Titel: „Telekom Deutschland GmbH“ → „Telekom Deutschland“
fn short(name: &str) -> String {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let r = R.get_or_init(|| {
        regex::Regex::new(r"(?i)[\s,-]*(?:gmbh\s*&\s*co\.?\s*kg|ggmbh|gmbh|mbh|ag|kgaa|kg|se|ohg|gbr|ug(?:\s*\(haftungsbeschränkt\))?|e\.\s?v\.|eg|ltd\.?|limited|inc\.?|llc|s\.a\.|b\.v\.)\s*$").expect("Regex")
    });
    let s = r.replace(name.trim(), "").trim().to_string();
    if s.chars().count() >= 2 { s } else { name.trim().to_string() }
}

/// Gleiche Nummer, nur anders geschrieben („MF-99812“ = „mf 99812“)
fn same_number(a: &str, b: &str) -> bool {
    let n = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let (a, b) = (n(a), n(b));
    a.len() >= 4 && a == b
}

/// Passender vorhandener Vertrag: gleiche Vertragsnummer, sonst gleicher Anbieter (genau einer)
fn find_contract<'a>(contracts: &'a [ContractRow], d: &Doc, ex: &Extracted) -> Option<&'a ContractRow> {
    let here: Vec<&ContractRow> = contracts.iter().filter(|c| c.space_id == d.space_id).collect();
    if !ex.contract_number.is_empty() {
        if let Some(c) = here.iter().find(|c| same_number(&c.contract_number, &ex.contract_number)) {
            return Some(c);
        }
    }
    let who = d.correspondent.as_deref().filter(|s| !s.is_empty())?;
    let same: Vec<&&ContractRow> = here
        .iter()
        .filter(|c| !c.provider.is_empty() && (c.provider.eq_ignore_ascii_case(who) || crate::detect::same_company(&c.provider, who)))
        .collect();
    // Mehrere Verträge beim selben Anbieter (z. B. Haftpflicht und Hausrat): nicht raten
    match same.as_slice() {
        [one] => Some(one),
        _ => None,
    }
}

/// Entwurf eines Vertrags aus den erkannten Angaben (Felder wie beim Anlegen)
fn contract_draft(d: &Doc, ex: &Extracted) -> Value {
    let provider = d.correspondent.clone().unwrap_or_default();
    let name = short(&provider);
    let category = match ex.category.as_str() {
        "" => contracts::guess_category(&format!("{provider} {} {}", d.title, d.doc_type.clone().unwrap_or_default())),
        c => contracts::CATEGORIES.iter().find(|x| **x == c).copied().unwrap_or("sonstiges"),
    };
    // „Allianz Versicherungs-AG“ → „Allianz“, damit es nicht „Allianz Versicherungs Versicherung“ heißt
    let name = if category == "versicherung" {
        let n = name.trim_end_matches(|c: char| c == '-' || c.is_whitespace());
        let cut = n.to_lowercase().find(" versicherung").map(|i| n[..i].to_string()).unwrap_or_else(|| n.to_string());
        if cut.chars().count() >= 2 { cut } else { name.clone() }
    } else {
        name
    };
    let title = if provider.is_empty() {
        d.title.clone()
    } else if category == "versicherung" && !ex.product.is_empty() {
        format!("{name} {}", ex.product)
    } else if category == "sonstiges" {
        format!("{name} Vertrag")
    } else {
        format!("{name} {}", contracts::category_label(category))
    };
    let (mut mode, mut renewal) = if let Some(r) = ex.renewal_months {
        ("renew", r)
    } else if ex.renewal_open || (ex.notice_value.is_some() && ex.term_months.is_some()) {
        // Mindestlaufzeit und Frist, aber nichts zur Verlängerung: seit 2022 danach monatlich kündbar
        ("open", 0)
    } else if ex.notice_value.is_some() {
        ("open", 0)
    } else {
        ("none", 0)
    };
    let mut interval = if ex.interval.is_empty() { "monthly" } else { ex.interval.as_str() };
    let amount = if ex.interval.is_empty() && ex.amount_label.is_empty() { 0 } else { ex.amount_cents.unwrap_or(0) };
    let mut term = ex.term_months.map(i64::from).unwrap_or(0);
    let mut notice = ex.notice_value.map(i64::from);
    let mut start = ex.start_date.clone();
    // Versicherungen: was im Brief fehlt, mit den üblichen Bedingungen füllen – sie verlängern
    // sich jedes Jahr zur Hauptfälligkeit und sind 3 Monate vorher kündbar.
    if category == "versicherung" {
        let statutory = contracts::is_statutory_health(&format!("{provider} {} {}", d.title, d.doc_type.clone().unwrap_or_default()));
        let def = contracts::insurance_defaults(statutory);
        if ex.renewal_months.is_none() && !ex.renewal_open {
            mode = def.renewal_mode;
            renewal = def.renewal_months as u32;
        }
        if term == 0 {
            term = def.term_months;
        }
        notice = notice.or(Some(def.notice_value));
        if ex.interval.is_empty() {
            interval = def.interval;
        }
        // Hauptfälligkeit „01.04.“ → Beginn = letzter 1. April (davon aus rechnet sich jedes Jahr neu)
        if start.is_none() && !ex.main_due.is_empty() && !statutory {
            let base = d.doc_date.as_deref().and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()).unwrap_or_else(|| chrono::Local::now().date_naive());
            start = last_occurrence(&ex.main_due, base).map(|x| x.format("%Y-%m-%d").to_string());
        }
    }
    json!({
        "space_id": d.space_id,
        "title": title.chars().take(120).collect::<String>(),
        "provider": provider,
        "category": category,
        "contract_number": ex.contract_number,
        "customer_number": ex.customer_number,
        "amount_cents": amount,
        "billing_interval": if amount > 0 { interval } else { "none" },
        "start_date": start,
        "initial_term_months": term,
        "renewal_mode": mode,
        "renewal_months": renewal,
        "notice_value": notice.unwrap_or(if mode == "open" { 1 } else { 0 }),
        "notice_unit": if ex.notice_unit.is_empty() { "months" } else { ex.notice_unit.as_str() },
        "cancelled_on": null,
        "ends_on": null,
        "remind_days": 14,
        "notes": format!("Angelegt aus „{}“", d.title),
        "document_ids": [d.id],
    })
}

/// Letzter Tag „MM-DD“ an oder vor `base` (für die Hauptfälligkeit)
fn last_occurrence(mmdd: &str, base: NaiveDate) -> Option<NaiveDate> {
    let (m, d) = mmdd.split_once('-')?;
    let (m, d): (u32, u32) = (m.parse().ok()?, d.parse().ok()?);
    let this = NaiveDate::from_ymd_opt(base.year(), m, d).or_else(|| NaiveDate::from_ymd_opt(base.year(), m, 28))?;
    if this <= base {
        Some(this)
    } else {
        NaiveDate::from_ymd_opt(base.year() - 1, m, d).or_else(|| NaiveDate::from_ymd_opt(base.year() - 1, m, 28))
    }
}

/// Kurzbeschreibung eines Entwurfs: Laufzeit, Verlängerung, Frist, Kosten, kündbar bis
fn describe(draft: &Value, today: NaiveDate) -> (String, Option<String>) {
    let row: ContractRow = ContractRow {
        id: String::new(),
        space_id: String::new(),
        title: String::new(),
        provider: String::new(),
        provider_address: String::new(),
        category: String::new(),
        contract_number: String::new(),
        customer_number: String::new(),
        amount_cents: draft["amount_cents"].as_i64().unwrap_or(0),
        billing_interval: draft["billing_interval"].as_str().unwrap_or("none").into(),
        start_date: draft["start_date"].as_str().map(String::from),
        initial_term_months: draft["initial_term_months"].as_i64().unwrap_or(0),
        renewal_mode: draft["renewal_mode"].as_str().unwrap_or("none").into(),
        renewal_months: draft["renewal_months"].as_i64().unwrap_or(0),
        notice_value: draft["notice_value"].as_i64().unwrap_or(0),
        notice_unit: draft["notice_unit"].as_str().unwrap_or("months").into(),
        cancelled_on: None,
        ends_on: None,
        remind_days: 14,
        notes: String::new(),
        created_at: String::new(),
        updated_at: String::new(),
    };
    let mut parts = Vec::new();
    if row.initial_term_months > 0 {
        parts.push(format!("Laufzeit {}", months(row.initial_term_months as u32)));
    }
    match row.renewal_mode.as_str() {
        "renew" => parts.push(format!("verlängert sich um {}", months(row.renewal_months as u32))),
        "open" if row.initial_term_months > 0 => parts.push("danach monatlich kündbar".into()),
        _ => {}
    }
    if row.notice_value > 0 {
        parts.push(format!("Kündigungsfrist {}", unit(row.notice_value as u32, &row.notice_unit)));
    }
    if row.amount_cents > 0 {
        let per = match row.billing_interval.as_str() {
            "yearly" => " im Jahr",
            "quarterly" => " im Quartal",
            "halfyearly" => " im Halbjahr",
            _ => " im Monat",
        };
        parts.push(format!("{}{per}", eur(row.amount_cents)));
    }
    let status = row.status(today);
    let mut date = None;
    if row.start_date.is_some() {
        if let (Some(by), Some(end)) = (status.cancel_by, status.earliest_end) {
            parts.push(format!("kündbar bis {} zum {}", by.format("%d.%m.%Y"), end.format("%d.%m.%Y")));
            date = Some(by.to_string());
        }
    }
    (parts.join(" · "), date)
}

/// Aufgabe aus einem Dokument: (Titel, Datum, Art der Frist, Erinnerung, Notiz)
fn task(d: &Doc, ex: &Extracted, today: NaiveDate) -> Option<(String, NaiveDate, &'static str, i64, String)> {
    let who = d.correspondent.as_deref().filter(|s| !s.is_empty()).map(short).unwrap_or_else(|| d.title.clone());
    let parse = |s: &Option<String>| s.as_deref().and_then(|x| NaiveDate::parse_from_str(x, "%Y-%m-%d").ok());
    let added = NaiveDate::parse_from_str(d.added_at.get(..10).unwrap_or(""), "%Y-%m-%d").ok();
    let fresh = added.is_some_and(|a| (today - a).num_days() <= 30);
    let in_window = |x: NaiveDate| x >= today && x <= today + Days::new(400);
    let mut notes = Vec::new();
    if !ex.action_hint.is_empty() {
        notes.push(format!("„{}“", ex.action_hint));
    }

    if !ex.action.is_empty() {
        // Ohne Datum: zwei Wochen nach Eingang – nur bei neuen Dokumenten
        let date = parse(&ex.action_date).or_else(|| parse(&ex.due_date)).or_else(|| fresh.then(|| added.map(|a| a + Days::new(14))).flatten());
        if let Some(date) = date.filter(|x| in_window(*x)) {
            let (title, remind) = match ex.action.as_str() {
                "appointment" => (format!("Termin: {who}"), 1),
                "sign" => (format!("Unterschreiben und zurücksenden: {who}"), 5),
                "submit" => (format!("Unterlagen einreichen: {who}"), 5),
                _ => (format!("Antworten: {who}"), 5),
            };
            return Some((title, date, "other", remind, notes.join("\n")));
        }
    }
    let due = parse(&ex.due_date).filter(|x| in_window(*x))?;
    match ex.due_kind.as_str() {
        "payment" if !ex.paid => {
            let amount = ex.amount_cents.map(|a| format!("{} ", eur(a))).unwrap_or_default();
            if !ex.iban.is_empty() {
                notes.push(format!("IBAN {}", ex.iban));
            }
            if !ex.invoice_number.is_empty() {
                notes.push(format!("Verwendungszweck: Rechnung {}", ex.invoice_number));
            }
            Some((format!("Bezahlen: {amount}an {who}"), due, "payment", 3, notes.join("\n")))
        }
        "objection" => Some((format!("Einspruch prüfen: {who}"), due, "tax", 7, notes.join("\n"))),
        "reply" => Some((format!("Frist: {who}"), due, "other", 5, notes.join("\n"))),
        _ => None,
    }
}

fn is_cancellation(d: &Doc, ex: &Extracted) -> bool {
    let t = format!("{} {}", d.doc_type.clone().unwrap_or_default(), d.title).to_lowercase();
    t.contains("kündigung") || (ex.end_date.is_some() && ex.kind != "contract")
}

pub async fn for_user(state: &AppState, user_id: &str, space: Option<&str>) -> anyhow::Result<Vec<Suggestion>> {
    let f = crate::features::load(state).await;
    if !f.suggest || !f.extract {
        return Ok(Vec::new());
    }
    let today = contracts::today();
    let docs: Vec<Doc> = sqlx::query_as(
        "SELECT d.id, d.space_id, d.title, d.correspondent_id, c.name AS correspondent, t.name AS doc_type, d.doc_date, d.added_at, d.extracted,
                EXISTS(SELECT 1 FROM contract_documents x WHERE x.document_id = d.id) AS has_contract,
                EXISTS(SELECT 1 FROM deadlines f WHERE f.document_id = d.id) AS has_deadline
         FROM documents d LEFT JOIN correspondents c ON c.id = d.correspondent_id LEFT JOIN doc_types t ON t.id = d.doc_type_id
         WHERE d.space_id IN (SELECT space_id FROM space_members WHERE user_id = ?) AND (? IS NULL OR d.space_id = ?)
           AND d.status = 'done' AND d.similar_to IS NULL AND d.extracted <> ''
           AND (d.extracted LIKE '%\"kind\":\"contract\"%' OR d.extracted LIKE '%\"end_date\"%' OR d.extracted LIKE '%\"due_date\"%' OR d.extracted LIKE '%\"action\"%')
         ORDER BY COALESCE(d.doc_date, substr(d.added_at, 1, 10)) DESC, d.added_at DESC LIMIT 3000",
    )
    .bind(user_id)
    .bind(space)
    .bind(space)
    .fetch_all(&state.db)
    .await?;
    if docs.is_empty() {
        return Ok(Vec::new());
    }
    let contracts = contracts::load_for_user(state, user_id, space).await?;
    let dismissed: HashSet<String> = sqlx::query_scalar("SELECT key FROM notices_dismissed WHERE space_id IN (SELECT space_id FROM space_members WHERE user_id = ?)")
        .bind(user_id)
        .fetch_all(&state.db)
        .await?
        .into_iter()
        .collect();

    let mut out = Vec::new();
    // Neuer Vertrag: pro Bereich und Anbieter nur ein Vorschlag (das neueste Dokument)
    let mut new_contract: HashMap<(String, String), usize> = HashMap::new();
    for d in &docs {
        let Ok(ex) = serde_json::from_str::<Extracted>(&d.extracted) else { continue };
        let base = |key: String, kind: &'static str, title: String, detail: String, date: Option<String>, contract_id: Option<String>, draft: Value| Suggestion {
            key,
            kind,
            space_id: d.space_id.clone(),
            document_id: d.id.clone(),
            document_title: d.title.clone(),
            title,
            detail,
            date,
            contract_id,
            more_documents: 0,
            draft,
        };

        if !d.has_contract && !dismissed.contains(&format!("contract:{}", d.id)) {
            let key = format!("contract:{}", d.id);
            if is_cancellation(d, &ex) {
                if let Some(c) = find_contract(&contracts, d, &ex).filter(|c| c.cancelled_on.is_none()) {
                    let end = ex.end_date.clone().or_else(|| c.status(today).earliest_end.map(|e| e.to_string()));
                    let detail = match &end {
                        Some(e) => format!("Vertrag „{}“ als gekündigt markieren – endet am {}.", c.title, de(e)),
                        None => format!("Vertrag „{}“ als gekündigt markieren.", c.title),
                    };
                    let draft = json!({"cancelled_on": d.doc_date.clone().unwrap_or_else(|| today.to_string()), "ends_on": end});
                    out.push(base(key, "contract_cancel", format!("{}: Kündigung bestätigt", short(&c.provider)), detail, end, Some(c.id.clone()), draft));
                }
            } else if ex.kind == "contract" {
                if let Some(c) = find_contract(&contracts, d, &ex) {
                    out.push(base(
                        key,
                        "contract_link",
                        format!("Gehört zum Vertrag „{}“?", c.title),
                        format!("„{}“ beim Vertrag ablegen – dann findest du alles an einer Stelle.", d.title),
                        d.doc_date.clone(),
                        Some(c.id.clone()),
                        json!({}),
                    ));
                } else {
                    let group = (d.space_id.clone(), d.correspondent_id.clone().unwrap_or_else(|| d.id.clone()));
                    if let Some(&i) = new_contract.get(&group) {
                        let s: &mut Suggestion = &mut out[i];
                        s.more_documents += 1;
                        if let Some(ids) = s.draft["document_ids"].as_array_mut() {
                            if ids.len() < 50 {
                                ids.push(json!(d.id));
                            }
                        }
                    } else {
                        let draft = contract_draft(d, &ex);
                        let (detail, date) = describe(&draft, today);
                        let who = d.correspondent.as_deref().map(short).unwrap_or_else(|| d.title.clone());
                        new_contract.insert(group, out.len());
                        out.push(base(key, "contract", format!("Vertrag erkannt: {who}"), detail, date, None, draft));
                    }
                }
            }
        }

        if !d.has_deadline && !dismissed.contains(&format!("task:{}", d.id)) {
            if let Some((title, date, kind, remind, notes)) = task(d, &ex, today) {
                let detail = if ex.action_hint.is_empty() { notes.replace('\n', " · ") } else { ex.action_hint.clone() };
                let draft = json!({
                    "space_id": d.space_id,
                    "title": title.chars().take(160).collect::<String>(),
                    "kind": kind,
                    "due_date": date.to_string(),
                    "remind_days": remind,
                    "document_id": d.id,
                    "notes": notes,
                });
                out.push(base(format!("task:{}", d.id), "task", title, detail, Some(date.to_string()), None, draft));
            }
        }
    }
    // Aufgaben nach Datum, dann Verträge (Kündigung, Zuordnung, neu)
    let rank = |k: &str| match k {
        "task" => 0,
        "contract_cancel" => 1,
        "contract" => 2,
        _ => 3,
    };
    out.sort_by(|a, b| rank(a.kind).cmp(&rank(b.kind)).then_with(|| a.date.clone().unwrap_or_default().cmp(&b.date.clone().unwrap_or_default())));
    Ok(out)
}

#[derive(Deserialize)]
pub struct ListQuery {
    space: Option<String>,
}

pub async fn list(State(state): State<AppState>, user: CurrentUser, Query(q): Query<ListQuery>) -> ApiResult<Json<Value>> {
    if let Some(s) = &q.space {
        require_space(&state, &user, s, Role::Viewer).await?;
    }
    Ok(Json(json!({"suggestions": for_user(&state, &user.id, q.space.as_deref()).await?})))
}

#[derive(Deserialize)]
pub struct AcceptBody {
    key: String,
    space_id: String,
}

/// Vorschlag übernehmen: Vertrag anlegen, Dokument verknüpfen, Kündigung eintragen oder Aufgabe anlegen.
/// Der Vorschlag wird frisch berechnet – angelegt wird nur, was der Nutzer gerade sehen darf.
pub async fn accept(State(state): State<AppState>, user: CurrentUser, Json(b): Json<AcceptBody>) -> ApiResult<Json<Value>> {
    require_space(&state, &user, &b.space_id, Role::Editor).await?;
    let all = for_user(&state, &user.id, Some(&b.space_id)).await.map_err(ApiError::Internal)?;
    let s = all.into_iter().find(|s| s.key == b.key).ok_or_else(|| bad("Der Vorschlag ist nicht mehr aktuell – bitte neu laden."))?;
    let space = s.space_id.clone();
    match s.kind {
        "contract" => {
            let body = serde_json::from_value(s.draft.clone()).map_err(|e| bad(format!("Entwurf: {e}")))?;
            let Json(r) = contracts::create(State(state.clone()), user, Json(body)).await?;
            Ok(Json(json!({"contract_id": r["id"]})))
        }
        "contract_link" | "contract_cancel" => {
            let cid = s.contract_id.clone().ok_or(ApiError::NotFound)?;
            // Vertrag und Dokument müssen im selben Bereich liegen
            let ok: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM contracts WHERE id = ? AND space_id = ?)").bind(&cid).bind(&space).fetch_one(&state.db).await?;
            if !ok {
                return Err(ApiError::NotFound);
            }
            sqlx::query("INSERT OR IGNORE INTO contract_documents (contract_id, document_id) SELECT ?, id FROM documents WHERE id = ? AND space_id = ?")
                .bind(&cid)
                .bind(&s.document_id)
                .bind(&space)
                .execute(&state.db)
                .await?;
            if s.kind == "contract_cancel" {
                sqlx::query("UPDATE contracts SET cancelled_on = COALESCE(cancelled_on, ?), ends_on = COALESCE(?, ends_on), updated_at = ? WHERE id = ?")
                    .bind(s.draft["cancelled_on"].as_str())
                    .bind(s.draft["ends_on"].as_str())
                    .bind(now())
                    .bind(&cid)
                    .execute(&state.db)
                    .await?;
            }
            crate::audit::log(&state.db, Some(&user.id), Some(&space), "contract.update", &cid, &s.title).await;
            Ok(Json(json!({"contract_id": cid})))
        }
        _ => {
            let body = serde_json::from_value(s.draft.clone()).map_err(|e| bad(format!("Entwurf: {e}")))?;
            let Json(r) = crate::deadlines::create(State(state.clone()), user, Json(body)).await?;
            Ok(Json(json!({"deadline_id": r["id"]})))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(corr: Option<&str>, ex: &Extracted) -> Doc {
        Doc {
            id: "d1".into(),
            space_id: "s".into(),
            title: "Scan 2026-12-01".into(),
            correspondent_id: corr.map(|_| "c1".into()),
            correspondent: corr.map(String::from),
            doc_type: None,
            doc_date: Some("2026-12-01".into()),
            added_at: "2026-12-02T10:00:00Z".into(),
            extracted: serde_json::to_string(ex).unwrap(),
            has_contract: false,
            has_deadline: false,
        }
    }

    #[test]
    fn contract_from_letter() {
        let ex = crate::extract::extract(
            "Telekom Deutschland GmbH\nIhr Mobilfunkvertrag\nVertragsnummer: MF-99812\nVertragsbeginn: 01.04.2025\nMindestlaufzeit 24 Monate. Der Vertrag verlängert sich danach um jeweils 12 Monate, wenn er nicht mit einer Frist von drei Monaten gekündigt wird.\nMonatlicher Grundpreis\nMonatsbeitrag 29,99 €",
            Some("2025-03-20"),
        );
        let d = doc(Some("Telekom"), &ex);
        let draft = contract_draft(&d, &ex);
        assert_eq!(draft["title"], "Telekom Mobilfunk");
        assert_eq!(draft["renewal_mode"], "renew");
        assert_eq!(draft["billing_interval"], "monthly");
        let (detail, date) = describe(&draft, NaiveDate::from_ymd_opt(2026, 12, 5).unwrap());
        assert!(detail.contains("Laufzeit 2 Jahre") && detail.contains("Kündigungsfrist 3 Monate") && detail.contains("29,99 € im Monat"), "{detail}");
        // Ende der Mindestlaufzeit 31.03.2027 → kündigen bis 31.12.2026
        assert_eq!(date.as_deref(), Some("2026-12-31"), "{detail}");
    }

    #[test]
    fn tasks() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 5).unwrap();
        let ex = crate::extract::extract("Rechnung Nr. 4711\nGesamtbetrag 49,90 €\nZahlbar bis zum 20.12.2026 auf IBAN DE89 3704 0044 0532 0130 00", Some("2026-12-01"));
        let (title, date, kind, ..) = task(&doc(Some("Stadtwerke"), &ex), &ex, today).unwrap();
        assert_eq!((title.as_str(), date.to_string().as_str(), kind), ("Bezahlen: 49,90 € an Stadtwerke", "2026-12-20", "payment"));
        // Lastschrift: nichts zu tun
        let ex = crate::extract::extract("Rechnung Nr. 4711\nGesamtbetrag 49,90 €\nFällig am 20.12.2026. Der Betrag wird von Ihrem Konto abgebucht.", Some("2026-12-01"));
        assert!(task(&doc(None, &ex), &ex, today).is_none());
        // Schon vorbei: nichts zu tun
        let ex = crate::extract::extract("Rechnung\nGesamtbetrag 10,00 €\nZahlbar bis zum 01.12.2026", Some("2026-11-20"));
        assert!(task(&doc(None, &ex), &ex, today).is_none());
        let ex = crate::extract::extract("Bitte unterschreiben Sie den Vertrag und senden ihn bis zum 15.01.2027 an uns zurück.", Some("2026-12-01"));
        let (title, date, ..) = task(&doc(Some("Bank"), &ex), &ex, today).unwrap();
        assert_eq!((title.as_str(), date.to_string().as_str()), ("Unterschreiben und zurücksenden: Bank", "2027-01-15"));
    }

    #[test]
    fn numbers() {
        assert!(same_number("MF-99812", "mf 99812"));
        assert!(!same_number("12", "12"));
        assert_eq!(short("Telekom Deutschland GmbH"), "Telekom Deutschland");
        assert_eq!(short("Praxis Dr. med. Beispiel GmbH & Co. KG"), "Praxis Dr. med. Beispiel");
        assert_eq!(short("Muster e. V."), "Muster");
        assert_eq!(short("AG"), "AG");
    }
}
