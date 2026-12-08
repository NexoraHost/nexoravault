//! Erkennt wichtige Angaben im Text eines Dokuments – ohne KI, mit Regeln:
//! Betrag, Fälligkeit, IBAN, Rechnungs-, Kunden- und Vertragsnummer, Laufzeit,
//! Kündigungsfrist und Verlängerung. Läuft in Millisekunden, auch auf dem kleinsten NAS.

use crate::process::find_date;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Extracted {
    /// invoice | contract | ""
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount_cents: Option<i64>,
    /// Wo der Betrag stand, z. B. „Gesamtbetrag“
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub amount_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_date: Option<String>,
    /// payment | debit | objection | reply
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub due_kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub iban: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub invoice_number: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub customer_number: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub contract_number: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub term_months: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice_value: Option<u32>,
    /// days | weeks | months
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notice_unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renewal_months: Option<u32>,
    /// Nach der Mindestlaufzeit jederzeit/monatlich kündbar
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub renewal_open: bool,
    /// Zahlweise des Betrags bei Verträgen: monthly | quarterly | halfyearly | yearly
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub interval: String,
    /// Versicherung: Hauptfälligkeit (Tag und Monat, „MM-DD“) – dann verlängert sie sich
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub main_due: String,
    /// Versicherung: welche (z. B. „Privathaftpflicht“)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub product: String,
    /// Vertragsart (Kategorie wie bei Verträgen), nur bei Verträgen
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
    /// Eindeutig ein Vertrag (Vertragsurkunde, Versicherungsschein, Vertragsbestätigung mit
    /// mehreren Vertragsangaben) – dann wird er gleich angelegt
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub contract_sure: bool,
    /// Vertragsende, z. B. aus einer Kündigungsbestätigung („zum 31.03.2027“)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_date: Option<String>,
    /// Rechnung ist schon bezahlt bzw. wird abgebucht – nichts zu tun
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paid: bool,
    /// Was der Brief von einem will: sign | submit | reply | appointment
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_date: Option<String>,
    /// Die Stelle im Brief, gekürzt (zum Wiedererkennen)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub action_hint: String,
    /// Ablaufdatum eines Ausweises/Passes oder nächste Hauptuntersuchung (TÜV)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expiry: Option<String>,
    /// id_card | passport | tuev
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub expiry_kind: String,
}

impl Extracted {
    pub fn is_empty(&self) -> bool {
        *self == Extracted::default()
    }
}

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("Regex"))
}

/// Zahlwörter, wie sie in Verträgen stehen („drei Monate“)
fn number(word: &str) -> Option<u32> {
    let w = word.to_lowercase();
    if let Ok(n) = w.parse() {
        return Some(n);
    }
    Some(match w.as_str() {
        "ein" | "eine" | "einen" | "einem" | "einer" | "eins" => 1,
        "zwei" => 2,
        "drei" => 3,
        "vier" => 4,
        "fünf" | "fuenf" => 5,
        "sechs" => 6,
        "acht" => 8,
        "zwölf" | "zwoelf" => 12,
        "vierundzwanzig" => 24,
        _ => return None,
    })
}

fn unit(word: &str) -> &'static str {
    let w = word.to_lowercase();
    if w.starts_with("tag") {
        "days"
    } else if w.starts_with("woche") {
        "weeks"
    } else {
        "months"
    }
}

/// „1.234,56“ / „1234,56“ / „1,234.56“ / „12.50“ → Cent
pub fn parse_amount(raw: &str) -> Option<i64> {
    let s: String = raw.chars().filter(|c| !c.is_whitespace() && *c != '\u{a0}').collect();
    let (int, frac) = match (s.rfind(','), s.rfind('.')) {
        (Some(c), Some(d)) if c > d => (s[..c].replace('.', ""), &s[c + 1..]),
        (Some(c), Some(d)) if d > c => (s[..d].replace(',', ""), &s[d + 1..]),
        (Some(c), None) => (s[..c].to_string(), &s[c + 1..]),
        (None, Some(d)) if s.len() - d == 3 => (s[..d].to_string(), &s[d + 1..]),
        _ => (s.replace('.', ""), ""),
    };
    if !(frac.is_empty() || frac.len() == 2) || int.is_empty() || !int.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let euros: i64 = int.parse().ok()?;
    let cents: i64 = if frac.is_empty() { 0 } else { frac.parse().ok()? };
    let total = euros.checked_mul(100)?.checked_add(cents)?;
    (total > 0 && total < 1_000_000_000).then_some(total)
}

const AMOUNT: &str = r"(?:€|EUR)?\s?\b(\d{1,3}(?:[.\u{a0} ]\d{3})+(?:[.,]\d{2})|\d+[.,]\d{2})(?:\s?(?:€|EUR|Euro))?";

/// Sieht die Zahl wie ein Datum aus? „09.12.2026“ enthält „09.12“, „01.12. Lastschrift“ auch –
/// das sind keine Beträge.
fn date_like(text: &str, start: usize, end: usize) -> bool {
    let m = &text[start..end];
    let after = &text[end..];
    let before = &text[..start];
    if before.ends_with(|c: char| c.is_ascii_digit() || c == '.') || after.starts_with(|c: char| c.is_ascii_digit()) {
        return true;
    }
    if let Some((d, rest)) = m.split_once('.') {
        if rest.len() == 2 && !m.contains(',') {
            let (d, mo): (u32, u32) = (d.trim().parse().unwrap_or(99), rest.parse().unwrap_or(99));
            if (1..=31).contains(&d) && (1..=12).contains(&mo) && after.starts_with('.') {
                return true;
            }
        }
    }
    false
}

/// Erster Betrag in einem Textstück, der kein Datum ist
fn amount_in(text: &str, from: usize, to: usize) -> Option<i64> {
    static AMT: OnceLock<Regex> = OnceLock::new();
    let amt = re(&AMT, AMOUNT);
    amt.captures_iter(&text[from..to]).find_map(|c| {
        let g = c.get(1)?;
        if date_like(text, from + g.start(), from + g.end()) {
            return None;
        }
        parse_amount(g.as_str())
    })
}

