//! Verträge: Laufzeiten, Kündigungsfristen, Kosten und Kündigungsschreiben.

use crate::{
    auth::{require_space, CurrentUser, Role},
    error::{bad, ApiError, ApiResult},
    state::{new_id, now, AppState},
};
use axum::{
    extract::{Path, Query, State},
    Json,
};
use chrono::{Days, Months, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const CATEGORIES: &[&str] = &[
    "strom-gas", "internet-telefon", "mobilfunk", "versicherung", "streaming", "software", "fitness", "miete", "kredit", "auto", "zeitung", "verein", "sonstiges",
];

/// Anzeigename einer Kategorie (wie in der Oberfläche)
pub fn category_label(c: &str) -> &'static str {
    match c {
        "strom-gas" => "Strom & Gas",
        "internet-telefon" => "Internet",
        "mobilfunk" => "Mobilfunk",
        "versicherung" => "Versicherung",
        "streaming" => "Streaming",
        "software" => "Software",
        "fitness" => "Fitness",
        "miete" => "Miete",
        "kredit" => "Kredit",
        "auto" => "Auto",
        "zeitung" => "Abo",
        "verein" => "Mitgliedschaft",
        _ => "Vertrag",
    }
}

/// Kommt eines der Wörter als ganzes Wort bzw. Wortanfang vor? „sim“ nicht in „simon“,
/// „gas“ nicht in „gasse“ – lange Wörter (ab 5 Zeichen) dürfen weitergehen („versicherungs…“).
fn hits(t: &str, words: &[&str]) -> usize {
    words
        .iter()
        .filter(|w| {
            t.match_indices(*w).any(|(i, _)| {
                let before = t[..i].chars().last().is_none_or(|c| !c.is_alphanumeric());
                let after = t[i + w.len()..].chars().next();
                before && (w.len() >= 5 || after.is_none_or(|c| !c.is_alphanumeric()))
            })
        })
        .count()
}

/// Versicherer (Namen) – ein Treffer reicht schon fast
const INSURERS: &[&str] = &[
    "allianz", "huk", "huk-coburg", "huk24", "ergo", "axa", "generali", "debeka", "devk", "signal iduna", "r+v", "lvm", "vhv", "gothaer",
    "provinzial", "württembergische", "wuerttembergische", "zurich", "helvetia", "barmenia", "continentale", "nürnberger", "nuernberger",
    "alte leipziger", "arag", "roland rechtsschutz", "hansemerkur", "hanse merkur", "concordia", "wgv", "cosmosdirekt", "cosmos direkt",
    "hannoversche", "europa versicherung", "da direkt", "verti", "interrisk", "baloise", "basler", "sv sparkassenversicherung", "versicherungskammer",
    "die bayerische", "mecklenburgische", "vgh", "ideal versicherung", "swiss life", "canada life", "volkswohl bund",
    "neodigital", "getsafe", "wefox", "check24 versicherung", "adcuri", "itzehoer", "ammerländer", "uelzener", "petprotect",
];
/// Typische Begriffe aus Versicherungsunterlagen
const INSURANCE_TERMS: &[&str] = &[
    "versicherung", "versicherungsschein", "versicherungsnummer", "versicherungsnehmer", "versicherungsbeginn", "versicherungsjahr",
    "versicherungsperiode", "versicherungssumme", "versicherungsbedingungen", "police", "beitragsrechnung", "hauptfälligkeit", "hauptfaelligkeit",
    "deckungssumme", "selbstbeteiligung", "schadenfreiheitsklasse", "sf-klasse", "haftpflicht", "hausrat", "rechtsschutz", "wohngebäude",
    "berufsunfähigkeit", "unfallversicherung", "zahnzusatz", "teilkasko", "vollkasko", "risikolebens", "nachtrag zum versicherungsschein", "vvg",
];
/// Gesetzliche Krankenkassen: kein Jahresvertrag, sondern monatlich mit 2 Monaten Frist kündbar
const STATUTORY: &[&str] = &[
    "aok", "barmer", "techniker krankenkasse", "tk", "dak", "dak-gesundheit", "ikk", "bkk", "kkh", "hkk", "knappschaft", "gesetzliche krankenversicherung", "krankenkasse",
];

