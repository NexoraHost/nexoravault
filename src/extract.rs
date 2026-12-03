//! Erkennt wichtige Angaben im Text eines Dokuments – ohne KI, mit Regeln:
//! Betrag, Fälligkeit, IBAN, Rechnungs-, Kunden- und Vertragsnummer, Laufzeit,
//! Kündigungsfrist und Verlängerung. Läuft in Millisekunden, auch auf dem kleinsten NAS.

use crate::process::find_date;
use chrono::NaiveDate;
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

const AMOUNT: &str = r"(?:€|EUR)?\s?(\d{1,3}(?:[.\u{a0} ]\d{3})+(?:[.,]\d{2})|\d+[.,]\d{2})(?:\s?(?:€|EUR|Euro))?";

fn find_amount(text: &str) -> Option<(i64, String)> {
    static KEY: OnceLock<Regex> = OnceLock::new();
    static AMT: OnceLock<Regex> = OnceLock::new();
    static CUR: OnceLock<Regex> = OnceLock::new();
    // Je weiter vorne, desto eindeutiger
    const LABELS: [(&str, &str); 14] = [
        ("zu zahlen", "Zu zahlen"),
        ("zahlbetrag", "Zahlbetrag"),
        ("rechnungsbetrag", "Rechnungsbetrag"),
        ("gesamtbetrag", "Gesamtbetrag"),
        ("endbetrag", "Endbetrag"),
        ("rechnungssumme", "Rechnungssumme"),
        ("gesamtsumme", "Gesamtsumme"),
        ("bruttobetrag", "Bruttobetrag"),
        ("abschlag", "Abschlag"),
        ("monatsbeitrag", "Monatsbeitrag"),
        ("beitrag", "Beitrag"),
        ("total", "Gesamt"),
        ("gesamt", "Gesamt"),
        ("summe", "Summe"),
    ];
    let key = re(&KEY, r"(?i)zu zahlen(?:der betrag)?|zahlbetrag|rechnungsbetrag|gesamtbetrag|endbetrag|rechnungssumme|gesamtsumme|bruttobetrag|summe brutto|abschlag(?:sbetrag)?|monatsbeitrag|beitrag|total|gesamt|summe");
    let amt = re(&AMT, AMOUNT);
    let mut best: Option<(usize, usize, i64, &str)> = None; // (Rang, Position, Betrag, Name)
    for m in key.find_iter(text) {
        let found = m.as_str().to_lowercase();
        let Some(rank) = LABELS.iter().position(|(k, _)| found.starts_with(k)) else { continue };
        // Betrag direkt dahinter (gleiche oder nächste Zeile)
        let rest = &text[m.end()..];
        let end = rest.char_indices().nth(80).map_or(rest.len(), |(i, _)| i);
        let window = &rest[..end];
        let window = window.split("\n\n").next().unwrap_or(window);
        let Some(a) = amt.captures(window) else { continue };
        let Some(cents) = parse_amount(&a[1]) else { continue };
        // Gleicher Rang: das spätere Vorkommen gewinnt (Summen stehen unten)
        if best.is_none_or(|(r, ..)| rank <= r) {
            best = Some((rank, m.start(), cents, LABELS[rank].1));
        }
    }
    if let Some((_, _, cents, label)) = best {
        return Some((cents, label.to_string()));
    }
    // Sonst: größter Betrag mit Währungszeichen
    let cur = re(&CUR, r"(?:€|EUR)\s?(\d{1,3}(?:[.\u{a0} ]\d{3})*[.,]\d{2})|(\d{1,3}(?:[.\u{a0} ]\d{3})*[.,]\d{2})\s?(?:€|EUR|Euro)\b");
    cur.captures_iter(text).filter_map(|c| parse_amount(c.get(1).or(c.get(2))?.as_str())).max().map(|c| (c, String::new()))
}

fn find_due(text: &str, doc_date: Option<&str>) -> Option<String> {
    static DUE: OnceLock<Regex> = OnceLock::new();
    static DAYS: OnceLock<Regex> = OnceLock::new();
    let due = re(&DUE, r"(?i)zahlbar\s+(?:bis|zum)|f[äa]llig(?:keit)?(?:\s+(?:am|zum|bis))?|zahlungsziel|sp[äa]testens\s+(?:am|bis)|bis\s+(?:sp[äa]testens\s+)?zum|abbuchung\s+(?:am|erfolgt am)|einzug\s+am|wird\s+am");
    for m in due.find_iter(text) {
        let rest = &text[m.end()..];
        let end = rest.char_indices().nth(40).map_or(rest.len(), |(i, _)| i);
        if let Some(d) = find_date(&rest[..end]) {
            return Some(d);
        }
    }
    let days = re(&DAYS, r"(?i)(?:zahlbar|zahlung)\s+innerhalb\s+(?:von\s+)?(\d{1,3})\s+tage");
    let base = doc_date.and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())?;
    let n: i64 = days.captures(text)?[1].parse().ok()?;
    Some((base + chrono::Duration::days(n)).format("%Y-%m-%d").to_string())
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
    let r = re(&IBAN, r"\b([A-Z]{2}\d{2}(?: ?[A-Z0-9]{4}){2,7}(?: ?[A-Z0-9]{1,4})?)\b");
    for c in r.captures_iter(text) {
        let compact: String = c[1].chars().filter(|c| !c.is_whitespace()).collect();
        // Zu lang gegriffen? Für DE auf 22 Zeichen kürzen und prüfen
        let candidates = [compact.clone(), compact.chars().take(22).collect()];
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
    let text = &text[..end];
    let mut e = Extracted::default();
    if let Some((cents, label)) = find_amount(text) {
        e.amount_cents = Some(cents);
        e.amount_label = label;
    }
    e.due_date = find_due(text, doc_date);
    e.iban = find_iban(text);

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
    e.renewal_open = e.renewal_months.is_none() && open.is_match(text);

    let head: String = text.chars().take(3000).collect::<String>().to_lowercase();
    e.kind = if e.notice_value.is_some() || e.term_months.is_some() || e.renewal_months.is_some() {
        "contract".into()
    } else if e.amount_cents.is_some() && (head.contains("rechnung") || head.contains("invoice") || e.invoice_number.len() > 0) {
        "invoice".into()
    } else {
        String::new()
    };
    e
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let open = extract("Laufzeit: 1 Jahr, danach auf unbestimmte Zeit. Kündigungsfrist: 1 Monat", None);
        assert_eq!(open.term_months, Some(12));
        assert!(open.renewal_open);
        assert_eq!(open.notice_value, Some(1));
    }

    #[test]
    fn nothing() {
        assert!(extract("Liebe Oma, danke für das Paket!", None).is_empty());
    }
}