fn find_amount(text: &str) -> Option<(i64, String)> {
    static KEY: OnceLock<Regex> = OnceLock::new();
    static CUR: OnceLock<Regex> = OnceLock::new();
    // Je weiter vorne, desto eindeutiger
    const LABELS: &[(&str, &str)] = &[
        ("zu zahlen", "Zu zahlen"),
        ("nachzahlung", "Nachzahlung"),
        ("gesamtforderung", "Gesamtforderung"),
        ("offener betrag", "Offener Betrag"),
        ("offene forderung", "Offene Forderung"),
        ("zahlbetrag", "Zahlbetrag"),
        ("auszahlungsbetrag", "Auszahlungsbetrag"),
        ("rechnungsbetrag", "Rechnungsbetrag"),
        ("gesamtbetrag", "Gesamtbetrag"),
        ("endbetrag", "Endbetrag"),
        ("rechnungssumme", "Rechnungssumme"),
        ("gesamtsumme", "Gesamtsumme"),
        ("bruttobetrag", "Bruttobetrag"),
        ("betrag von", "Betrag"),
        ("verbleibende", "Verbleibender Betrag"),
        ("festgesetzt auf", "Festgesetzt"),
        ("jahresbeitrag", "Jahresbeitrag"),
        ("abschlag", "Abschlag"),
        ("monatsbeitrag", "Monatsbeitrag"),
        ("grundpreis", "Grundpreis"),
        ("grundgebühr", "Grundgebühr"),
        ("beitrag", "Beitrag"),
        ("neuer saldo", "Saldo"),
        ("total", "Gesamt"),
        ("gesamt", "Gesamt"),
        ("summe", "Summe"),
    ];
    let key = re(
        &KEY,
        r"(?i)zu zahlen(?:der betrag)?|nachzahlung(?:sbetrag)?|gesamtforderung|offener betrag|offene forderung|zahlbetrag|auszahlungsbetrag|rechnungsbetrag|gesamtbetrag|endbetrag|rechnungssumme|gesamtsumme|bruttobetrag|summe brutto|betrag von|verbleibende(?:r)? betr[äa]g(?:e)?|festgesetzt auf(?: jährlich| monatlich)?|jahresbeitrag|abschlag(?:sbetrag)?|monatsbeitrag|(?:monatlicher )?grundpreis|grundgebühr|beitrag|neuer saldo|total|gesamt|summe",
    );
    let mut best: Option<(usize, usize, i64, &str)> = None; // (Rang, Position, Betrag, Name)
    for m in key.find_iter(text) {
        let found = m.as_str().to_lowercase();
        let found = found.trim_start_matches("monatlicher ");
        let Some(rank) = LABELS.iter().position(|(k, _)| found.starts_with(k)) else { continue };
        // Betrag in derselben Zeile – oder in der nächsten, wenn die Beschriftung am Zeilenende steht
        let line_end = text[m.end()..].find('\n').map_or(text.len(), |i| m.end() + i);
        let mut cents = amount_in(text, m.end(), line_end);
        // („Die Nachzahlung ist fällig am 15.12.“ + nächste Zeile „Abschlag 84,00 €“ zählt nicht)
        let rest = text[m.end()..line_end].trim_matches(|c: char| c == ':' || c.is_whitespace() || c == '(' || c == ')');
        if cents.is_none() && rest.chars().count() <= 25 && !rest.chars().any(|c| c.is_ascii_digit()) && line_end < text.len() {
            // (Leerzeilen dazwischen überspringen – die setzt die Texterkennung gern)
            let mut start = line_end + 1;
            while text[start..].starts_with(['\n', ' ', '\t']) {
                start += 1;
            }
            let line_end = start - 1;
            let next_end = text[start..].find('\n').map_or(text.len(), |i| start + i);
            let next = text[start..next_end].trim_start();
            if next.starts_with(|c: char| c.is_ascii_digit() || c == '€' || c == '-') || next.starts_with("EUR") {
                cents = amount_in(text, line_end + 1, next_end);
            }
        }
        let Some(cents) = cents else { continue };
        // Gleicher Rang: das spätere Vorkommen gewinnt (Summen stehen unten)
        if best.is_none_or(|(r, ..)| rank <= r) {
            best = Some((rank, m.start(), cents, LABELS[rank].1));
        }
    }
    if let Some((_, _, cents, label)) = best {
        return Some((cents, label.to_string()));
    }
    // Sonst: größter Betrag mit Währungszeichen (keine Daten)
    let cur = re(&CUR, r"(?:€|EUR)\s?\b(\d{1,3}(?:[.\u{a0} ]\d{3})*[.,]\d{2})|\b(\d{1,3}(?:[.\u{a0} ]\d{3})*[.,]\d{2})\s?(?:€|EUR|Euro)\b");
    cur.captures_iter(text)
        .filter_map(|c| {
            let g = c.get(1).or(c.get(2))?;
            (!date_like(text, g.start(), g.end())).then(|| parse_amount(g.as_str())).flatten()
        })
        .max()
        .map(|c| (c, String::new()))
}

fn iban_valid(iban: &str) -> bool {
    if !(15..=34).contains(&iban.len()) || (iban.starts_with("DE") && iban.len() != 22) {
        return false;
    }
    let rearranged = format!("{}{}", &iban[4..], &iban[..4]);
    let mut rem: u32 = 0;
    for c in rearranged.chars() {
        let v = match c {
            '0'..='9' => c as u32 - '0' as u32,
            'A'..='Z' => c as u32 - 'A' as u32 + 10,
            _ => return false,
        };
        for digit in if v >= 10 { vec![v / 10, v % 10] } else { vec![v] } {
            rem = (rem * 10 + digit) % 97;
        }
    }
    rem == 1
}