/// Welche Versicherung? „Privathaftpflicht“, „Hausratversicherung“ … (für den Titel)
pub fn insurance_product(text: &str) -> Option<&'static str> {
    const P: &[(&str, &str)] = &[
        ("tierhalterhaftpflicht", "Tierhalterhaftpflicht"), ("hundehaftpflicht", "Hundehaftpflicht"), ("privathaftpflicht", "Privathaftpflicht"),
        ("kfz", "Kfz-Versicherung"), ("autoversicherung", "Kfz-Versicherung"), ("teilkasko", "Kfz-Versicherung"), ("vollkasko", "Kfz-Versicherung"),
        ("hausrat", "Hausratversicherung"), ("wohngebäude", "Wohngebäudeversicherung"), ("rechtsschutz", "Rechtsschutzversicherung"),
        ("berufsunfähigkeit", "Berufsunfähigkeitsversicherung"), ("unfallversicherung", "Unfallversicherung"), ("risikolebens", "Risikolebensversicherung"),
        ("lebensversicherung", "Lebensversicherung"), ("rentenversicherung", "Rentenversicherung"), ("zahnzusatz", "Zahnzusatzversicherung"),
        ("krankenzusatz", "Krankenzusatzversicherung"), ("reiseversicherung", "Reiseversicherung"), ("auslandsreise", "Auslandsreiseversicherung"),
        ("handyversicherung", "Handyversicherung"), ("haftpflicht", "Haftpflichtversicherung"), ("krankenversicherung", "Krankenversicherung"),
    ];
    let t = format!(" {} ", text.to_lowercase());
    P.iter().find(|(w, _)| hits(&t, &[*w]) > 0 || t.contains(w)).map(|(_, l)| *l)
}

/// Wie sicher ist es eine Versicherung? 0 = gar nicht. Name des Versicherers zählt doppelt.
pub fn insurance_score(text: &str) -> usize {
    let t = format!(" {} ", text.to_lowercase());
    hits(&t, INSURERS) * 2 + hits(&t, INSURANCE_TERMS)
}

/// Gesetzliche Krankenkasse (läuft unbefristet, nicht jährlich)?
pub fn is_statutory_health(text: &str) -> bool {
    let t = format!(" {} ", text.to_lowercase());
    hits(&t, STATUTORY) > 0 && hits(&t, &["private krankenversicherung", "zusatzversicherung", "zahnzusatz"]) == 0
}

/// Kategorie aus Anbieter, Titel und Dokumentart raten („Allianz Versicherungs-AG“ → versicherung).
/// Zählt Treffer je Kategorie und nimmt die mit den meisten – so wird eine Handyrechnung, in
/// der nebenbei „Handyversicherung“ steht, nicht zur Versicherung.
pub fn guess_category(text: &str) -> &'static str {
    const WORDS: &[(&str, &[&str])] = &[
        ("mobilfunk", &["mobilfunk", "handy", "sim", "o2", "congstar", "1&1 mobil", "aldi talk", "fraenk", "tarif", "datenvolumen"]),
        ("internet-telefon", &["internet", "dsl", "glasfaser", "festnetz", "kabel", "telekom", "vodafone", "1&1", "o2 my home", "pyur", "netcologne", "m-net"]),
        ("strom-gas", &["strom", "gas", "energie", "stadtwerke", "e.on", "eon", "vattenfall", "enbw", "yello", "tibber", "eprimo", "lichtblick", "rwe", "fernwärme", "wärme", "kwh"]),
        ("streaming", &["netflix", "spotify", "disney", "dazn", "sky", "prime video", "apple tv", "youtube premium", "rtl+", "joyn", "waipu"]),
        ("software", &["software", "lizenz", "microsoft 365", "office 365", "adobe", "cloud", "hosting", "domain", "hetzner", "ionos", "strato"]),
        ("fitness", &["fitness", "studio", "mcfit", "fitx", "urban sports", "clever fit", "gym"]),
        ("miete", &["miete", "mietvertrag", "vermieter", "hausverwaltung", "wohnungsbau", "wohnungsgenossenschaft"]),
        ("kredit", &["kredit", "darlehen", "finanzierung", "ratenkauf"]),
        ("auto", &["kfz", "leasing", "auto", "fahrzeug", "adac", "werkstatt"]),
        ("zeitung", &["zeitung", "zeitschrift", "abo", "magazin", "spiegel", "zeit verlag"]),
        ("verein", &["verein", "mitglied", "e.v.", "e. v.", "gewerkschaft", "club"]),
    ];
    let t = format!(" {} ", text.to_lowercase());
    let ins = insurance_score(text) + hits(&t, STATUTORY);
    let mut best = ("sonstiges", 0usize);
    for (cat, words) in WORDS {
        let n = hits(&t, words);
        if n > best.1 {
            best = (cat, n);
        }
    }
    // Versicherung gewinnt bei Gleichstand (Kfz-Versicherung ist eine Versicherung, kein Auto-Vertrag)
    if ins > 0 && ins >= best.1 {
        "versicherung"
    } else {
        best.0
    }
}

