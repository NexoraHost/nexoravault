//! Daten in Dokumenten: In fast jedem Brief stehen mehrere (Briefdatum, Leistungszeitraum,
//! Fälligkeit, „Kunde seit“, Geburtsdatum …). Statt einfach das erste zu nehmen, bekommt jedes
//! Datum Punkte nach seiner Umgebung – Beschriftung davor, Stellung im Brief, Zeitraum oder
//! nicht, Zukunft oder Vergangenheit. So werden Ausstellungsdatum und Frist getrennt erkannt,
//! auch relative Fristen („innerhalb von 14 Tagen“, „binnen eines Monats nach Bekanntgabe“).

use chrono::{Datelike, Months, NaiveDate};
use regex::Regex;
use std::sync::OnceLock;

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("Regex"))
}

/// Ein gefundenes Datum mit Fundstelle (Byte-Positionen im Text)
#[derive(Debug, Clone)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub date: NaiveDate,
}

fn today() -> NaiveDate {
    chrono::Local::now().date_naive()
}

/// Alle plausiblen Daten im Text: 31.12.2024, 31.12.24, 31/12/2024, 31. Dezember 2024,
/// 31. Dez. 2024, 2024-12-31. Jahre von 1990 bis nächstes Jahr.
pub fn spans(text: &str) -> Vec<Span> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let r = re(
        &RE,
        r"(?i)\b(?:(\d{1,2})\s?[./]\s?(\d{1,2})\s?[./]\s?(\d{4}|\d{2})|(\d{1,2})\.?\s?(jan(?:uar)?|feb(?:ruar)?|märz|mär|maerz|mrz|apr(?:il)?|mai|juni?|juli?|june|july|may|march|oct(?:ober)?|dec(?:ember)?|aug(?:ust)?|sept?(?:ember)?|okt(?:ober)?|nov(?:ember)?|dez(?:ember)?)\.?\s+(\d{4})|(\d{4})-(\d{2})-(\d{2}))\b",
    );
    let max_year = today().year() + 1;
    let mut out = Vec::new();
    for c in r.captures_iter(text) {
        let whole = c.get(0).expect("Treffer");
        let parsed: Option<(u32, u32, i32)> = if let (Some(d), Some(m), Some(y)) = (c.get(1), c.get(2), c.get(3)) {
            let y: Option<i32> = y.as_str().parse().ok();
            // Zweistellige Jahre: 24 → 2024, 98 → 1998
            let y = y.map(|y| if y >= 100 { y } else if 2000 + y <= max_year { 2000 + y } else { 1900 + y });
            (|| Some((d.as_str().parse().ok()?, m.as_str().parse().ok()?, y?)))()
        } else if let (Some(d), Some(m), Some(y)) = (c.get(4), c.get(5), c.get(6)) {
            let m = m.as_str().to_lowercase();
            let month = if m.starts_with("mär") || m.starts_with("mae") || m.starts_with("mrz") {
                3
            } else {
                match m.get(..3).unwrap_or("") {
                    "jan" => 1,
                    "feb" => 2,
                    "apr" => 4,
                    "mai" => 5,
                    "jun" => 6,
                    "jul" => 7,
                    "aug" => 8,
                    "sep" => 9,
                    "okt" | "oct" => 10,
                    "may" => 5,
                    "mar" => 3,
                    "nov" => 11,
                    _ => 12,
                }
            };
            (|| Some((d.as_str().parse().ok()?, month, y.as_str().parse().ok()?)))()
        } else if let (Some(y), Some(m), Some(d)) = (c.get(7), c.get(8), c.get(9)) {
            (|| Some((d.as_str().parse().ok()?, m.as_str().parse().ok()?, y.as_str().parse().ok()?)))()
        } else {
            None
        };
        let Some((d, m, y)) = parsed else { continue };
        if !(1990..=max_year).contains(&y) {
            continue;
        }
        if let Some(date) = NaiveDate::from_ymd_opt(y, m, d) {
            out.push(Span { start: whole.start(), end: whole.end(), date });
        }
    }
    out
}

/// Erstes Datum (für kurze Ausschnitte direkt hinter einer Beschriftung)
pub fn first(text: &str) -> Option<String> {
    spans(text).first().map(|s| fmt(s.date))
}