fn find_iban(text: &str) -> String {
    static IBAN: OnceLock<Regex> = OnceLock::new();
    let r = re(&IBAN, r"\b([A-Z]{2}[\dO]{2,3}(?:[ .:\n-]{0,2}[A-Z0-9]{4}){2,7}(?:[ .:\n-]{0,2}[A-Z0-9]{1,4})?)\b");
    for c in r.captures_iter(text) {
        let compact: String = c[1].chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        // Texterkennung liest bei deutschen IBANs gern O statt 0 und I/l statt 1
        let fixed: String = if compact.starts_with("DE") {
            compact.chars().enumerate().map(|(i, ch)| if i >= 2 { match ch { 'O' | 'o' => '0', 'I' | 'l' => '1', c => c } } else { ch }).collect()
        } else {
            compact.clone()
        };
        // Zu lang gegriffen? Für DE auf 22 Zeichen kürzen und prüfen
        let mut candidates = vec![compact.clone(), compact.chars().take(22).collect(), fixed.clone(), fixed.chars().take(22).collect()];
        // Ein Zeichen zu viel gelesen („DEO02 …“)? Jede Stelle einmal weglassen – die Prüfziffer
        // lässt nur die richtige durch.
        if fixed.starts_with("DE") && fixed.len() == 23 {
            candidates.extend((2..23).map(|i| fixed.chars().enumerate().filter(|(j, _)| *j != i).map(|(_, c)| c).collect::<String>()));
        }
        if let Some(ok) = candidates.into_iter().find(|i| iban_valid(i)) {
            return ok.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).to_string()).collect::<Vec<_>>().join(" ");
        }
    }
    String::new()
}

fn find_number(text: &str, label: &Regex) -> String {
    static TOKEN: OnceLock<Regex> = OnceLock::new();
    let token = re(&TOKEN, r"^[\s:.#\-–]*(?:nr\.?|nummer)?[\s:.#]*([A-Za-z0-9][A-Za-z0-9\-/.]{2,30})");
    for m in label.find_iter(text) {
        if let Some(c) = token.captures(&text[m.end()..]) {
            let t = c[1].trim_end_matches(['.', '-', '/']);
            if t.chars().any(|c| c.is_ascii_digit()) && find_date(t).is_none() && t.len() >= 3 {
                return t.to_string();
            }
        }
    }
    String::new()
}