/// Übliche Bedingungen einer Versicherung, wenn der Brief selbst nichts dazu sagt:
/// verlängert sich jedes Jahr, Kündigung 3 Monate vor Ablauf (§ 11 VVG), Beitrag jährlich.
/// Gesetzliche Krankenkasse: unbefristet, 2 Monate zum Monatsende.
pub struct InsuranceDefaults {
    pub renewal_mode: &'static str,
    pub renewal_months: i64,
    pub term_months: i64,
    pub notice_value: i64,
    pub interval: &'static str,
}

pub fn insurance_defaults(statutory: bool) -> InsuranceDefaults {
    if statutory {
        InsuranceDefaults { renewal_mode: "open", renewal_months: 0, term_months: 0, notice_value: 2, interval: "monthly" }
    } else {
        InsuranceDefaults { renewal_mode: "renew", renewal_months: 12, term_months: 12, notice_value: 3, interval: "yearly" }
    }
}

/// Bestehende Verträge ohne Kategorie einmalig neu einordnen (Versicherungen erkennen).
pub async fn recategorize_once(state: &AppState) {
    let done: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM settings WHERE key = 'contracts_recat_v1')").fetch_one(&state.db).await.unwrap_or(true);
    if done {
        return;
    }
    let rows: Vec<(String, String, String, String)> =
        sqlx::query_as("SELECT id, title, provider, notes FROM contracts WHERE category = 'sonstiges'").fetch_all(&state.db).await.unwrap_or_default();
    for (id, title, provider, notes) in rows {
        let cat = guess_category(&format!("{provider} {title} {notes}"));
        if cat != "sonstiges" {
            let _ = sqlx::query("UPDATE contracts SET category = ? WHERE id = ?").bind(cat).bind(&id).execute(&state.db).await;
        }
    }
    let _ = sqlx::query("INSERT OR IGNORE INTO settings (key, value) VALUES ('contracts_recat_v1', '1')").execute(&state.db).await;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Days,
    Weeks,
    Months,
}