fn fmt(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

/// Text vor dem Datum: der Rest der eigenen Zeile, und wenn die fast leer ist (Beschriftung
/// steht in der Zeile darüber oder links in einer Tabelle), auch die vorige Zeile.
fn before(text: &str, start: usize) -> String {
    let head = &text[..start];
    let line_start = head.rfind('\n').map_or(0, |i| i + 1);
    let same = &head[line_start..];
    let mut out = same.to_string();
    if same.trim().chars().filter(|c| c.is_alphabetic()).count() < 3 && line_start > 0 {
        let prev_end = line_start - 1;
        let prev_start = head[..prev_end].rfind('\n').map_or(0, |i| i + 1);
        out = format!("{} {}", &head[prev_start..prev_end], same);
    }
    // Nur die letzten ~60 Zeichen zählen
    let cut = out.char_indices().rev().nth(60).map_or(0, |(i, _)| i);
    out[cut..].to_lowercase()
}

fn after(text: &str, end: usize) -> String {
    let tail = &text[end..];
    let line_end = tail.find('\n').unwrap_or(tail.len());
    tail[..line_end].chars().take(40).collect::<String>().to_lowercase()
}

/// Gehört das Datum zu einem Zeitraum („01.01.2025 – 31.12.2025“, „vom … bis …“)?
fn in_range(text: &str, s: &Span, all: &[Span]) -> bool {
    all.iter().any(|o| {
        if o.start == s.start {
            return false;
        }
        let (a, b) = if o.start < s.start { (o.end, s.start) } else { (s.end, o.start) };
        if b < a || b - a > 8 {
            return false;
        }
        let between = text[a..b].trim().to_lowercase();
        ["-", "–", "—", "bis", "bis zum", "bis einschl.", "/"].contains(&between.as_str())
    })
}

// ---------------------------------------------------------------- Ausstellungsdatum

/// Datum, an dem das Dokument ausgestellt wurde (Brief-/Rechnungsdatum). Ohne Treffer im Text
/// das Datum im Dateinamen („2026 10 15 Scan“, „Scan_20261015“).
pub fn issue_date(text: &str, file_name: &str) -> Option<String> {
    let end = text.char_indices().nth(30_000).map_or(text.len(), |(i, _)| i);
    let text = crate::ocrfix::clean(&text[..end]);
    let text = text.as_ref();
    best_issue(text).map(|(d, _)| fmt(d)).or_else(|| from_name(file_name))
}

fn best_issue(text: &str) -> Option<(NaiveDate, i32)> {
    static STRONG: OnceLock<Regex> = OnceLock::new();
    static VOM: OnceLock<Regex> = OnceLock::new();
    static CITY: OnceLock<Regex> = OnceLock::new();
    static NEG: OnceLock<Regex> = OnceLock::new();
    static WEAK_NEG: OnceLock<Regex> = OnceLock::new();
    // Beschriftung direkt vor dem Datum (am Ende des Textes davor)
    let strong = re(
        &STRONG,
        r"(?:rechnungsdatum(?:\s*/\s*lieferdatum)?|neuer\s+kontostand(?:\s+(?:vom|am))?|belegdatum|ausstellungsdatum|ausgestellt am|bescheiddatum|briefdatum|schreiben vom|erstellt am|druckdatum|datum der rechnung|invoice date|^datum|\sdatum|^date|\sdate)\s*[:.]?\s*(?:den\s+)?$",
    );
    let vom = re(&VOM, r"(?:rechnung|gutschrift|mahnung|bescheid|schreiben|brief|angebot|auftrag|bestellung|abrechnung)\s+(?:nr\.?\s*\S+\s+)?vom\s*$");
    // „Musterstadt, 15.10.2026“ / „Berlin, den 3. März 2025“
    let city = re(&CITY, r"(?:^|\s)[a-zäöüß][a-zäöüß.\- ]{1,30},\s*(?:den\s+)?$");
    // Beschriftungen, die gerade NICHT das Ausstellungsdatum meinen
    let neg = re(
        &NEG,
        r"(?:f[äa]llig|zahlbar|zahlungsziel|sp[äa]testens|bis\s*(?:zum)?|abbuchung|abgebucht|einzug|lastschrift|alter\s+kontostand(?:\s+(?:vom|am))?|leistungszeitraum|abrechnungszeitraum|zeitraum|lieferdatum|leistungsdatum|geliefert|geburtsdatum|geboren|geb\.|kunde seit|kundin seit|mitglied seit|seit|g[üu]ltig|vertragsbeginn|versicherungsbeginn|beginn|ende|ablauf|laufzeit|ab dem|ab|zum|k[üu]ndigung|termin|frist|vom)(?:\s+(?:am|zum|bis|ab|seit|vom|per))?\s*[:.]?\s*(?:den\s+)?(?:\d{1,2}\.\s*)?$",
    );
    let weak_neg = re(&WEAK_NEG, r"(?:bestellung|auftrag|lieferung|zahlung|überweisung|eingang)");
    let all = spans(text);
    let lines_total = text.lines().count().max(1);
    let today = today();
    let mut best: Option<(NaiveDate, i32, usize)> = None;
    for s in &all {
        let b = before(text, s.start);
        let a = after(text, s.end);
        let line_no = text[..s.start].matches('\n').count();
        let mut score = 0i32;
        if strong.is_match(&b) {
            score += 60;
        } else if vom.is_match(&b) {
            score += 45;
        } else if city.is_match(&b) {
            score += 50;
        } else if neg.is_match(&b) {
            score -= 50;
        } else if weak_neg.is_match(&b) {
            score -= 10;
        }
        // Datum allein in einer Zeile im Briefkopf: typisch für das Briefdatum
        let line_start = text[..s.start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = text[s.end..].find('\n').map_or(text.len(), |i| s.end + i);
        if text[line_start..line_end].trim().len() == s.end - s.start && line_no < 30 {
            score += 20;
        }
        // Weiter oben = wahrscheinlicher (Briefkopf), Fußzeile unwahrscheinlich
        if line_no < 30 {
            score += 10 - (line_no as i32 / 3);
        } else if line_no * 10 > lines_total * 9 {
            score -= 5;
        }
        if in_range(text, s, &all) {
            score -= 45;
        }
        // „15.10.2026 bis 31.10.2026“ – auch nach dem Datum prüfen
        if a.trim_start().starts_with("bis") || a.trim_start().starts_with('-') || a.trim_start().starts_with('–') {
            score -= 20;
        }
        // Ausgestellt wird nicht in der Zukunft
        if s.date > today + chrono::Duration::days(3) {
            score -= 40;
        }
        // Sehr alte Daten (Geburtstage, „seit 1998“) sind selten das Briefdatum
        if s.date < today - chrono::Duration::days(365 * 15) {
            score -= 15;
        }
        if best.is_none_or(|(_, bs, _)| score > bs) {
            best = Some((s.date, score, s.start));
        }
    }
    best.filter(|(_, s, _)| *s > -30).map(|(d, s, _)| (d, s))
}

/// Datum im Dateinamen, wie es Scanner und Handy-Apps vergeben
pub fn from_name(name: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let r = re(&RE, r"(?:^|\D)((?:19|20)\d{2})[ ._-]?(\d{2})[ ._-]?(\d{2})(?:\D|$)");
    let max_year = today().year() + 1;
    for c in r.captures_iter(name) {
        let (Ok(y), Ok(m), Ok(d)) = (c[1].parse::<i32>(), c[2].parse::<u32>(), c[3].parse::<u32>()) else { continue };
        if (1990..=max_year).contains(&y) {
            if let Some(date) = NaiveDate::from_ymd_opt(y, m, d) {
                return Some(fmt(date));
            }
        }
    }
    first(name)
}

// ---------------------------------------------------------------- Frist

/// Was für eine Frist: payment (zahlen), debit (wird abgebucht), objection (Einspruch/
/// Widerspruch), reply (Antwort/Unterlagen einreichen)
#[derive(Debug, Clone, PartialEq)]
pub struct Due {
    pub date: String,
    pub kind: &'static str,
}

/// Frist im Dokument: fester Termin mit passender Beschriftung, sonst relativ zum
/// Ausstellungsdatum („zahlbar innerhalb von 14 Tagen“, „Einspruch binnen eines Monats“).
pub fn due(text: &str, issue: Option<&str>) -> Option<Due> {
    let end = text.char_indices().nth(60_000).map_or(text.len(), |(i, _)| i);
    let text = &text[..end];
    let issue = issue.and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());

    // Beschriftung → (Art, Punkte). Je eindeutiger, desto mehr Punkte.
    const LABELS: &[(&str, &str, i32)] = &[
        (r"f[äa]lligkeitsdatum|f[äa]llig\s+(?:am|zum|bis)|zahlbar\s+(?:bis|zum|am)|zahlungsziel|zahlungsfrist|bitte\s+(?:überweisen|zahlen)\s+sie[^.\n]{0,60}bis\s*(?:zum)?|zu\s+zahlen\s+bis|f[äa]llig", "payment", 60),
        (r"(?:einspruch|widerspruch|klage)[^.\n]{0,80}?bis\s*(?:zum)?|einspruchsfrist|widerspruchsfrist", "objection", 60),
        (r"(?:buchen|ziehen)\s+wir\b[^.\n]{0,40}?(?:am|zum)|wir\s+(?:buchen|ziehen)\b[^.\n]{0,40}?(?:am|zum)|abbuchung\s+(?:am|erfolgt\s+am|zum)|wird\s+(?:am|zum)|einzug\s+(?:am|zum)|lastschrifteinzug\s+(?:am|zum)|abgebucht\s+(?:am|zum)|belasten\s+(?:wir\s+)?(?:ihr\s+konto\s+)?(?:am|zum)", "debit", 50),
        (r"(?:einreichen|zurücksenden|zurückschicken|vorlegen|nachreichen|antworten|rückmeldung|melden\s+sie\s+sich|mitteilen|bestätigen|unterlagen)[^.\n]{0,40}?bis\s*(?:zum|spätestens)?|bis\s+(?:spätestens\s+)?zum|sp[äa]testens\s+(?:am|bis(?:\s+zum)?)|bis\s+sp[äa]testens|frist(?:ende)?(?:\s+bis)?|bis\s+zum", "reply", 40),
    ];
    static RES: OnceLock<Vec<(Regex, &'static str, i32)>> = OnceLock::new();
    let res = RES.get_or_init(|| LABELS.iter().map(|(p, k, s)| (Regex::new(&format!(r"(?i)(?:{p})(?:\s+(?:zum|am|spätestens|spätestens\s+zum|spätestens\s+am))?\s*[:.]?\s*(?:den\s+)?$")).expect("Regex"), *k, *s)).collect());
    static NEG: OnceLock<Regex> = OnceLock::new();
    let neg = re(&NEG, r"(?i)leistungszeitraum|abrechnungszeitraum|zeitraum|g[üu]ltig|laufzeit|vertragsende|kunde seit|geburt");

    let all = spans(text);
    let mut best: Option<(i32, Due)> = None;
    for s in &all {
        let b = before(text, s.start);
        let Some((_, kind, base)) = res.iter().find(|(r, ..)| r.is_match(&b)) else { continue };
        let mut score = *base;
        if neg.is_match(&b) || in_range(text, s, &all) {
            score -= 40;
        }
        // Eine Frist liegt nach dem Ausstellungsdatum (und nicht Jahre später)
        if let Some(i) = issue {
            if s.date < i {
                score -= 60;
            } else if s.date > i.checked_add_months(Months::new(24)).unwrap_or(i) {
                score -= 20;
            }
        }
        if score <= 0 {
            continue;
        }
        if best.as_ref().is_none_or(|(bs, _)| score > *bs) {
            best = Some((score, Due { date: fmt(s.date), kind }));
        }
    }
    if let Some((_, d)) = best {
        return Some(d);
    }
    relative(text, issue?)
}

/// „zahlbar innerhalb von 14 Tagen“, „Zahlungsziel: 30 Tage netto“, „sofort fällig“,
/// „Einspruch innerhalb eines Monats nach Bekanntgabe“
fn relative(text: &str, issue: NaiveDate) -> Option<Due> {
    static PAY: OnceLock<Regex> = OnceLock::new();
    static NET: OnceLock<Regex> = OnceLock::new();
    static NOW: OnceLock<Regex> = OnceLock::new();
    static OBJ: OnceLock<Regex> = OnceLock::new();
    let n = r"(\d{1,3}|einer?|eines|zwei|drei|vier|sechs|sieben|zehn|vierzehn|einundzwanzig|dreißig|dreissig)";
    let pay = re(&PAY, &format!(r"(?i)(?:zahlbar|zahlung|zu\s+zahlen|überweisen|begleichen)[^.\n]{{0,40}}?(?:innerhalb|binnen)\s+(?:von\s+)?{n}\s+(tag|woche|monat)"));
    let net = re(&NET, r"(?i)(?:zahlungsziel|zahlungsbedingungen?)\s*[:.]?\s*(\d{1,3})\s*tage|(\d{1,3})\s*tage\s+(?:netto|ohne\s+abzug)");
    let now = re(&NOW, r"(?i)sofort\s+(?:fällig|zahlbar|ohne\s+abzug)|zahlbar\s+sofort|fällig\s+sofort");
    let obj = re(&OBJ, &format!(r"(?i)(?:einspruch|widerspruch|klage)[\s\S]{{0,160}}?(?:innerhalb|binnen)\s+(?:von\s+)?{n}\s+(tag|woche|monat)"));
    let count = |w: &str| -> Option<u32> {
        if let Ok(v) = w.parse() {
            return Some(v);
        }
        Some(match w.to_lowercase().as_str() {
            "ein" | "eine" | "einer" | "eines" => 1,
            "zwei" => 2,
            "drei" => 3,
            "vier" => 4,
            "sechs" => 6,
            "sieben" => 7,
            "zehn" => 10,
            "vierzehn" => 14,
            "einundzwanzig" => 21,
            "dreißig" | "dreissig" => 30,
            _ => return None,
        })
    };
    let add = |v: u32, unit: &str, base: NaiveDate| -> Option<NaiveDate> {
        let u = unit.to_lowercase();
        if u.starts_with("tag") {
            base.checked_add_days(chrono::Days::new(v as u64))
        } else if u.starts_with("woche") {
            base.checked_add_days(chrono::Days::new(v as u64 * 7))
        } else {
            base.checked_add_months(Months::new(v))
        }
    };
    // Behörden: Frist beginnt mit der Bekanntgabe – seit 2025 gilt ein Brief am vierten Tag
    // nach Aufgabe zur Post als bekannt gegeben (§ 122 AO, § 41 VwVfG)
    if let Some(c) = obj.captures(text) {
        let v = count(&c[1])?;
        let rest: String = text[c.get(0).expect("Treffer").end()..].chars().take(80).collect::<String>().to_lowercase();
        let announced = ["bekanntgabe", "zugang", "zustellung"].iter().any(|w| rest.contains(w));
        let base = if announced { issue + chrono::Duration::days(4) } else { issue };
        return add(v, &c[2], base).filter(|d| *d > issue).map(|d| Due { date: fmt(d), kind: "objection" });
    }
    if let Some(c) = pay.captures(text) {
        let v = count(&c[1])?;
        return add(v, &c[2], issue).map(|d| Due { date: fmt(d), kind: "payment" });
    }
    if let Some(c) = net.captures(text) {
        let v: u32 = c.get(1).or(c.get(2))?.as_str().parse().ok()?;
        return (1..=120).contains(&v).then(|| Due { date: fmt(issue + chrono::Duration::days(v as i64)), kind: "payment" });
    }
    if now.is_match(text) {
        return Some(Due { date: fmt(issue), kind: "payment" });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(t: &str) -> Option<String> {
        issue_date(t, "")
    }

    #[test]
    fn issue_dates() {
        // Beschriftet schlägt alles davor
        assert_eq!(issue("Kunde seit 01.01.2010\nRechnungsdatum: 07.01.2024").as_deref(), Some("2024-01-07"));
        assert_eq!(issue("Rechnung vom 03.11.2025, fällig 17.11.2025").as_deref(), Some("2025-11-03"));
        // Ort, Datum im Briefkopf
        assert_eq!(issue("Berlin, 1. März 2024").as_deref(), Some("2024-03-01"));
        assert_eq!(issue("Düsseldorf, 15.10.26").as_deref(), Some("2026-10-15"));
        assert_eq!(issue("Musterstadt, den 4. Dez 2025").as_deref(), Some("2025-12-04"));
        // Leistungszeitraum oben, Briefdatum darunter
        let t = "Stadtwerke Musterstadt GmbH\nAbrechnungszeitraum 01.01.2025 - 31.12.2025\nKundennummer 4711\nMusterstadt, 14.01.2026\nJahresabrechnung\nZahlbar bis 28.01.2026";
        assert_eq!(issue(t).as_deref(), Some("2026-01-14"));
        // Tabelle: Beschriftung eine Zeile darüber
        let t = "Kundennummer\n4711\nDatum\n03.02.2025\nFällig am\n17.02.2025";
        assert_eq!(issue(t).as_deref(), Some("2025-02-03"));
        // Geburtsdatum und Vertragsbeginn sind nicht das Briefdatum
        let t = "Versicherte Person: Paul Muster, geb. 12.05.1980\nVersicherungsbeginn: 01.01.2027\nIhr Nachtrag\n02.12.2026";
        assert_eq!(issue(t).as_deref(), Some("2026-12-02"));
        // Nur Zeitraum und Fälligkeit, kein Briefdatum → Dateiname
        assert_eq!(issue_date("Leistungszeitraum 01.10.2026 - 31.10.2026\nFällig am 15.11.2026", "Scan_20261102").as_deref(), Some("2026-11-02"));
        assert_eq!(issue("kein Datum"), None);
        assert_eq!(first("am 3. Okt. 2025 erhalten").as_deref(), Some("2025-10-03"));
        assert_eq!(issue("Datum 05/11/2024").as_deref(), Some("2024-11-05"));
        assert_eq!(issue("Stand 2023-07-15").as_deref(), Some("2023-07-15"));
        // Umlaut genau an der Schnittgrenze darf nicht abstürzen
        let tricky = format!("{}ä 01.02.2024", "x".repeat(29_999));
        assert_eq!(issue(&tricky), None);
        assert_eq!(from_name("2026 10 15 Scan").as_deref(), Some("2026-10-15"));
        assert_eq!(from_name("2026-10-15_Rechnung").as_deref(), Some("2026-10-15"));
        assert_eq!(from_name("Brief 15.10.2026").as_deref(), Some("2026-10-15"));
        assert_eq!(from_name("IMG_4711"), None);
        assert_eq!(issue("Kundennr. 12.34.5678 und 31.02.2024"), None);
    }

    #[test]
    fn due_dates() {
        let d = |t: &str, i: &str| due(t, Some(i)).map(|d| (d.date, d.kind));
        // Fester Termin
        assert_eq!(d("Rechnungsdatum 03.11.2025\nZahlbar bis 17.11.2025", "2025-11-03"), Some(("2025-11-17".into(), "payment")));
        assert_eq!(d("Bitte überweisen Sie den Betrag bis zum 28.01.2024 auf unser Konto", "2024-01-14"), Some(("2024-01-28".into(), "payment")));
        // Zeitraum-Ende ist keine Frist, auch wenn „bis“ davor steht
        assert_eq!(d("Leistungszeitraum 01.10.2025 bis 31.10.2025\nFällig am 14.11.2025", "2025-11-01"), Some(("2025-11-14".into(), "payment")));
        // Lastschrift
        assert_eq!(d("Der Betrag wird am 05.12.2025 von Ihrem Konto abgebucht", "2025-11-20"), Some(("2025-12-05".into(), "debit")));
        // Frist vor dem Briefdatum ist keine (alte Rechnung im Text erwähnt)
        assert_eq!(d("Ihre Rechnung war fällig am 01.10.2025.\nZahlen Sie bitte spätestens bis 30.11.2025", "2025-11-15"), Some(("2025-11-30".into(), "reply")));
        // Relativ
        assert_eq!(d("Zahlbar innerhalb von 14 Tagen ohne Abzug", "2025-11-03"), Some(("2025-11-17".into(), "payment")));
        assert_eq!(d("Zahlungsziel: 30 Tage netto", "2025-11-03"), Some(("2025-12-03".into(), "payment")));
        assert_eq!(d("Der Betrag ist sofort fällig.", "2025-11-03"), Some(("2025-11-03".into(), "payment")));
        // Behörde: Einspruch binnen eines Monats nach Bekanntgabe (Bekanntgabe = 4. Tag)
        assert_eq!(d("Gegen diesen Bescheid ist der Einspruch gegeben. Er ist innerhalb eines Monats nach Bekanntgabe einzulegen.", "2025-11-03"), Some(("2025-12-07".into(), "objection")));
        assert_eq!(d("Sie können bis zum 15.12.2025 Widerspruch einlegen", "2025-11-03"), Some(("2025-12-15".into(), "reply")));
        assert_eq!(d("Rechnung ohne Frist", "2025-11-03"), None);
        assert_eq!(d("Gesamtbetrag 278,69 EUR\n\nZahlbar bis zum 28.01.2024", "2024-01-25"), Some(("2024-01-28".into(), "payment")));
        assert_eq!(d("fällig spätestens am 10.02.2024", "2024-01-25"), Some(("2024-02-10".into(), "payment")));
    }
}