pub fn extract(text: &str, doc_date: Option<&str>) -> Extracted {
    // Nur die ersten ~60 000 Zeichen – reicht für jede Rechnung, schont kleine Geräte
    let end = text.char_indices().nth(60_000).map_or(text.len(), |(i, _)| i);
    let text = crate::ocrfix::clean(&text[..end]);
    let text = text.as_ref();
    let mut e = Extracted::default();
    if let Some((cents, label)) = find_amount(text) {
        e.amount_cents = Some(cents);
        e.amount_label = label;
    }
    if let Some(d) = crate::dates::due(text, doc_date) {
        e.due_date = Some(d.date);
        e.due_kind = d.kind.to_string();
    }
    e.iban = find_iban(text);
    if let Some((kind, date)) = expiry(text) {
        e.expiry_kind = kind.to_string();
        e.expiry = Some(date.format("%Y-%m-%d").to_string());
    }

    static INV: OnceLock<Regex> = OnceLock::new();
    static CUST: OnceLock<Regex> = OnceLock::new();
    static CONTR: OnceLock<Regex> = OnceLock::new();
    e.invoice_number = find_number(text, re(&INV, r"(?i)rechnungs-?\s?(?:nummer|nr\.?)|rechnung\s+nr\.?|belegnummer|invoice\s+(?:no\.?|number)"));
    e.customer_number = find_number(text, re(&CUST, r"(?i)kunden-?\s?(?:nummer|nr\.?)|kd\.?-?\s?nr\.?|kundenkonto|mitglieds-?\s?(?:nummer|nr\.?)"));
    e.contract_number = find_number(
        text,
        re(&CONTR, r"(?i)vertrags-?\s?(?:nummer|nr\.?)|versicherungs-?\s?schein-?\s?(?:nummer|nr\.?)|policen-?\s?(?:nummer|nr\.?)|vertragskonto(?:nummer)?"),
    );

    static START: OnceLock<Regex> = OnceLock::new();
    static TERM: OnceLock<Regex> = OnceLock::new();
    static NOTICE: OnceLock<Regex> = OnceLock::new();
    static RENEW: OnceLock<Regex> = OnceLock::new();
    static OPEN: OnceLock<Regex> = OnceLock::new();
    let start = re(&START, r"(?i)vertragsbeginn|versicherungsbeginn|beginn\s+des\s+vertrag(?:e?s)|g[üu]ltig\s+ab|vertragsstart|leistungsbeginn");
    for m in start.find_iter(text) {
        let rest = &text[m.end()..];
        let end = rest.char_indices().nth(30).map_or(rest.len(), |(i, _)| i);
        if let Some(d) = find_date(&rest[..end]) {
            e.start_date = Some(d);
            break;
        }
    }
    let n = r"(\d{1,3}|eine[nmr]?|ein|zwei|drei|vier|fünf|fuenf|sechs|acht|zwölf|zwoelf|vierundzwanzig)";
    let term = re(&TERM, &format!(r"(?i)(?:mindest)?(?:vertrags)?laufzeit[^.\n]{{0,40}}?{n}\s*(monat|jahr)"));
    if let Some(c) = term.captures(text) {
        if let Some(v) = number(&c[1]) {
            e.term_months = Some(if c[2].to_lowercase().starts_with("jahr") { v * 12 } else { v }).filter(|m| (1..=120).contains(m));
        }
    }
    let notice = re(&NOTICE, &format!(r"(?i)(?:k[üu]ndigungsfrist|mit\s+einer\s+frist\s+von|frist\s+von)[^.\n]{{0,40}}?{n}\s*(tag|woche|monat)"));
    if let Some(c) = notice.captures(text) {
        if let Some(v) = number(&c[1]).filter(|v| (1..=365).contains(v)) {
            e.notice_value = Some(v);
            e.notice_unit = unit(&c[2]).to_string();
        }
    }
    let renew = re(&RENEW, &format!(r"(?i)verl[äa]ngert\s+sich[^.\n]{{0,60}}?(?:um\s+)?(?:jeweils\s+|weitere\s+|ein\s+weiteres\s+)?{n}\s*(monat|jahr)"));
    if let Some(c) = renew.captures(text) {
        if let Some(v) = number(&c[1]) {
            e.renewal_months = Some(if c[2].to_lowercase().starts_with("jahr") { v * 12 } else { v }).filter(|m| (1..=60).contains(m));
        }
    }
    let open = re(&OPEN, r"(?i)auf\s+unbestimmte\s+zeit|monatlich\s+k[üu]ndbar|jederzeit\s+k[üu]ndbar");
    // Versicherungen: „Hauptfälligkeit: 01.01.“, „Versicherungsjahr beginnt am 01.04.“
    static MAIN: OnceLock<Regex> = OnceLock::new();
    let main = re(&MAIN, r"(?i)(?:hauptf[äa]lligkeit|versicherungsjahr\s+beginnt(?:\s+am)?|beginn\s+des\s+versicherungsjahres)\s*[:.]?\s*(?:ist\s+|am\s+|der\s+)?(\d{1,2})\.\s?(\d{1,2})\.");
    if let Some(c) = main.captures(text) {
        let (d, m) = (c[1].parse::<u32>().unwrap_or(0), c[2].parse::<u32>().unwrap_or(0));
        if (1..=31).contains(&d) && (1..=12).contains(&m) {
            e.main_due = format!("{m:02}-{d:02}");
        }
    }
    e.renewal_open = e.renewal_months.is_none() && open.is_match(text);

    if let Some(label) = e.amount_cents.map(|_| e.amount_label.to_lowercase()) {
        static IV: OnceLock<Regex> = OnceLock::new();
        let iv = re(&IV, r"(?i)(monat|vierteljahr|quartal|halbjahr|jahr|jährlich|monatlich)");
        let near = text.find(&e.amount_label).map(|i| {
            let rest = &text[i..];
            rest.char_indices().nth(120).map_or(rest, |(j, _)| &rest[..j]).to_lowercase()
        });
        let hay = format!("{label} {}", near.unwrap_or_default());
        e.interval = match iv.find(&hay).map(|m| m.as_str().to_lowercase()) {
            Some(w) if w.starts_with("monat") => "monthly",
            Some(w) if w.starts_with("viertel") || w.starts_with("quartal") => "quarterly",
            Some(w) if w.starts_with("halb") => "halfyearly",
            Some(w) if w.starts_with("jahr") || w.starts_with("jähr") => "yearly",
            _ => "",
        }
        .to_string();
    }
    e.end_date = end_date(text);
    e.paid = is_paid(text);
    if let Some(a) = action(text, doc_date) {
        e.action = a.kind.to_string();
        e.action_date = a.date;
        e.action_hint = a.hint;
    }

    let head: String = text.chars().take(3000).collect::<String>().to_lowercase();
    // Versicherungsschein, Beitragsrechnung, Nachtrag: auch ohne Laufzeit-Angaben ein Vertrag
    static POLICY: OnceLock<Regex> = OnceLock::new();
    let policy = re(&POLICY, r"(?i)versicherungsschein|\bpolice\b|beitragsrechnung|hauptf[äa]lligkeit|versicherungsjahr|beitragsanpassung");
    let insurance = policy.is_match(&head) && crate::contracts::insurance_score(&head) >= 2;
    static TITLE: OnceLock<Regex> = OnceLock::new();
    let title = re(&TITLE, r"(?i)^\w*(?:vertrag|vereinbarung)(?:\s+über\b.*)?$");
    let contract_doc = text.lines().map(str::trim).filter(|l| !l.is_empty()).take(6).any(|l| title.is_match(l))
        && (head.contains("zwischen") || head.contains('§'));
    e.kind = if contract_doc || e.notice_value.is_some() || e.term_months.is_some() || e.renewal_months.is_some() || !e.main_due.is_empty() || insurance {
        "contract".into()
    } else if e.amount_cents.is_some() && (head.contains("rechnung") || head.contains("invoice") || e.invoice_number.len() > 0) {
        "invoice".into()
    } else {
        String::new()
    };
    if e.kind == "contract" {
        let head: String = text.chars().take(1500).collect();
        e.category = Some(crate::contracts::guess_category(&head)).filter(|c| *c != "sonstiges").unwrap_or_default().to_string();
        if insurance || !e.main_due.is_empty() {
            e.category = "versicherung".into();
        }
        if e.category == "versicherung" {
            e.product = crate::contracts::insurance_product(&head).unwrap_or_default().to_string();
        }
        e.contract_sure = contract_sure(&e, &head.to_lowercase(), contract_doc || insurance);
    }
    e
}

/// Ganz sicher ein Vertrag? Das Dokument muss sich selbst als Vertrag ausweisen (Überschrift,
/// Versicherungsschein, Vertragsbestätigung/-zusammenfassung) und mindestens zwei echte
/// Vertragsangaben enthalten. Rechnungen, Mahnungen und Kündigungen zählen nie.
fn contract_sure(e: &Extracted, head: &str, strong: bool) -> bool {
    static DOC: OnceLock<Regex> = OnceLock::new();
    static NOT: OnceLock<Regex> = OnceLock::new();
    let doc = re(&DOC, r"(?m)^\s*ihre?\s+(?:neue[rs]?\s+)?[\w-]*(?:vertrag|versicherung)\s*$|vertragsbest[äa]tigung|auftragsbest[äa]tigung|vertragszusammenfassung|vertragsunterlagen|vertragsübersicht|versicherungsschein|\bpolice\b|willkommen bei|ihr neuer vertrag|ihr vertrag (?:ist|wurde) (?:abgeschlossen|aktiviert)");
    let not = re(&NOT, r"k[üu]ndigungsbest[äa]tigung|best[äa]tigung (?:ihrer|der) k[üu]ndigung|ihre k[üu]ndigung|\bmahnung|zahlungserinnerung|rechnungsnummer|rechnung nr|\brechnung\s*\n|beitragsanpassung");
    if !(strong || doc.is_match(head)) || not.is_match(head) || e.end_date.is_some() {
        return false;
    }
    let facts = [
        !e.contract_number.is_empty(),
        e.start_date.is_some(),
        e.term_months.is_some(),
        e.notice_value.is_some(),
        e.renewal_months.is_some() || e.renewal_open,
        !e.main_due.is_empty(),
        e.amount_cents.is_some() && !e.interval.is_empty(),
    ];
    facts.iter().filter(|f| **f).count() >= 2
}