impl Unit {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "days" => Some(Unit::Days),
            "weeks" => Some(Unit::Weeks),
            "months" => Some(Unit::Months),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Terms {
    pub start: Option<NaiveDate>,
    pub initial_months: u32,
    pub mode: String,
    pub renewal_months: u32,
    pub notice_value: u32,
    pub notice_unit: Unit,
    pub cancelled_on: Option<NaiveDate>,
    pub ends_on: Option<NaiveDate>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Status {
    /// active | cancelled | ended | unknown
    pub state: &'static str,
    /// Spätester Tag, an dem die Kündigung beim Anbieter sein muss.
    pub cancel_by: Option<NaiveDate>,
    /// Frühestes Vertragsende bei Kündigung bis `cancel_by`.
    pub earliest_end: Option<NaiveDate>,
    /// Nach der Mindestlaufzeit jederzeit mit Frist kündbar.
    pub anytime: bool,
}

fn minus_notice(d: NaiveDate, v: u32, u: Unit) -> NaiveDate {
    match u {
        Unit::Days => d.checked_sub_days(Days::new(v as u64)),
        Unit::Weeks => d.checked_sub_days(Days::new(v as u64 * 7)),
        Unit::Months => d.checked_sub_months(Months::new(v)),
    }
    .unwrap_or(d)
}

fn plus_notice(d: NaiveDate, v: u32, u: Unit) -> NaiveDate {
    match u {
        Unit::Days => d.checked_add_days(Days::new(v as u64)),
        Unit::Weeks => d.checked_add_days(Days::new(v as u64 * 7)),
        Unit::Months => d.checked_add_months(Months::new(v)),
    }
    .unwrap_or(d)
}

/// Berechnet Kündigungsfrist und frühestes Ende zum Stichtag `today`.
///
/// Vereinfachung: Die Laufzeit endet am Vortag des Jahrestags; Kündigungsfristen werden
/// rückwärts vom Laufzeitende gerechnet. Angaben ohne Gewähr – der Vertrag selbst gilt.
pub fn compute(t: &Terms, today: NaiveDate) -> Status {
    let unknown = Status { state: "unknown", cancel_by: None, earliest_end: None, anytime: false };
    if let Some(cancelled) = t.cancelled_on {
        let end = t.ends_on.or_else(|| {
            let mut t2 = t.clone();
            t2.cancelled_on = None;
            compute(&t2, cancelled).earliest_end
        });
        let state = if end.is_some_and(|e| e < today) { "ended" } else { "cancelled" };
        return Status { state, cancel_by: None, earliest_end: end, anytime: false };
    }
    if t.mode == "none" {
        let end = t.ends_on.or_else(|| t.start.and_then(|s| s.checked_add_months(Months::new(t.initial_months))).map(|e| e.pred_opt().unwrap_or(e)));
        return match end {
            Some(e) => Status { state: if e < today { "ended" } else { "active" }, cancel_by: None, earliest_end: Some(e), anytime: false },
            None => unknown,
        };
    }
    let Some(start) = t.start else { return unknown };
    // Ende der Mindestlaufzeit (letzter Vertragstag)
    let first_period = if t.initial_months > 0 { t.initial_months } else if t.mode == "renew" { t.renewal_months.max(1) } else { 0 };
    let mut period_end = start.checked_add_months(Months::new(first_period)).unwrap_or(start);
    match t.mode.as_str() {
        "renew" => {
            let step = Months::new(t.renewal_months.max(1));
            // Erste Laufzeit, deren Kündigungsfrist noch nicht verstrichen ist
            let mut guard = 0;
            while minus_notice(period_end, t.notice_value, t.notice_unit).pred_opt().unwrap_or(period_end) < today && guard < 1200 {
                period_end = period_end.checked_add_months(step).unwrap_or(period_end);
                guard += 1;
            }
            let last_day = period_end.pred_opt().unwrap_or(period_end);
            let cancel_by = minus_notice(period_end, t.notice_value, t.notice_unit).pred_opt().unwrap_or(period_end);
            Status { state: "active", cancel_by: Some(cancel_by), earliest_end: Some(last_day), anytime: false }
        }
        _ => {
            // open: bis zum Ende der Mindestlaufzeit gebunden, danach jederzeit mit Frist
            let cancel_for_min = minus_notice(period_end, t.notice_value, t.notice_unit).pred_opt().unwrap_or(period_end);
            if first_period > 0 && cancel_for_min >= today {
                Status { state: "active", cancel_by: Some(cancel_for_min), earliest_end: Some(period_end.pred_opt().unwrap_or(period_end)), anytime: false }
            } else {
                Status { state: "active", cancel_by: Some(today), earliest_end: Some(plus_notice(today, t.notice_value, t.notice_unit)), anytime: true }
            }
        }
    }
}

pub fn monthly_cents(amount: i64, interval: &str) -> i64 {
    match interval {
        "monthly" => amount,
        "quarterly" => (amount as f64 / 3.0).round() as i64,
        "halfyearly" => (amount as f64 / 6.0).round() as i64,
        "yearly" => (amount as f64 / 12.0).round() as i64,
        _ => 0,
    }
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ContractRow {
    pub id: String,
    pub space_id: String,
    pub title: String,
    pub provider: String,
    pub provider_address: String,
    pub category: String,
    pub contract_number: String,
    pub customer_number: String,
    pub amount_cents: i64,
    pub billing_interval: String,
    pub start_date: Option<String>,
    pub initial_term_months: i64,
    pub renewal_mode: String,
    pub renewal_months: i64,
    pub notice_value: i64,
    pub notice_unit: String,
    pub cancelled_on: Option<String>,
    pub ends_on: Option<String>,
    pub remind_days: i64,
    pub notes: String,
    pub created_at: String,
    pub updated_at: String,
}

fn date(s: &Option<String>) -> Option<NaiveDate> {
    s.as_deref().and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
}

impl ContractRow {
    pub fn terms(&self) -> Terms {
        Terms {
            start: date(&self.start_date),
            initial_months: self.initial_term_months.clamp(0, 600) as u32,
            mode: self.renewal_mode.clone(),
            renewal_months: self.renewal_months.clamp(0, 600) as u32,
            notice_value: self.notice_value.clamp(0, 1000) as u32,
            notice_unit: Unit::parse(&self.notice_unit).unwrap_or(Unit::Months),
            cancelled_on: date(&self.cancelled_on),
            ends_on: date(&self.ends_on),
        }
    }
    pub fn status(&self, today: NaiveDate) -> Status {
        compute(&self.terms(), today)
    }
}

pub fn today() -> NaiveDate {
    chrono::Local::now().date_naive()
}

pub fn with_status(c: ContractRow, today: NaiveDate) -> Value {
    let status = c.status(today);
    let monthly = if matches!(status.state, "ended") { 0 } else { monthly_cents(c.amount_cents, &c.billing_interval) };
    let mut v = serde_json::to_value(&c).unwrap_or_default();
    v["status"] = serde_json::to_value(&status).unwrap_or_default();
    v["monthly_cents"] = json!(monthly);
    v
}

pub const COLS: &str = "id, space_id, title, provider, provider_address, category, contract_number, customer_number, amount_cents, billing_interval, start_date, initial_term_months, renewal_mode, renewal_months, notice_value, notice_unit, cancelled_on, ends_on, remind_days, notes, created_at, updated_at";

/// Alle Verträge in Bereichen des Nutzers (optional nur einer).
pub async fn load_for_user(state: &AppState, user_id: &str, space: Option<&str>) -> ApiResult<Vec<ContractRow>> {
    let rows = sqlx::query_as(&format!(
        "SELECT {COLS} FROM contracts WHERE space_id IN (SELECT space_id FROM space_members WHERE user_id = ?) AND (? IS NULL OR space_id = ?) ORDER BY title COLLATE NOCASE"
    ))
    .bind(user_id)
    .bind(space)
    .bind(space)
    .fetch_all(&state.db)
    .await?;
    Ok(rows)
}

#[derive(Deserialize)]
pub struct ListQuery {
    space: Option<String>,
}

pub async fn list(State(state): State<AppState>, user: CurrentUser, Query(q): Query<ListQuery>) -> ApiResult<Json<Vec<Value>>> {
    let today = today();
    let rows = load_for_user(&state, &user.id, q.space.as_deref()).await?;
    Ok(Json(rows.into_iter().map(|c| with_status(c, today)).collect()))
}

async fn load(state: &AppState, user: &CurrentUser, id: &str, min: Role) -> ApiResult<(ContractRow, Role)> {
    let c: ContractRow = sqlx::query_as(&format!("SELECT {COLS} FROM contracts WHERE id = ?")).bind(id).fetch_optional(&state.db).await?.ok_or(ApiError::NotFound)?;
    let role = require_space(state, user, &c.space_id, min).await?;
    Ok((c, role))
}

pub async fn get(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let (c, role) = load(&state, &user, &id, Role::Viewer).await?;
    let docs: Vec<(String, String, Option<String>, bool)> = sqlx::query_as(
        "SELECT d.id, d.title, d.doc_date, d.has_thumb FROM documents d JOIN contract_documents x ON x.document_id = d.id WHERE x.contract_id = ? AND d.space_id <> 'trash' ORDER BY COALESCE(d.doc_date, d.added_at) DESC",
    )
    .bind(&id)
    .fetch_all(&state.db)
    .await?;
    let mut v = with_status(c, today());
    v["role"] = json!(role);
    v["documents"] = json!(docs.into_iter().map(|(id, title, date, thumb)| json!({"id": id, "title": title, "doc_date": date, "has_thumb": thumb})).collect::<Vec<_>>());
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct Body {
    space_id: String,
    title: String,
    #[serde(default)]
    provider: String,
    #[serde(default)]
    provider_address: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    contract_number: String,
    #[serde(default)]
    customer_number: String,
    #[serde(default)]
    amount_cents: i64,
    billing_interval: String,
    start_date: Option<String>,
    #[serde(default)]
    initial_term_months: i64,
    renewal_mode: String,
    #[serde(default)]
    renewal_months: i64,
    #[serde(default)]
    notice_value: i64,
    notice_unit: String,
    cancelled_on: Option<String>,
    ends_on: Option<String>,
    #[serde(default = "default_remind")]
    remind_days: i64,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    document_ids: Vec<String>,
}

fn default_remind() -> i64 {
    14
}

fn opt_date(d: Option<String>, what: &str) -> ApiResult<Option<String>> {
    match d.filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) if crate::documents::valid_date(&s) => Ok(Some(s)),
        Some(_) => Err(bad(format!("Ungültiges Datum: {what}"))),
    }
}

fn validate(b: &mut Body) -> ApiResult<()> {
    b.title = b.title.trim().to_string();
    if b.title.is_empty() || b.title.chars().count() > 120 {
        return Err(bad("Bezeichnung: 1–120 Zeichen"));
    }
    if [&b.provider, &b.contract_number, &b.customer_number].iter().any(|s| s.len() > 200) || b.provider_address.len() > 500 || b.notes.len() > 20_000 {
        return Err(bad("Eingabe zu lang"));
    }
    if !CATEGORIES.contains(&b.category.as_str()) {
        b.category = "sonstiges".into();
    }
    if !["monthly", "quarterly", "halfyearly", "yearly", "once", "none"].contains(&b.billing_interval.as_str()) {
        return Err(bad("Unbekanntes Zahlungsintervall"));
    }
    if !["none", "renew", "open"].contains(&b.renewal_mode.as_str()) {
        return Err(bad("Unbekannte Verlängerungsart"));
    }
    if Unit::parse(&b.notice_unit).is_none() {
        return Err(bad("Unbekannte Einheit der Kündigungsfrist"));
    }
    if !(0..=100_000_000).contains(&b.amount_cents) {
        return Err(bad("Der Betrag muss zwischen 0 und 1.000.000 € liegen."));
    }
    if !(0..=600).contains(&b.initial_term_months) || !(0..=600).contains(&b.renewal_months) {
        return Err(bad("Laufzeit und Verlängerung dürfen höchstens 600 Monate (50 Jahre) betragen."));
    }
    if !(0..=1000).contains(&b.notice_value) {
        return Err(bad("Die Kündigungsfrist darf höchstens 1000 betragen."));
    }
    if !(0..=365).contains(&b.remind_days) {
        return Err(bad("Die Erinnerung geht höchstens 365 Tage vorher."));
    }
    Ok(())
}

async fn save_links(state: &AppState, id: &str, space: &str, docs: &[String]) -> ApiResult<()> {
    sqlx::query("DELETE FROM contract_documents WHERE contract_id = ?").bind(id).execute(&state.db).await?;
    for d in docs {
        // Nur Dokumente aus demselben Bereich
        sqlx::query("INSERT OR IGNORE INTO contract_documents (contract_id, document_id) SELECT ?, id FROM documents WHERE id = ? AND space_id = ?")
            .bind(id)
            .bind(d)
            .bind(space)
            .execute(&state.db)
            .await?;
    }
    Ok(())
}

pub async fn create(State(state): State<AppState>, user: CurrentUser, Json(b): Json<Body>) -> ApiResult<Json<Value>> {
    require_space(&state, &user, &b.space_id, Role::Editor).await?;
    let id = insert(&state, b, Some(&user.id)).await?;
    Ok(Json(json!({"id": id})))
}

/// Vertrag speichern (Rechte prüft der Aufrufer). `user` = None: automatisch angelegt.
pub async fn insert(state: &AppState, mut b: Body, user: Option<&str>) -> ApiResult<String> {
    validate(&mut b)?;
    // Übersicht und Vorschläge vergleichen immer alle Verträge
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM contracts WHERE space_id = ?").bind(&b.space_id).fetch_one(&state.db).await?;
    if count >= 10_000 {
        return Err(bad("In diesem Bereich gibt es schon 10.000 Verträge – lösche zuerst alte."));
    }
    let id = new_id();
    sqlx::query(
        "INSERT INTO contracts (id, space_id, title, provider, provider_address, category, contract_number, customer_number, amount_cents, billing_interval, start_date, initial_term_months, renewal_mode, renewal_months, notice_value, notice_unit, cancelled_on, ends_on, remind_days, notes, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&b.space_id)
    .bind(&b.title)
    .bind(b.provider.trim())
    .bind(b.provider_address.trim())
    .bind(&b.category)
    .bind(b.contract_number.trim())
    .bind(b.customer_number.trim())
    .bind(b.amount_cents)
    .bind(&b.billing_interval)
    .bind(opt_date(b.start_date.clone(), "Beginn")?)
    .bind(b.initial_term_months)
    .bind(&b.renewal_mode)
    .bind(b.renewal_months)
    .bind(b.notice_value)
    .bind(&b.notice_unit)
    .bind(opt_date(b.cancelled_on.clone(), "gekündigt am")?)
    .bind(opt_date(b.ends_on.clone(), "endet am")?)
    .bind(b.remind_days)
    .bind(&b.notes)
    .bind(now())
    .bind(now())
    .execute(&state.db)
    .await?;
    save_links(state, &id, &b.space_id, &b.document_ids).await?;
    crate::audit::log(&state.db, user, Some(&b.space_id), if user.is_some() { "contract.create" } else { "contract.auto" }, &id, &b.title).await;
    Ok(id)
}

pub async fn update(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>, Json(mut b): Json<Body>) -> ApiResult<Json<Value>> {
    let (old, _) = load(&state, &user, &id, Role::Editor).await?;
    if b.space_id != old.space_id {
        require_space(&state, &user, &b.space_id, Role::Editor).await?;
    }
    validate(&mut b)?;
    sqlx::query(
        "UPDATE contracts SET space_id = ?, title = ?, provider = ?, provider_address = ?, category = ?, contract_number = ?, customer_number = ?, amount_cents = ?, billing_interval = ?, start_date = ?,
         initial_term_months = ?, renewal_mode = ?, renewal_months = ?, notice_value = ?, notice_unit = ?, cancelled_on = ?, ends_on = ?, remind_days = ?, notes = ?, updated_at = ? WHERE id = ?",
    )
    .bind(&b.space_id)
    .bind(&b.title)
    .bind(b.provider.trim())
    .bind(b.provider_address.trim())
    .bind(&b.category)
    .bind(b.contract_number.trim())
    .bind(b.customer_number.trim())
    .bind(b.amount_cents)
    .bind(&b.billing_interval)
    .bind(opt_date(b.start_date.clone(), "Beginn")?)
    .bind(b.initial_term_months)
    .bind(&b.renewal_mode)
    .bind(b.renewal_months)
    .bind(b.notice_value)
    .bind(&b.notice_unit)
    .bind(opt_date(b.cancelled_on.clone(), "gekündigt am")?)
    .bind(opt_date(b.ends_on.clone(), "endet am")?)
    .bind(b.remind_days)
    .bind(&b.notes)
    .bind(now())
    .bind(&id)
    .execute(&state.db)
    .await?;
    save_links(&state, &id, &b.space_id, &b.document_ids).await?;
    if b.space_id != old.space_id {
        sqlx::query("UPDATE deadlines SET space_id = ? WHERE contract_id = ?").bind(&b.space_id).bind(&id).execute(&state.db).await?;
    }
    crate::audit::log(&state.db, Some(&user.id), Some(&b.space_id), "contract.update", &id, "").await;
    Ok(Json(json!({"ok": true})))
}

pub async fn delete(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let (c, _) = load(&state, &user, &id, Role::Editor).await?;
    sqlx::query("DELETE FROM contracts WHERE id = ?").bind(&id).execute(&state.db).await?;
    crate::audit::log(&state.db, Some(&user.id), Some(&c.space_id), "contract.delete", &id, &c.title).await;
    Ok(Json(json!({"ok": true})))
}

/// Kündigungsschreiben als Text (zum Kopieren, Drucken oder als E-Mail).
pub async fn letter(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>) -> ApiResult<axum::response::Response> {
    use axum::response::IntoResponse;
    let (c, _) = load(&state, &user, &id, Role::Viewer).await?;
    let status = c.status(today());
    let fmt = |d: NaiveDate| d.format("%d.%m.%Y").to_string();
    let sender = if user.full_name.is_empty() { "[Dein Name]".to_string() } else { user.full_name.clone() };
    let address = if user.address.is_empty() { "[Deine Anschrift]".to_string() } else { user.address.clone() };
    let recipient = [c.provider.as_str(), c.provider_address.as_str()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join("\n");
    let mut refs = Vec::new();
    if !c.contract_number.is_empty() {
        refs.push(format!("Vertragsnummer: {}", c.contract_number));
    }
    if !c.customer_number.is_empty() {
        refs.push(format!("Kundennummer: {}", c.customer_number));
    }
    let end = match status.earliest_end {
        Some(e) => format!("zum nächstmöglichen Zeitpunkt, nach meiner Berechnung zum {}", fmt(e)),
        None => "zum nächstmöglichen Zeitpunkt".to_string(),
    };
    let text = format!(
        "{sender}\n{address}\n\n{recipient}\n\n{place_date}\n\nKündigung: {title}\n{refs}\n\nSehr geehrte Damen und Herren,\n\nhiermit kündige ich den oben genannten Vertrag fristgerecht {end}.\n\nBitte bestätigen Sie mir den Eingang dieser Kündigung sowie das genaue Vertragsende schriftlich. Einer telefonischen Kontaktaufnahme zur Rückgewinnung widerspreche ich. Eine erteilte Einzugsermächtigung (SEPA-Lastschriftmandat) widerrufe ich zum Vertragsende.\n\nMit freundlichen Grüßen\n\n\n{sender}",
        place_date = today().format("%d.%m.%Y"),
        title = c.title,
        refs = refs.join("\n"),
    );
    Ok(Json(json!({"text": text, "provider": c.provider, "missing_sender": user.full_name.is_empty() || user.address.is_empty()})).into_response())
}

#[derive(Deserialize)]
pub struct LetterPdfBody {
    /// Der (ggf. bearbeitete) Text aus dem Dialog
    text: String,
}

/// Kündigungsschreiben als fertiges PDF – mit dem Text, wie man ihn im Dialog angepasst hat.
pub async fn letter_pdf(State(state): State<AppState>, user: CurrentUser, Path(id): Path<String>, Json(b): Json<LetterPdfBody>) -> ApiResult<axum::response::Response> {
    use axum::response::IntoResponse;
    let (c, _) = load(&state, &user, &id, Role::Viewer).await?;
    if !crate::features::load(&state).await.letter_pdf {
        return Err(bad("Kündigungsschreiben als PDF ist abgeschaltet (Einstellungen → Funktionen)"));
    }
    if b.text.trim().is_empty() || b.text.len() > 50_000 {
        return Err(bad("Text fehlt oder ist zu lang"));
    }
    let pdf = crate::pdf::text_pdf(&format!("Kündigung {}", c.title), &b.text);
    let name: String = format!("Kuendigung {}", c.title).chars().map(|ch| if ch.is_ascii_alphanumeric() || ch == ' ' || ch == '-' { ch } else { '_' }).take(80).collect();
    crate::audit::log(&state.db, Some(&user.id), Some(&c.space_id), "contract.letter_pdf", &id, &c.title).await;
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, "application/pdf".to_string()),
            (axum::http::header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}.pdf\"")),
            (axum::http::header::CACHE_CONTROL, "private, no-store".to_string()),
        ],
        pdf,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn terms(start: &str, initial: u32, mode: &str, renewal: u32, notice: u32, unit: Unit) -> Terms {
        Terms { start: Some(d(start)), initial_months: initial, mode: mode.into(), renewal_months: renewal, notice_value: notice, notice_unit: unit, cancelled_on: None, ends_on: None }
    }

    #[test]
    fn yearly_renewal_with_three_months_notice() {
        // Beginn 01.01.2024, 24 Monate, verlängert sich um 12 Monate, 3 Monate Frist
        let t = terms("2024-01-01", 24, "renew", 12, 3, Unit::Months);
        let s = compute(&t, d("2025-06-01"));
        assert_eq!(s.earliest_end, Some(d("2025-12-31")));
        assert_eq!(s.cancel_by, Some(d("2025-09-30")));
        // Frist verpasst → nächstes Jahr
        let s = compute(&t, d("2025-10-15"));
        assert_eq!(s.earliest_end, Some(d("2026-12-31")));
        assert_eq!(s.cancel_by, Some(d("2026-09-30")));
    }

    #[test]
    fn open_after_minimum_term() {
        // Handyvertrag: 24 Monate, danach monatlich kündbar (1 Monat Frist)
        let t = terms("2024-03-15", 24, "open", 0, 1, Unit::Months);
        let s = compute(&t, d("2025-01-10"));
        assert!(!s.anytime);
        assert_eq!(s.earliest_end, Some(d("2026-03-14")));
        assert_eq!(s.cancel_by, Some(d("2026-02-14")));
        let s = compute(&t, d("2026-05-01"));
        assert!(s.anytime);
        assert_eq!(s.earliest_end, Some(d("2026-06-01")));
    }

    #[test]
    fn fixed_term_and_cancelled() {
        let t = terms("2025-01-01", 12, "none", 0, 0, Unit::Days);
        assert_eq!(compute(&t, d("2025-06-01")).state, "active");
        assert_eq!(compute(&t, d("2026-02-01")).state, "ended");
        let mut t = terms("2024-01-01", 12, "renew", 12, 1, Unit::Months);
        t.cancelled_on = Some(d("2025-05-01"));
        let s = compute(&t, d("2025-06-01"));
        assert_eq!(s.state, "cancelled");
        assert_eq!(s.earliest_end, Some(d("2025-12-31")));
        assert_eq!(compute(&t, d("2026-01-02")).state, "ended");
    }

    #[test]
    fn costs_per_month() {
        assert_eq!(monthly_cents(12000, "yearly"), 1000);
        assert_eq!(monthly_cents(3999, "monthly"), 3999);
        assert_eq!(monthly_cents(5000, "once"), 0);
    }
}