/// Vertragsende in Kündigungsbestätigungen: „zum 31.03.2027“, „endet am …“, „Vertragsende: …“
fn end_date(text: &str) -> Option<String> {
    static HEAD: OnceLock<Regex> = OnceLock::new();
    static END: OnceLock<Regex> = OnceLock::new();
    let head: String = text.chars().take(4000).collect::<String>();
    if !re(&HEAD, r"(?i)k[üu]ndigung|vertragsende|beendigung|vertrag\s+endet|endet\s+am").is_match(&head) {
        return None;
    }
    let end = re(&END, r"(?i)(?:vertragsende|vertrag\s+endet(?:\s+(?:am|zum))?|endet\s+(?:am|zum|mit\s+ablauf\s+des)|beendet\s+(?:am|zum)|wirksam\s+zum|k[üu]ndigung\s+zum|gek[üu]ndigt\s+zum|l[äa]uft\s+(?:noch\s+)?bis(?:\s+zum)?|zum\s+(?:ablauf\s+des\s+)?)\s*[:.]?\s*(?:den\s+)?");
    for m in end.find_iter(&head) {
        let rest = &head[m.end()..];
        let cut = rest.char_indices().nth(14).map_or(rest.len(), |(i, _)| i);
        // Datum muss direkt folgen
        if let Some(s) = crate::dates::spans(&rest[..cut]).into_iter().find(|s| s.start <= 1) {
            return Some(s.date.format("%Y-%m-%d").to_string());
        }
    }
    None
}

/// Schon bezahlt oder per Lastschrift – dann ist bei der Rechnung nichts zu tun
fn is_paid(text: &str) -> bool {
    static PAID: OnceLock<Regex> = OnceLock::new();
    re(
        &PAID,
        r"(?ix)
        bereits\s+(?:bezahlt|beglichen|abgebucht|eingezogen|erhalten)
        | (?:betrag|rechnungsbetrag|summe)\s+(?:wurde|wird)\s+(?:bereits\s+)?(?:von\s+ihrem\s+konto\s+|per\s+lastschrift\s+|[^.\n]{0,40}?)(?:abgebucht|eingezogen|beglichen|belastet)
        | wird\s+(?:in\s+den\s+nächsten\s+tagen\s+)?(?:von\s+ihrem\s+konto\s+)?(?:per\s+(?:sepa-)?lastschrift\s+)?(?:abgebucht|eingezogen)
        | (?:betrag|rechnungsbetrag|beitrag|summe|saldo)\s+(?:wird|wurde)\s+[^\n]{0,90}?(?:abgebucht|eingezogen|belastet)
        | (?:buchen|ziehen)\s+wir\s+[^\n]{0,90}?\b(?:ab|ein)\b
        | wir\s+(?:buchen|ziehen)\s+[^\n]{0,90}?\b(?:ab|ein)\b
        | wird\s+(?:am|zum)\s+[^\n]{0,60}?(?:abgebucht|eingezogen)
        | (?:bezahlt|beglichen)\s+(?:am|per|mit|via|über)\b
        | zahlung\s+(?:dankend\s+)?(?:erhalten|eingegangen)
        | zahlungsart\s*:?\s*(?:paypal|kreditkarte|sepa-lastschrift|lastschrift|bar|ec-karte|girocard|sofortüberweisung|klarna)
        | sepa-lastschrift(?:mandat|verfahren)?|lastschrifteinzug|lastschriftverfahren
        | bitte\s+nicht\s+überweisen|kein\s+handlungsbedarf|nicht\s+zu\s+überweisen
        | rechnung\s+ist\s+(?:bereits\s+)?bezahlt
        | (?:betrag\s+)?bar\s+(?:erhalten|bezahlt|kassiert|vereinnahmt)|betrag\s+(?:dankend\s+)?erhalten|barzahlung\b",
    )
    .is_match(&text.replace('\n', " "))
}

/// Ablaufdatum erkennen: Personalausweis, Reisepass (Feld „Gültig bis / Date of expiry“ oder
/// die maschinenlesbare Zone unten) und die nächste Hauptuntersuchung aus einem TÜV-/HU-Bericht.
/// Gewährleistung bei Kaufbelegen bewusst nicht – das wären zu viele Fristen ohne Nutzen.
pub fn expiry(text: &str) -> Option<(&'static str, chrono::NaiveDate)> {
    use chrono::{Datelike, NaiveDate};
    static LABEL: OnceLock<Regex> = OnceLock::new();
    static MRZ: OnceLock<Regex> = OnceLock::new();
    static HU: OnceLock<Regex> = OnceLock::new();
    let lower = text.to_lowercase();
    let today = chrono::Local::now().date_naive();
    let plausible = |d: NaiveDate| d.year() >= today.year() - 15 && d.year() <= today.year() + 16;

    let id_kind = if lower.contains("reisepass") || lower.contains("passport") || lower.contains("passeport") {
        Some("passport")
    } else if lower.contains("personalausweis") || lower.contains("identity card") || lower.contains("carte d'identit") {
        Some("id_card")
    } else {
        None
    };
    // Englische Wörter allein („passport photo“) reichen nicht: dann nur mit echtem Ausweisfeld
    let strong = lower.contains("date of expiry") || lower.contains("date d'expiration") || lower.contains("personalausweis") || lower.contains("reisepass");
    if let Some(kind) = id_kind.filter(|_| strong) {
        // „Gültig bis / Date of expiry / Date d'expiration 21.04.2031“ (auch „21 04 2031“)
        let label = re(&LABEL, r"(?is)(?:g[üu]ltig\s+bis|date\s+of\s+expiry|date\s+d.expiration|ablaufdatum)[^0-9]{0,60}?(\d{2})[.\s/](\d{2})[.\s/](\d{4}|\d{2})\b");
        for c in label.captures_iter(text) {
            let y: i32 = c[3].parse().ok()?;
            let y = if y < 100 { 2000 + y } else { y };
            if let Some(d) = NaiveDate::from_ymd_opt(y, c[2].parse().ok()?, c[1].parse().ok()?).filter(|d| plausible(*d)) {
                return Some((kind, d));
            }
        }
        // Maschinenlesbare Zone: …JJMMTT<Prüfziffer><Geschlecht>JJMMTT<Prüfziffer>… (Geburt, Ablauf)
        let mrz = re(&MRZ, r"(\d{6})\d[MF<X](\d{2})(\d{2})(\d{2})\d");
        for c in mrz.captures_iter(&text.replace(' ', "")) {
            let d = NaiveDate::from_ymd_opt(2000 + c[2].parse::<i32>().ok()?, c[3].parse().ok()?, c[4].parse().ok()?);
            if let Some(d) = d.filter(|d| plausible(*d)) {
                return Some((kind, d));
            }
        }
    }

    // TÜV: „Nächste HU: 05/2027“, „nächste Hauptuntersuchung 05.27“ → Ende des Monats
    if lower.contains("hauptuntersuchung") || lower.contains("prüfbericht") || lower.contains("untersuchungsbericht") {
        let hu = re(&HU, r"(?is)n[äa]chste\s*(?:hu|hauptuntersuchung|untersuchung)\b[^0-9]{0,40}?(\d{1,2})\s*[./-]\s*(\d{4}|\d{2})\b");
        if let Some(c) = hu.captures(text) {
            let m: u32 = c[1].parse().ok()?;
            let y: i32 = c[2].parse().ok()?;
            let y = if y < 100 { 2000 + y } else { y };
            let first_next = if m == 12 { NaiveDate::from_ymd_opt(y + 1, 1, 1) } else { NaiveDate::from_ymd_opt(y, m + 1, 1) };
            if let Some(d) = first_next.and_then(|d| d.pred_opt()).filter(|d| (1..=12).contains(&m) && plausible(*d)) {
                return Some(("tuev", d));
            }
        }
    }
    None
}

pub struct Action {
    pub kind: &'static str,
    pub date: Option<String>,
    pub hint: String,
}

/// Was will der Brief von mir? Unterschreiben, Unterlagen einreichen, antworten, Termin wahrnehmen.
/// Nur ausdrückliche Aufforderungen zählen – Werbung („melden Sie sich gern“) nicht.
pub fn action(text: &str, doc_date: Option<&str>) -> Option<Action> {
    const KINDS: &[(&str, &str)] = &[
        (
            "appointment",
            r"(?:ihr(?:en)?|der|den|einen|zum|zu\s+einem)\s+(?:untersuchungs|vorstellungs|beratungs|besprechungs|behandlungs|anhörungs|gesprächs)?termin\b|laden\s+(?:wir\s+)?sie[^.\n]{0,80}?\bein\b|einladung\s+zu[mr]?\b|vorladung|bitte\s+erscheinen\s+sie",
        ),
        (
            "sign",
            r"unterschrieben\s+(?:an\s+uns\s+)?zur[üu]ck|unterzeichnet\s+(?:an\s+uns\s+)?zur[üu]ck|bitte\s+(?:unterschreiben|unterzeichnen)|unterschreiben\s+sie\b|mit\s+ihrer\s+unterschrift\s+(?:versehen|zur[üu]ck)|gegengezeichnet",
        ),
        (
            "submit",
            r"(?:reichen\s+sie|senden\s+sie\s+uns|schicken\s+sie\s+uns|lassen\s+sie\s+uns|bitte\s+(?:senden|schicken|reichen|übersenden|übermitteln))[^.\n]{0,120}?(?:unterlagen|nachweis|bescheinigung|kopie|belege?|formular|antrag|dokumente|fragebogen|zählerstand)|(?:unterlagen|nachweise?|belege|bescheinigung|fragebogen)[^.\n]{0,60}?(?:nachreichen|einreichen|zukommen\s+zu\s+lassen|vorzulegen|vorlegen|zurückzusenden)|benötigen\s+(?:wir\s+)?(?:noch\s+)?(?:folgende|die\s+folgenden|weitere)\s+(?:unterlagen|angaben|nachweise)",
        ),
        (
            "reply",
            r"bitte\s+(?:teilen\s+sie\s+uns|antworten\s+sie|geben\s+sie\s+uns[^.\n]{0,40}?(?:bescheid|rückmeldung|mitteilung)|nehmen\s+sie[^.\n]{0,30}?stellung)|um\s+(?:ihre\s+)?(?:antwort|rückmeldung|stellungnahme|mitteilung)\s+(?:bis|innerhalb|binnen)|wir\s+bitten\s+(?:sie\s+)?um\s+(?:ihre\s+)?(?:antwort|rückmeldung|stellungnahme)",
        ),
    ];
    static RES: OnceLock<Vec<(&'static str, Regex)>> = OnceLock::new();
    let res = RES.get_or_init(|| KINDS.iter().map(|(k, p)| (*k, Regex::new(&format!("(?i){p}")).expect("Regex"))).collect());
    let end = text.char_indices().nth(30_000).map_or(text.len(), |(i, _)| i);
    let text = &text[..end];
    let issue = doc_date.and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
    let floor = |i: usize| (0..=i).rev().find(|j| text.is_char_boundary(*j)).unwrap_or(0);
    let ceil = |i: usize| (i.min(text.len())..=text.len()).find(|j| text.is_char_boundary(*j)).unwrap_or(text.len());
    for (kind, r) in res {
        for m in r.find_iter(text) {
            // Umgebung: kurz davor bis etwas dahinter, nicht über Absätze hinweg
            let mut a = floor(m.start().saturating_sub(100));
            let mut b = ceil(m.end() + 180);
            if let Some(p) = text[a..m.start()].rfind("\n\n") {
                a += p + 2;
            }
            if let Some(p) = text[m.end()..b].find("\n\n") {
                b = m.end() + p;
            }
            let window = &text[a..b];
            // Datum in der Nähe, das nach dem Briefdatum liegt (keine Zeiträume in der Vergangenheit)
            let date = crate::dates::spans(window).into_iter().map(|s| s.date).find(|d| issue.is_none_or(|i| *d > i));
            if *kind == "appointment" && date.is_none() {
                continue;
            }
            // Fundstelle als Hinweis: der Satz um den Treffer
            // Satzgrenzen: Punkt mit Leerzeichen/Zeilenende (nicht in Daten wie 15.01.2027), ! ? oder Absatz
            let pre = &text[a..m.start()];
            let s0 = ["\n\n", ". ", ".\n", "! ", "? ", ":\n"].iter().filter_map(|p| pre.rfind(p).map(|i| i + p.len())).max().map_or(a, |i| a + i);
            let post = &text[m.end()..b];
            let s1 = [".\n", ". ", "\n\n", "!", "?"].iter().filter_map(|p| post.find(p).map(|i| i + 1)).min().map_or(b, |i| m.end() + i);
            let hint: String = text[s0..s1].split_whitespace().collect::<Vec<_>>().join(" ");
            let hint = if hint.chars().count() > 160 { format!("{}…", hint.chars().take(159).collect::<String>()) } else { hint };
            return Some(Action { kind, date: date.map(|d| d.format("%Y-%m-%d").to_string()), hint });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions() {
        let a = action("Sehr geehrter Herr Muster,\nbitte senden Sie uns die Unterlagen (Gehaltsnachweis, Kopie des Ausweises) bis zum 15.01.2027 zurück.\nMit freundlichen Grüßen", Some("2026-12-01")).unwrap();
        assert_eq!((a.kind, a.date.as_deref()), ("submit", Some("2027-01-15")));
        assert!(a.hint.contains("Unterlagen"));
        // Gescannt: Zeilenumbrüche mitten im Satz
        let a = action("für die Prüfung benötigen wir noch\nUnterlagen. Bitte senden Sie uns die Unterlagen\n(Gehaltsnachweise, Kopie\ndes Ausweises) bis zum 15.01.2027 zu.\n\nMit freundlichen Grüßen", Some("2026-12-01")).unwrap();
        assert_eq!(a.hint, "Bitte senden Sie uns die Unterlagen (Gehaltsnachweise, Kopie des Ausweises) bis zum 15.01.2027 zu.");
        let a = action("Bitte unterschreiben Sie beide Exemplare und senden Sie eines an uns zurück.", Some("2026-12-01")).unwrap();
        assert_eq!((a.kind, a.date), ("sign", None));
        let a = action("Praxis Dr. Beispiel\nIhr Termin am 12.01.2027 um 10:30 Uhr\nBitte bringen Sie Ihre Versichertenkarte mit.", Some("2026-12-01")).unwrap();
        assert_eq!((a.kind, a.date.as_deref()), ("appointment", Some("2027-01-12")));
        // Termin ohne Datum ist kein Termin
        assert!(action("Vereinbaren Sie Ihren Termin online.", None).is_none());
        // Werbung ist keine Aufforderung
        assert!(action("Melden Sie sich gern bei Fragen. Wir freuen uns auf Sie!", None).is_none());
        let a = action("Wir bitten um Ihre Stellungnahme bis zum 20.01.2027.", Some("2026-12-10")).unwrap();
        assert_eq!((a.kind, a.date.as_deref()), ("reply", Some("2027-01-20")));
    }

    #[test]
    fn paid_and_end() {
        assert!(is_paid("Rechnung\nGesamtbetrag 12,99 €\nDer Betrag wird von Ihrem Konto abgebucht."));
        assert!(is_paid("Zahlungsart: PayPal"));
        assert!(!is_paid("Rechnung\nBitte überweisen Sie 12,99 € bis zum 15.01.2027."));
        assert_eq!(end_date("Kündigungsbestätigung\nwir bestätigen Ihre Kündigung zum 31.03.2027."), Some("2027-03-31".into()));
        assert_eq!(end_date("Ihr Vertrag endet am 30.06.2027"), Some("2027-06-30".into()));
        assert_eq!(end_date("Rechnung zum 31.03.2027"), None);
        let e = extract("Ihr Vertrag\nMonatsbeitrag 29,99 € monatlich\nMindestlaufzeit 24 Monate", None);
        assert_eq!(e.interval, "monthly");
    }

    #[test]
    fn amounts() {
        assert_eq!(parse_amount("1.234,56"), Some(123456));
        assert_eq!(parse_amount("1234,56"), Some(123456));
        assert_eq!(parse_amount("1,234.56"), Some(123456));
        assert_eq!(parse_amount("12.50"), Some(1250));
        assert_eq!(parse_amount("1.234"), Some(123400));
        assert_eq!(parse_amount("abc"), None);
    }

    #[test]
    fn invoice() {
        let text = "Stadtwerke München GmbH\nRechnung Nr. RE-2025-00481\nKundennummer: 4711-0815\nRechnungsdatum 03.11.2025\n\
                    Arbeitspreis 312 kWh 98,12 €\nGrundpreis 12,30 €\nNetto 92,50 €\nMwSt 19 % 17,58 €\nGesamtbetrag 110,08 €\n\
                    Zahlbar bis zum 17.11.2025 auf IBAN DE89 3704 0044 0532 0130 00.";
        let e = extract(text, Some("2025-11-03"));
        assert_eq!(e.kind, "invoice");
        assert_eq!(e.amount_cents, Some(11008));
        assert_eq!(e.amount_label, "Gesamtbetrag");
        assert_eq!(e.due_date.as_deref(), Some("2025-11-17"));
        assert_eq!(e.iban, "DE89 3704 0044 0532 0130 00");
        assert_eq!(e.invoice_number, "RE-2025-00481");
        assert_eq!(e.customer_number, "4711-0815");
    }

    #[test]
    fn due_in_days_and_bad_iban() {
        let e = extract("Rechnung\nBetrag: 49,90 EUR\nZahlbar innerhalb von 14 Tagen. IBAN DE00 1234 5678 9012 3456 78", Some("2025-03-01"));
        assert_eq!(e.due_date.as_deref(), Some("2025-03-15"));
        assert_eq!(e.iban, "");
        assert_eq!(e.amount_cents, Some(4990));
    }

    #[test]
    fn contract() {
        let text = "Ihr Mobilfunkvertrag\nVertragsnummer: MF-99812\nVertragsbeginn: 15.03.2024\nMindestlaufzeit 24 Monate. \
                    Der Vertrag verlängert sich danach um jeweils 12 Monate, wenn er nicht mit einer Frist von drei Monaten gekündigt wird.\n\
                    Monatsbeitrag 29,99 €";
        let e = extract(text, None);
        assert_eq!(e.kind, "contract");
        assert_eq!(e.contract_number, "MF-99812");
        assert_eq!(e.start_date.as_deref(), Some("2024-03-15"));
        assert_eq!(e.term_months, Some(24));
        assert_eq!(e.renewal_months, Some(12));
        assert_eq!((e.notice_value, e.notice_unit.as_str()), (Some(3), "months"));
        assert_eq!(e.amount_cents, Some(2999));
        assert!(e.contract_sure);
        // Rechnung zum Vertrag, Kündigungsbestätigung, bloße Erwähnung: nicht sicher
        assert!(!extract("Ihr Mobilfunkvertrag\nRechnung Nr. 4711\nVertragsnummer: MF-99812\nMindestlaufzeit 24 Monate\nKündigungsfrist 3 Monate\nGesamtbetrag 29,99 €", None).contract_sure);
        assert!(!extract("Kündigungsbestätigung\nIhr Mobilfunkvertrag\nVertragsnummer: MF-99812\nIhr Vertrag endet am 31.03.2027.\nMindestlaufzeit 24 Monate", None).contract_sure);
        assert!(!extract("Sehr geehrte Kundin,\nwir informieren Sie über neue Tarife. Mindestlaufzeit 24 Monate, Kündigungsfrist 1 Monat.", None).contract_sure);
        // Vertragsurkunde
        assert!(extract("Mietvertrag\nzwischen Herrn A. Vermieter und Frau B. Mieterin\n§ 1 Mietbeginn: 01.02.2025\nDas Mietverhältnis läuft auf unbestimmte Zeit. Kündigungsfrist 3 Monate.\nMiete monatlich 850,00 €", None).contract_sure);
        let open = extract("Laufzeit: 1 Jahr, danach auf unbestimmte Zeit. Kündigungsfrist: 1 Monat", None);
        assert_eq!(open.term_months, Some(12));
        assert!(open.renewal_open);
        assert_eq!(open.notice_value, Some(1));
    }

    #[test]
    fn insurance() {
        let text = "Allianz Versicherungs-AG\nBeitragsrechnung 2027\nVersicherungsschein-Nr. AS-7712-33\nPrivathaftpflicht\n\
                    Hauptfälligkeit: 01.04.\nJahresbeitrag 64,20 €";
        let e = extract(text, Some("2027-02-20"));
        assert_eq!(e.kind, "contract");
        assert_eq!(e.category, "versicherung");
        assert_eq!(e.main_due, "04-01");
        assert_eq!(e.contract_number, "AS-7712-33");
        assert_eq!(crate::contracts::guess_category("Telekom Mobilfunk Handy Rechnung, optional Handyversicherung"), "mobilfunk");
        assert_eq!(crate::contracts::guess_category("HUK-COBURG Kfz-Haftpflicht"), "versicherung");
        assert_eq!(crate::contracts::guess_category("Stadtwerke Strom Abschlag"), "strom-gas");
        assert!(crate::contracts::is_statutory_health("AOK Bayern Ihre Krankenkasse"));
        assert!(!crate::contracts::is_statutory_health("Debeka private Krankenversicherung"));
    }

    #[test]
    fn nothing() {
        assert!(extract("Liebe Oma, danke für das Paket!", None).is_empty());
    }

    #[test]
    fn ablaufdaten() {
        let id = "BUNDESREPUBLIK DEUTSCHLAND\nPERSONALAUSWEIS / IDENTITY CARD / CARTE D'IDENTITÉ\nName MUSTERMANN\nGültig bis / Date of expiry / Date d'expiration\n21.04.2031";
        assert_eq!(super::expiry(id).map(|(k, d)| (k, d.to_string())), Some(("id_card", "2031-04-21".into())));
        let pass = "REISEPASS PASSPORT PASSEPORT\nP<DEUMUSTERMANN<<ERIKA<<<<<<<<<<<<<<<<<<<<<<\nC01X00T478D<<6408125F2702283<<<<<<<<<<<<<<<4";
        assert_eq!(super::expiry(pass).map(|(k, d)| (k, d.to_string())), Some(("passport", "2027-02-28".into())));
        let hu = "Untersuchungsbericht Hauptuntersuchung nach § 29 StVZO\nErgebnis: ohne Mängel\nNächste HU: 05/2027";
        assert_eq!(super::expiry(hu).map(|(k, d)| (k, d.to_string())), Some(("tuev", "2027-05-31".into())));
        // Erwähnt nur den Ausweis bzw. ein Passfoto, ohne Ausweisfeld: nichts
        assert_eq!(super::expiry("Bitte senden Sie uns eine Kopie Ihres Personalausweises bis zum 15.01.2027."), None);
        assert_eq!(super::expiry("Passport photo service – Angebot gültig bis 30.12.2026"), None);
    }
}
