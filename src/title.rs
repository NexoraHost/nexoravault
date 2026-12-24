//! Automatische Titel: Aus „Scan 2026-12-01“, „IMG_4711“ oder „Rechnung_0045123987“ wird ein
//! Titel, den ein Mensch vergeben hätte – „Vodafone – Rechnung Dezember 2026“,
//! „Finanzamt Musterstadt – Einkommensteuerbescheid 2025“. Ohne KI, nur mit Regeln:
//!
//! 1. Betreffzeile finden (ausdrücklich „Betreff:“ oder die Überschrift über dem Text)
//! 2. aufräumen: „Ihre“, Nummern, „vom 02.12.2026“, Paragrafen, Seitenangaben weg
//! 3. Zeitraum ergänzen, wo er hingehört (Rechnungen, Abrechnungen, Lohn, Kontoauszüge)
//! 4. Absender kurz davor („Allianz Versicherungs-AG“ → „Allianz“)
//!
//! Ersetzt werden nur nichtssagende Titel (siehe [`is_weak`]) – nie ein Titel, den jemand
//! selbst vergeben hat, und nie ein aussagekräftiger Dateiname.

use crate::extract::Extracted;
use chrono::{Datelike, NaiveDate};
use regex::Regex;
use std::sync::OnceLock;

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("Regex"))
}

const MONTHS: [&str; 12] = ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"];

/// Höchstlänge des ganzen Titels (Zeichen)
const MAX: usize = 80;

/// Mehr von einem Absendernamen bzw. einer Betreffzeile (Zeichen) wird nicht angesehen
const MAX_NAME: usize = 200;
const MAX_SUBJECT: usize = 400;

pub struct Input<'a> {
    pub text: &'a str,
    /// Absender (zugeordneter Absender oder erkannter Name)
    pub sender: Option<&'a str>,
    /// Dokumentart (Name), z. B. „Rechnung“
    pub doc_type: Option<&'a str>,
    /// Ausstellungsdatum, „YYYY-MM-DD“
    pub date: Option<&'a str>,
    pub ex: &'a Extracted,
    /// Eigene Namen (Bereich, Nutzer): Empfänger, nie Absender
    pub own: &'a [String],
}

/// Wörter, die etwas über die Art des Schreibens sagen – eine Betreffzeile enthält fast
/// immer eines davon (auch als Wortteil: „Jahresverbrauchsabrechnung“).
fn subject_word() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(
        &R,
        r"(?i)(rechnung|abrechnung|bescheid|mahnung|erinnerung|zahlungsaufforderung|aufforderung|vertrag|vereinbarung|bestätigung|angebot|kostenvoranschlag|kündigung|bescheinigung|nachweis|information|mitteilung|benachrichtigung|police|versicherungsschein|kontoauszug|depotauszug|gutschrift|quittung|zahlungsbeleg|kaufbeleg|lieferschein|bestellung|urkunde|zeugnis|verwarnung|anhörung|einladung|nachtrag|änderung|anpassung|erhöhung|verlangen|antrag|bewilligung|ablehnung|zusage|absage|willkommen|begrüßung|übersicht|aufstellung|meldung|protokoll|bericht|gutachten|befund|arztbrief|attest|überweisungsschein|zulassung|forderung|vollstreckung|pfändung|ladung|urteil|beschluss|widerspruch|einspruch|abmahnung|auftrag|versicherung\b|neuer beitrag|beitragsanpassung|kostenübernahme|zuschuss|erstattung|leistungsabrechnung|lohnsteuer|renteninformation|rentenbescheid|brief\b|rundschreiben|newsletter|bewerbung|beitrag\b|fahrkarte|ticket|buchung|reservierung|beleg\b|kassenbon|kostenplan|schaden\b|schadens?meldung|schadens?regulierung|unfall|liquidation|steuererklärung|erklärung\b|vollmacht|kaufvertrag|übergabeprotokoll|rezept|verordnung\b|verfügung|strafbefehl|widerruf|elternzeit|mutterschutz|kassenbon|genehmigung|erlaubnis|zertifikat|garantie|\bmrt\b|\bct\b|röntgen|sonograph|ultraschall|entlassungsbrie|abschlag\b|abschlagsänderung|preisanpassung|preisänderung|tarifänderung|personalausweis|reisepass|führerschein|abholung|mängelanzeige|mängelrüge|mangelanzeige|reklamation|beschwerde|außerbetriebsetzung|abmeldung|anmeldung|agreement|non-disclosure|\bnda\b|retoure|rücksendung|eintragung|abuse|invoice|receipt|order confirmation|statement|credit note|offer|quotation|contract)",
    )
}

/// Feldnamen mit Wert („Rechnungsnummer 0045…“, „Rechnungsdatum: …“, „Versicherungsschein-Nr.“):
/// enthalten zwar ein Betreffwort, sind aber keine Überschrift
fn is_label(line: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    let first = line.split_whitespace().next().unwrap_or("").to_lowercase();
    let first = first.trim_end_matches([':', '.']);
    let rest = line.split_whitespace().skip(1).collect::<Vec<_>>().join(" ");
    let has_value = rest.is_empty() || rest.chars().any(|c| c.is_ascii_digit()) || line.split_whitespace().next().is_some_and(|w| w.ends_with(':'));
    has_value && (re(&R, r"(?:nummer|nr|datum|betrag|konto|zeichen|zeitraum|summe|saldo|stand|beginn|ende|ablauf|frist|termin|kennzeichen|tarif)$").is_match(first) || first.ends_with("-nr"))
}

/// Anschrift, Kontakt- oder Bankzeile
fn is_address(line: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(
        &R,
        r"(?i)\b\d{5}\s+\p{Lu}|\bpostfach\b|(?:straße|str\.|weg|platz|allee|gasse|ring|damm|ufer)\s+\d|\btel(?:efon)?\.?\s*[:+\d]|\bfax\b|@|www\.|\biban\b|\bbic\b|\bust-?id|\bhrb\b|amtsgericht\s+\p{Lu}\w+\s+hr",
    )
    .is_match(line)
}

/// Beginn des eigentlichen Brieftextes: danach kommt keine Überschrift mehr
fn is_salutation(line: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(?i)^(?:sehr geehrte|liebe[rs]?\b|hallo\b|guten tag|moin\b|servus\b|hi\b|dear\b|hello\b)").is_match(line)
}

fn has_amount(line: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(?i)\d+,\d{2}\s*(?:€|eur\b|euro\b|e\b)?|€|\beur\b").is_match(line)
}

/// Satz statt Überschrift: endet mit Punkt und hat viele Wörter, oder beginnt klein
fn is_sentence(line: &str) -> bool {
    let words = line.split_whitespace().count();
    let starts_small = line.chars().next().is_some_and(|c| c.is_lowercase());
    static PRON: OnceLock<Regex> = OnceLock::new();
    let pron = re(&PRON, r"(?i)^(?:hiermit|wir|ich|sie|bitte|anbei|danke|vielen|leider|gerne?|dies|damit|falls|wenn)\b").is_match(line) && words > 3;
    (line.trim_end().ends_with('.') && words > 5) || (line.trim_end().ends_with(':') && words >= 4) || words > 14 || starts_small || pron
}

/// Kurzform des Absenders für den Titel: ohne Rechtsform, Länderzusatz und akademische
/// Zwischentitel – „Telefónica Germany GmbH & Co. OHG“ → „Telefónica“, „Otto (GmbH & Co KG)“ → „Otto“,
/// „Dr. med. dent. Sabine Huber“ → „Dr. Sabine Huber“.
pub fn short_sender(name: &str) -> String {
    static PAREN: OnceLock<Regex> = OnceLock::new();
    static LEGAL: OnceLock<Regex> = OnceLock::new();
    static ACAD: OnceLock<Regex> = OnceLock::new();
    static COUNTRY: OnceLock<Regex> = OnceLock::new();
    static LABELP: OnceLock<Regex> = OnceLock::new();
    // Längere „Namen“ gibt es nicht; ohne Grenze würde das Abschneiden unten quadratisch teuer
    let name = name.char_indices().nth(MAX_NAME).map_or(name, |(i, _)| &name[..i]);
    // „Verkäufer: Stefan Lehner“
    let name = re(&LABELP, r"^[\p{L}-]+:\s*").replace(name.trim(), "");
    let s = re(&PAREN, r"\s*\([^)]*\)").replace_all(&name, "");
    let s = re(
        &LEGAL,
        r"(?i)[\s,-]+(?:gmbh\s*&\s*co\.?\s*(?:kgaa|kg|ohg)|ggmbh|gmbh|mbh|kgaa|ag|kg|se|ohg|gbr|ug(?:\s*\(haftungsbeschränkt\))?|e\.\s?v\.?|ev|eg|a\.\s?g\.|aör|plc|ltd\.?|limited|inc\.?|llc|corp\.?|s\.a\.|n\.v\.|b\.v\.|s\.p\.a\.|s\.à\s?r\.l\.|s\.a\.r\.l\.|sarl|sàrl|s\.r\.o\.|sp\.\s?z\s?o\.o\.|gmbh\s*&\s*co|e\.\s?k\.?|e\.\s?kfm\.?|partg(?:\s*mbb)?|mbb)\.?\s*$",
    )
    .replace(&s, "");
    // Zweimal: „… GmbH & Co. KG“ nach dem ersten Durchgang noch „… Deutschland“
    let s = re(&LEGAL, "").replace(&s, "");
    let mut s = s.into_owned();
    loop {
        let next = re(&COUNTRY, r"(?i)\s+(?:deutschland|germany|europe|eu|emea|international|online|ireland|luxembourg|distribution|holding|group|gruppe|gesellschaft|allgemeine)$").replace(&s, "").into_owned();
        if next == s || next.chars().filter(|c| c.is_alphabetic()).count() < 2 {
            break;
        }
        s = next;
    }
    let s = re(&ACAD, r"(?i)\b(?:med|dent|vet|rer|nat|phil|jur|oec|dipl|ing)\.\s*").replace_all(&s, "");
    let s = s.replace("Versicherungs-", "").replace("Versicherungs ", "");
    let s = s.strip_suffix(" Versicherungs").or_else(|| s.strip_suffix(" Versorgungs")).map(str::to_string).unwrap_or(s);
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let s = s.trim_matches(|c: char| c == ',' || c == '-' || c == '·' || c == '.' || c.is_whitespace()).to_string();
    // Bekannte Langnamen, die so niemand nennt
    let lower = s.to_lowercase();
    if lower.contains("beitragsservice") || lower.starts_with("ard zdf") {
        return "Rundfunkbeitrag".into();
    }
    let s = s.strip_suffix(" Bund").map(str::to_string).unwrap_or(s);
    let s = if s.chars().filter(|c| c.is_alphanumeric()).count() < 2 { name.trim().to_string() } else { s };
    // „Amazon Web Services EMEA SARL“ → nach dem Abschneiden der Rechtsform noch „EMEA“
    let s = re(&COUNTRY, "").replace(&s, "").into_owned();
    cut_words(&s, 40)
}

/// Auf höchstens `max` Zeichen kürzen, an einer Wortgrenze, ohne Füllwort am Ende
fn cut_words(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    const TAIL: &[&str] = &["für", "die", "der", "das", "den", "dem", "des", "über", "von", "vom", "zur", "zum", "und", "mit", "im", "in", "an", "auf", "bei", "zu", "ab", "nach", "gegen", "aus", "sowie", "oder", "&", "-", "–", "eines", "einer", "ein", "eine"];
    let mut out: Vec<&str> = Vec::new();
    let mut len = 0;
    for w in s.split_whitespace() {
        let add = w.chars().count() + usize::from(!out.is_empty());
        if len + add > max {
            break;
        }
        len += add;
        out.push(w);
    }
    while out.len() > 1 && out.last().is_some_and(|w| TAIL.contains(&w.to_lowercase().as_str()) || w.ends_with(',') || w.ends_with(':')) {
        out.pop();
    }
    out.join(" ").trim_end_matches([',', ':', ';', '-', '–']).to_string()
}

fn month_year(d: NaiveDate) -> String {
    format!("{} {}", MONTHS[d.month0() as usize], d.year())
}

fn parse_date(d: &str, m: &str, y: &str) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?)
}

fn month_index(name: &str) -> Option<usize> {
    let n = name.to_lowercase();
    let n = n.trim_end_matches('.');
    if n.starts_with("mär") || n.starts_with("mae") || n == "mrz" {
        return Some(2);
    }
    let key = n.get(..3)?;
    ["jan", "feb", "", "apr", "mai", "jun", "jul", "aug", "sep", "okt", "nov", "dez"].iter().position(|m| *m == key)
}

static YEARLY: OnceLock<Regex> = OnceLock::new();
static NOYEAR: OnceLock<Regex> = OnceLock::new();

fn school_year(text: &str) -> Option<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(?i)\b(?:schuljahr|kita-jahr|kindergartenjahr|semester|wintersemester|sommersemester)\s+((?:19|20)\d{2}/(?:19|20)?\d{2})").captures(text).map(|c| c[1].to_string())
}

/// Erstes Datum im Text (auch englisch), wenn keins mitgegeben wurde
fn first_date(text: &str) -> Option<NaiveDate> {
    static R: OnceLock<Regex> = OnceLock::new();
    let t = german_dates(&text.chars().take(1500).collect::<String>());
    re(&R, r"\b(\d{1,2})\.(\d{1,2})\.((?:19|20)\d{2})\b").captures_iter(&t).find_map(|c| parse_date(&c[1], &c[2], &c[3]))
}

fn fmt_range(a: NaiveDate, b: NaiveDate) -> String {
    if a.year() == b.year() && a.month() == 1 && a.day() == 1 && b.month() == 12 && b.day() == 31 {
        return a.year().to_string();
    }
    if a.year() == b.year() && a.month() == b.month() {
        return month_year(a);
    }
    // Monatsabos: 15.09.–14.10. ist der September, 01.11.–01.12. der November
    if (b - a).num_days() <= 31 {
        return month_year(a);
    }
    if a.year() == b.year() {
        return format!("{}–{} {}", MONTHS[a.month0() as usize], MONTHS[b.month0() as usize], a.year());
    }
    format!("{:02}/{}–{:02}/{}", a.month(), a.year(), b.month(), b.year())
}

/// Englische und Schrägstrich-Daten in die deutsche Form: „Oct 1, 2026“, „15/09/2026“ → „1.10.2026“
fn german_dates(text: &str) -> String {
    static EN: OnceLock<Regex> = OnceLock::new();
    static SL: OnceLock<Regex> = OnceLock::new();
    static ENR: OnceLock<Regex> = OnceLock::new();
    static ISO: OnceLock<Regex> = OnceLock::new();
    static US: OnceLock<Regex> = OnceLock::new();
    const M: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let mi = |m: &str| M.iter().position(|x| m.to_lowercase().starts_with(x)).unwrap_or(0) + 1;
    // „November 1 - November 30, 2026“
    let text = re(&ENR, r"(?i)\b(jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\.?\s+(\d{1,2})\s*(?:-|–|to|through)\s*(jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\.?\s+(\d{1,2}),?\s+((?:19|20)\d{2})\b").replace_all(text, |c: &regex::Captures| {
        format!("{}.{}.{} - {}.{}.{}", &c[2], mi(&c[1]), &c[5], &c[4], mi(&c[3]), &c[5])
    });
    // „2026-10-14 to 2027-10-13“
    let text = re(&ISO, r"\b((?:19|20)\d{2})-(\d{2})-(\d{2})\b").replace_all(&text, "$3.$2.$1");
    let text = text.replace(" to ", " - ");
    // Amerikanisch (Dollar, USA, Englisch): MM/DD/YYYY
    let us = re(&US, r"\$\s?\d|\bUSA\b|\bInvoice date\b|, [A-Z]{2} \d{5}\b").is_match(&text);
    let text = if us {
        re(&SL, r"\b(\d{1,2})/(\d{1,2})/((?:19|20)\d{2})\b").replace_all(&text, "$2.$1.$3").into_owned()
    } else {
        text
    };
    let text = text.as_str();
    let t = re(&EN, r"(?i)\b(jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\.?\s+(\d{1,2}),?\s+((?:19|20)\d{2})\b").replace_all(text, |c: &regex::Captures| {
        let m = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"].iter().position(|x| c[1].to_lowercase().starts_with(x)).unwrap_or(0) + 1;
        format!("{}.{}.{}", &c[2], m, &c[3])
    });
    re(&SL, r"\b(\d{1,2})/(\d{1,2})/((?:19|20)\d{2})\b").replace_all(&t, "$1.$2.$3").into_owned()
}

/// Zeitraum aus dem Text: „für Dezember 2026“, „Leistung November 2026“,
/// „Abrechnungszeitraum 01.11.2025 – 31.10.2026“, „Jahresbeitrag 2027“
fn period_in_text(text: &str) -> Option<String> {
    static MONTH: OnceLock<Regex> = OnceLock::new();
    static RANGE: OnceLock<Regex> = OnceLock::new();
    static YEAR: OnceLock<Regex> = OnceLock::new();
    let head: String = german_dates(&text.chars().take(2500).collect::<String>());
    let m = re(
        &MONTH,
        r"(?i)\b(?:für|zeitraum|leistungszeitraum|abrechnungszeitraum|abrechnungsmonat|leistungsmonat|leistung|monat|periode|for)\s*[:.]?\s*(?:den\s+(?:monat\s+)?)?(jan(?:uar)?|feb(?:ruar)?|märz|maerz|mär|apr(?:il)?|mai|juni?|juli?|aug(?:ust)?|sep(?:t(?:ember)?)?|okt(?:ober)?|nov(?:ember)?|dez(?:ember)?)\.?\s+((?:19|20)\d{2})\b",
    );
    if let Some(c) = m.captures(&head) {
        if let Some(i) = month_index(&c[1]) {
            return Some(format!("{} {}", MONTHS[i], &c[2]));
        }
    }
    let r = re(
        &RANGE,
        r"(?i)(?:zeitraum|periode|period|summary\s+for|vom|von|ab|für\s+die\s+zeit\s+vom|leistungsdatum|laufzeit)?\s*:?\s*(\d{1,2})\.\s?(\d{1,2})\.\s?((?:19|20)\d{2})\s*(?:-|–|—|bis(?:\s+zum)?)\s*(\d{1,2})\.\s?(\d{1,2})\.\s?((?:19|20)\d{2})",
    );
    if let Some(c) = r.captures(&head) {
        if let (Some(a), Some(b)) = (parse_date(&c[1], &c[2], &c[3]), parse_date(&c[4], &c[5], &c[6])) {
            if b >= a {
                return Some(fmt_range(a, b));
            }
        }
    }
    if let Some(c) = re(&YEAR, r"(?i)\b(?:jahresbeitrag|beitragsjahr|steuerjahr|kalenderjahr|veranlagungsjahr|wirtschaftsjahr|abrechnungsjahr|sammelbestätigung|für\s+das\s+jahr)\s*:?\s*((?:19|20)\d{2})\b").captures(&head) {
        return Some(c[1].to_string());
    }
    None
}

/// Braucht dieser Titel einen Zeitraum? Bei wiederkehrenden Schreiben (Rechnung, Abrechnung,
/// Kontoauszug, Lohn) ja – sonst hießen zwölf Dokumente gleich.
fn wants_period(subject: &str, doc_type: Option<&str>) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    let recurring = re(&R, r"(?i)(rechnung|abrechnung|kontoauszug|depotauszug|quittung|zahlungsbeleg|gutschrift|zahlungsaufforderung|lohn|gehalt|bezüge|beitragsrechnung|receipt|invoice|beleg\b)").is_match(subject);
    recurring || matches!(doc_type, Some("Rechnung" | "Abrechnung" | "Lohnabrechnung" | "Kontoauszug" | "Quittung" | "Gutschrift"))
}

fn has_period(s: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"\b(?:19|20)\d{2}\b").is_match(s)
}

/// Betreff aufräumen: Füllwörter, Nummern, Daten mit „vom“, Paragrafen, Seitenangaben
fn clean_subject(raw: &str, sender: Option<&str>) -> String {
    static PREFIX: OnceLock<Regex> = OnceLock::new();
    static LEAD: OnceLock<Regex> = OnceLock::new();
    static NUMBER: OnceLock<Regex> = OnceLock::new();
    static VOM: OnceLock<Regex> = OnceLock::new();
    static PARA: OnceLock<Regex> = OnceLock::new();
    static PAGE: OnceLock<Regex> = OnceLock::new();
    static FUER: OnceLock<Regex> = OnceLock::new();
    static ACAD: OnceLock<Regex> = OnceLock::new();
    static POSS: OnceLock<Regex> = OnceLock::new();
    static SPACE: OnceLock<Regex> = OnceLock::new();
    static COPY: OnceLock<Regex> = OnceLock::new();
    static YEARWORD: OnceLock<Regex> = OnceLock::new();
    static YEARWORD2: OnceLock<Regex> = OnceLock::new();
    static PARENNUM: OnceLock<Regex> = OnceLock::new();
    static INFO: OnceLock<Regex> = OnceLock::new();
    static LIQ: OnceLock<Regex> = OnceLock::new();
    static TAX: OnceLock<Regex> = OnceLock::new();
    static EVENT: OnceLock<Regex> = OnceLock::new();
    let raw = raw.trim();
    let mut s = raw.char_indices().nth(MAX_SUBJECT).map_or(raw, |(i, _)| &raw[..i]).to_string();
    loop {
        let next = re(&PREFIX, r"(?i)^(?:betreff|betr\.|subject|thema|gegenstand|hier|re|aw|wg|wtr|fwd?|fw|vorgang)\s*[:.]\s*").replace(&s, "").into_owned();
        if next == s {
            break;
        }
        s = next;
    }
    // „Ihre Rechnung“, „Unser Angebot“, „Zu Ihrer Rechnung“
    loop {
        let next = re(&LEAD, r"(?i)^(?:ihre|ihr|ihren|ihrer|ihres|unsere|unser|unseren|unserer|your|our|die|der|das|zu|zur|zum|wichtig|wichtige|info|hinweis|neue|neuer|neues)\b\s*:?\s*").replace(&s, "").into_owned();
        if next == s || (subject_word().find(&next).is_none() && !next.chars().next().is_some_and(char::is_uppercase)) {
            break;
        }
        s = next;
    }
    // „Ihr“ mitten im Betreff: „Auftragsbestätigung Ihr Stromvertrag“, „Kündigung Ihres Arbeitsverhältnisses“
    for (from, to) in [(" zu Ihrer ", " zur "), (" zu Ihrem ", " zum "), (" Ihres ", " des "), (" Ihrer ", " der "), (" Ihrem ", " dem ")] {
        s = s.replace(from, to);
    }
    s = re(&POSS, r"(?i)\s+(?:ihr|ihre|ihren|ihrer|ihres|your)\s+").replace_all(&s, " ").into_owned();
    // „Ausdruck der elektronischen Lohnsteuerbescheinigung“, „Kopie der Rechnung“
    s = re(&COPY, r"(?i)^(?:ausdruck|kopie|zweitschrift|duplikat|abschrift|durchschrift)\s+(?:der|des|ihrer|ihres)\s+(?:elektronischen\s+)?").replace(&s, "").into_owned();
    s = capitalize(&s);
    s = normalize_years(&s);
    // „Grundsteuerbescheid für das Kalenderjahr 2026“ → „Grundsteuerbescheid 2026“
    s = re(&YEARWORD, r"(?i)\b(?:für\s+)?(?:das\s+)?(?:[\p{L}]+-)?(?:kalender|steuer|wirtschafts|beitrags|abrechnungs|veranlagungs)?jahr\s+((?:19|20)\d{2}(?:/(?:19|20)?\d{2})?)").replace_all(&s, "$1").into_owned();
    s = re(&YEARWORD2, r"(?i)\bfür\s+((?:19|20)\d{2}(?:/(?:19|20)?\d{2})?)(?:\b|$)").replace_all(&s, "$1").into_owned();
    // Klammern mit Nummern: „(Job-ID 445566)“
    s = re(&PARENNUM, r"\s*\([^)]*\d[^)]*\)").replace_all(&s, "").into_owned();
    // „Wichtige Information zu Ihrem Vertrag: Preisänderung ab …“ → „Preisänderung ab …“
    if let Some((a, b)) = s.split_once(": ") {
        if re(&INFO, r"(?i)^(?:wichtige?\s+)?(?:information|info|hinweis|mitteilung|achtung|neu|aktuell|update)\b").is_match(a) && subject_word().is_match(b) {
            s = b.to_string();
        }
    }
    // „Liquidation“ (Steuerberater, Ärzte) ist eine Rechnung
    static ZUW: OnceLock<Regex> = OnceLock::new();
    s = re(&ZUW, r"(?i)^bestätigung über (?:geld|sach)?zuwendungen\b.*$").replace(&s, "Zuwendungsbestätigung").into_owned();
    s = re(&LIQ, r"(?i)^liquidation\b(?:\s+gem(?:äß|\.)\s+\S+)?").replace(&s, "Rechnung").into_owned();
    s = re(&TAX, r"(?i)^tax\s+invoice\b").replace(&s, "Invoice").into_owned();
    // Nummern: „Nr. 2026-1187“, „No. 0820…“, „Nummer 4711“, „#123“
    s = re(&NUMBER, r"(?i)\s*\b(?:nr|no|nummer|number|num|zeichen|az|aktenzeichen)\b\.*\s*:?\s*(?:[A-Za-z]{1,4}[-/])*[A-Za-z]{0,4}[-/]?\d[\w\-/.]*|\s*#\s*\d[\w\-/]*").replace_all(&s, "").into_owned();
    // „vom 02.11.2026“, „from 01/12/2026“, „vom 2. Dezember 2026“
    // (bei Ereignissen bleibt das Datum: „Schaden vom 12.10.2026“, „Ihre Anfrage vom …“ nicht)
    if !re(&EVENT, r"(?i)(schaden|unfall|vorfall|termin|veranstaltung|besuch|gespräch)").is_match(&s) {
        s = re(&VOM, r"(?i)\s*\b(?:vom|from|v\.|datum|dated)\s+\d{1,2}\.?\s?(?:\d{1,2}[./]\s?\d{2,4}|[a-zäöü]+\.?\s+\d{4})").replace_all(&s, "").into_owned();
    }
    s = re(&PARA, r"(?i)\s*(?:\b(?:nach|gem\.?|gemäß|laut|lt\.|i\.\s?v\.\s?m\.|i\.\s?s\.\s?d\.|im sinne d(?:es|er))\s*)?§+\s*\d+[a-z]?\b(?:\s*(?:abs\.?|absatz)\s*\d+)?(?:\s*(?:satz|s\.)\s*\d+)?(?:\s*nr\.?\s*\d+)?(?:\s+(?:des\s+)?(?:bgb|zpo|hgb|ao|estg|ustg|kstg|gewstg|stvo|owig|baugb|betrkv|bmg|schfhwg|stbvv|goä|goz|sgb\s*[ivx]+|[\p{L}]{2,}(?:gesetz(?:es|buch(?:es)?)?|ordnung|verordnung))\b)?|\s*\b(?:nach|gem\.?|gemäß)\s+\S{0,2}\s*\d+[a-z]?\s*(?:abs\.?\s*\d+\s*)?(?:bgb|zpo|sgb\s*\w*|ao|estg|ustg|hgb|stvo|owig|bauGB|betrkv)\b.*$").replace(&s, "").into_owned();
    s = re(&PAGE, r"(?i)\s*\b(?:blatt|seite|page)\s*\d+(?:\s*(?:von|/|of)\s*\d+)?").replace_all(&s, "").into_owned();
    // „Rechnung für Dezember 2026“ → „Rechnung Dezember 2026“
    s = re(&FUER, r"(?i)\b(?:für|for)\s+((?:jan|feb|mär|apr|mai|jun|jul|aug|sep|okt|nov|dez)\p{L}*\.?\s+(?:19|20)\d{2})").replace(&s, "$1").into_owned();
    s = re(&ACAD, r"(?i)\b(?:med|dent|vet|rer|nat|phil|jur)\.\s*").replace_all(&s, "").into_owned();
    // Englisch → Deutsch, wo es eindeutig ist
    for (from, to) in [("Invoice", "Rechnung"), ("invoice", "Rechnung"), ("INVOICE", "Rechnung"), ("Receipt", "Quittung"), ("Order confirmation", "Bestellbestätigung"), ("Credit note", "Gutschrift")] {
        if s.starts_with(from) {
            s = format!("{to}{}", &s[from.len()..]);
        }
    }
    // Absender am Anfang des Betreffs: „Telekom Mobilfunk Rechnung“ → „Mobilfunk Rechnung“
    if let Some(sender) = sender {
        for name in [sender.to_string(), short_sender(sender)] {
            if let Some(len) = crate::detect::prefix_len(&s, &name).filter(|_| name.chars().count() >= 2) {
                let rest = s[len..].trim_start_matches([' ', ':', '-', '–', '·', ',']).to_string();
                if subject_word().is_match(&rest) {
                    s = rest;
                }
            }
        }
    }
    // „Betriebskostenabrechnung für den Zeitraum 01.01.2025 bis 31.12.2025“ → „… 2025“
    static ZR: OnceLock<Regex> = OnceLock::new();
    let zr = re(&ZR, r"(?i)\s*(?:für\s+den\s+|im\s+)?(?:abrechnungs|leistungs|beitrags)?zeitraum\s*:?\s*(?:vom\s+)?(\d{1,2})\.(\d{1,2})\.((?:19|20)\d{2})\s*(?:bis(?:\s+zum)?|-|–)\s*(\d{1,2})\.(\d{1,2})\.((?:19|20)\d{2})");
    if let Some(c) = zr.captures(&s.clone()) {
        if let (Some(a), Some(b)) = (parse_date(&c[1], &c[2], &c[3]), parse_date(&c[4], &c[5], &c[6])) {
            let whole = c.get(0).map_or(0..0, |m| m.range());
            s = format!("{} {}{}", &s[..whole.start], fmt_range(a, b), &s[whole.end..]);
        }
    }
    static NUMLABEL: OnceLock<Regex> = OnceLock::new();
    s = re(&NUMLABEL, r"(?i)\s*\b(?:rufnummer|kundennummer|kunden-nr\.?|vertragsnummer|vertrags-nr\.?|mitgliedsnummer|mitglieds-nr\.?|kontonummer|versicherungsnummer|policennummer|auftragsnummer|bestellnummer)\s*[:.]?\s*[\d][\d\s/.-]*").replace_all(&s, " ").into_owned();
    s = tidy(&s);
    s = decaps(&s);
    // „Invoice / Rechnung“ → „Rechnung / Rechnung“ → „Rechnung“
    if let Some((a, b)) = s.split_once(" / ") {
        if a.trim().eq_ignore_ascii_case(b.trim()) {
            s = a.trim().to_string();
        }
    }
    s = drop_numbers(&s);
    // „Zahlungsaufforderung – Mahnung“, „Anfrage – Angebot Dachsanierung“: der hintere Teil ist der eigentliche Betreff
    if let Some((a, b)) = s.split_once(" – ").or_else(|| s.split_once(" - ")) {
        let a_words = a.split_whitespace().filter(|w| !w.chars().any(|c| c.is_ascii_digit())).count();
        if a_words <= 2 && subject_word().is_match(b) && b.chars().filter(|c| c.is_alphabetic()).count() >= 5 {
            // „Verkehrsunfall vom 12.10.2026 – Schadensregulierung“: beides sagt etwas → bleibt
            static KEEPA: OnceLock<Regex> = OnceLock::new();
            let keep_a = (subject_word().is_match(a) && re(&EVENT, r"(?i)(schaden|unfall|vorfall)").is_match(a))
                || re(&KEEPA, r"(?i)(versicherung|vertrag|konto|tarif|police|darlehen|kredit)\b").is_match(a.trim());
            if !keep_a {
                s = b.trim().to_string();
            }
        }
    }
    s = re(&SPACE, r"\s+").replace_all(&s, " ").into_owned();
    let s = s.trim().trim_matches(|c: char| " -–—:,;·|/.".contains(c)).trim().to_string();
    // Lange Betreffe am ersten Komma oder Gedankenstrich kürzen
    let s = if s.chars().count() > 55 {
        let cut = s.find([',', '(']).or_else(|| s.find(" – ")).or_else(|| s.find(" - ")).filter(|&i| i >= 12);
        cut.map_or(s.clone(), |i| s[..i].trim().to_string())
    } else {
        s
    };
    capitalize(&s)
}

/// Lesefehler und Satzzeichen glätten: „Renteninformation. 2026“, „Dr.Thomas“, „ab-01.03.2027“, „—“
fn tidy(s: &str) -> String {
    static SPLITDATE: OnceLock<Regex> = OnceLock::new();
    static SPLITWORD: OnceLock<Regex> = OnceLock::new();
    // OCR: „01 .01.2027“, „Beitra gsbescheid“
    let s = re(&SPLITDATE, r"\b(\d{1,2})(?:\s+\.|\.?\s+)(\d{1,2}\.(?:19|20)\d{2})\b").replace_all(s, "$1.$2");
    let s = re(&SPLITWORD, r"\b(\p{Lu}\p{Ll}{1,6}) (\p{Ll}{1,}(?:bescheid|rechnung|abrechnung|vertrag|bescheinigung|erklärung|mitteilung|versicherung|aufforderung))\b").replace_all(&s, "$1$2").into_owned();
    let s = s.as_str();
    static DOT: OnceLock<Regex> = OnceLock::new();
    static DR: OnceLock<Regex> = OnceLock::new();
    static HYPH: OnceLock<Regex> = OnceLock::new();
    static DOUBLE: OnceLock<Regex> = OnceLock::new();
    let s = s.replace(['—', '‒'], "–").replace(" -- ", " – ");
    let s = re(&DR, r"\b(Dr|Prof)\.(\p{Lu})").replace_all(&s, "$1. $2");
    // Punkt nach einem langen Wort mitten im Titel ist ein Lesefehler (Abkürzungen sind kurz)
    let s = re(&DOT, r"(\p{L}{4,})\.(\s)").replace_all(&s, "$1$2");
    let s = re(&HYPH, r"(?i)\b(ab|bis|zum|vom|seit)-(\d)").replace_all(&s, "$1 $2");
    let s = re(&DOUBLE, r"\s*-\s+-\s*|-\s+-").replace_all(&s, "-");
    s.into_owned()
}

/// Lange Nummern (Kunden-, Rechnungs-, Vorgangsnummern) gehören nicht in den Titel – Daten und Jahre schon
/// „für das Kita-Jahr 2026/2027“ → „2026/2027“, „für 2025“ → „2025“
fn normalize_years(s: &str) -> String {
    static A: OnceLock<Regex> = OnceLock::new();
    static B: OnceLock<Regex> = OnceLock::new();
    let s = re(&A, r"(?i)\b(?:für\s+)?(?:das\s+)?(?:[\p{L}]+-)?(?:kalender|steuer|wirtschafts|beitrags|abrechnungs|veranlagungs)?jahr\s+((?:19|20)\d{2}(?:/(?:19|20)?\d{2})?)").replace_all(s, "$1");
    re(&B, r"(?i)\bfür\s+((?:19|20)\d{2}(?:/(?:19|20)?\d{2})?)(?:\b|$)").replace_all(&s, "$1").into_owned()
}

/// OCR-Verwechsler in Zahlen: „2O26“ → „2026“, „Ol.ll.2O25“ → „01.11.2025“, „Rechnunq“ → „Rechnung“
fn ocr_digits(text: &str) -> String {
    static TOK: OnceLock<Regex> = OnceLock::new();
    static NQ: OnceLock<Regex> = OnceLock::new();
    let t = re(&TOK, r"\b[0-9OolI]+(?:[.,/:-][0-9OolI]+)*\b").replace_all(text, |c: &regex::Captures| {
        let w = &c[0];
        let digits = w.chars().filter(|c| c.is_ascii_digit()).count();
        let confusable = w.chars().filter(|c| "OolI".contains(*c)).count();
        if digits >= 1 && digits >= confusable && w.chars().filter(|c| c.is_alphanumeric()).count() >= 3 {
            w.chars().map(|c| match c { 'O' | 'o' => '0', 'l' | 'I' => '1', x => x }).collect()
        } else {
            w.to_string()
        }
    });
    re(&NQ, r"(\p{Ll})nq\b").replace_all(&t, "${1}ng").into_owned()
}

/// GROSSGESCHRIEBENES lesbar machen: „LANDRATSAMT PASSAU“ → „Landratsamt Passau“ (Kürzel wie AOK bleiben)
fn decaps(s: &str) -> String {
    // Alles groß („STEUERKANZLEI ROTH“): auch kurze Wörter ab vier Buchstaben
    let all_caps = s.split_whitespace().count() >= 2 && s.chars().filter(|c| c.is_alphabetic()).all(|c| c.is_uppercase());
    let min = if all_caps { 4 } else { 5 };
    s.split(' ')
        .map(|w| {
            let letters: Vec<char> = w.chars().filter(|c| c.is_alphabetic()).collect();
            if letters.len() >= min && letters.iter().all(|c| c.is_uppercase()) && !w.contains('-') {
                let lower = w.to_lowercase();
                let mut c = lower.chars();
                c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
            } else {
                w.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn drop_numbers(s: &str) -> String {
    static KEEP: OnceLock<Regex> = OnceLock::new();
    let keep = re(&KEEP, r"^(?:\d{1,2}\.\d{1,2}\.(?:\d{2}|\d{4})|\d{1,2}/\d{4}(?:–\d{1,2}/\d{4})?|(?:19|20)\d{2}(?:/(?:19|20)?\d{2})?|\d{4}-\d{2}-\d{2}|\d{1,2}\.\d{1,2}\.?(?:–\d{1,2}\.\d{1,2}\.\d{4})?)$");
    s.split_whitespace()
        .filter(|w| {
            let t = w.trim_matches(|c: char| !c.is_alphanumeric());
            let digits = t.chars().filter(|c| c.is_ascii_digit()).count();
            digits < 5 || keep.is_match(t)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// „Bescheid für 2025“ + nächste Zeile „über Einkommensteuer, Solidaritätszuschlag …“
/// → „Einkommensteuerbescheid 2025“
fn bescheid(line: &str, next: Option<&str>) -> Option<String> {
    static HEAD: OnceLock<Regex> = OnceLock::new();
    static OVER: OnceLock<Regex> = OnceLock::new();
    static NEXTYEAR: OnceLock<Regex> = OnceLock::new();
    let line = normalize_years(line.trim());
    let h = re(&HEAD, r"(?i)^bescheid\s+(?:(?:für\s+)?(?:das\s+(?:jahr|kalenderjahr)\s+)?((?:19|20)\d{2}(?:/(?:19|20)?\d{2})?)\s*)?(?:über\s+(?:die\s+|den\s+|das\s+)?(?:festsetzung\s+(?:der|von|des)\s+)?([\p{L}-]+)(.*?))?\s*((?:19|20)\d{2}(?:/(?:19|20)?\d{2})?)?\s*$").captures(&line)?;
    let over = re(&OVER, r"(?i)^über\s+(?:die\s+|den\s+|das\s+)?(?:festsetzung\s+(?:der|von|des)\s+)?([\p{L}-]+)(.*)$");
    let next_year = re(&NEXTYEAR, r"(?i)^(?:für|zur|zum)\s+(?:das\s+(?:jahr|kalenderjahr)\s+)?((?:19|20)\d{2})\b");
    let mut year = h.get(1).or(h.get(4)).map(|m| m.as_str().to_string());
    let (what, rest) = match h.get(2) {
        Some(w) => (w.as_str().to_string(), h.get(3).map_or("", |m| m.as_str()).trim().to_string()),
        None => {
            let c = over.captures(next?.trim())?;
            (c[1].to_string(), c[2].trim().to_string())
        }
    };
    if year.is_none() {
        year = next.and_then(|n| next_year.captures(n.trim())).map(|c| c[1].to_string());
    }
    // Steuern und Geldleistungen werden zusammengeschrieben: „Einkommensteuerbescheid“, „Kindergeldbescheid“
    let lower = what.to_lowercase();
    let compound = !what.contains('-') && (lower.ends_with("steuer") || lower.ends_with("geld") || lower.ends_with("gebühren") || lower == "rente");
    let joined = rest.is_empty() || rest.starts_with(',') || rest.starts_with("und ") || rest.starts_with("sowie ") || rest.starts_with("zum ") || rest.starts_with("zur ");
    let rest = rest.trim_start_matches(',').trim();
    let mut out = if compound && joined {
        format!("{}bescheid", capitalize(&lower))
    } else {
        let tail = if rest.is_empty() { String::new() } else { format!(" {rest}") };
        cut_words(&format!("Bescheid über {what}{tail}"), 50)
    };
    let out_lower = out.to_lowercase();
    if out_lower.starts_with("rentebescheid") {
        out = out.replacen("Rentebescheid", "Rentenbescheid", 1);
    }
    if let Some(y) = year.filter(|y| !out.contains(y.as_str())) {
        out = format!("{out} {y}");
    }
    Some(out)
}

/// Kurzer Text direkt unter einer nackten Überschrift („Rechnung Nr. 2026-087“ →
/// „Malerarbeiten Wohnzimmer und Flur“): sagt, worum es geht
fn description(line: &str) -> bool {
    let words = line.split_whitespace().count();
    (1..=7).contains(&words)
        && line.chars().next().is_some_and(|c| c.is_uppercase())
        && !re(&YEARLESS, r"(?:19|20)\d{2}").replace_all(line, "").chars().any(|c| c.is_ascii_digit())
        && !line.contains(':')
        && !is_address(line)
        && !is_label(line)
        && !is_salutation(line)
        && !line.trim_end().ends_with('.')
        && !re(&BORN, r"(?i)\bgeb\.|\bgeboren\b|\bpatient").is_match(line)
        && !re(&COPYLINE, r"(?i)^(?:ausfertigung|kopie|zweitschrift|durchschrift|original|seite|blatt|zur vorlage|für ihre unterlagen|(?:liefer|rechnungs|post)?(?:anschrift|adresse)|empfänger|absender|lieferadresse)\b").is_match(line)
}
static COPYLINE: OnceLock<Regex> = OnceLock::new();
static BORN: OnceLock<Regex> = OnceLock::new();
static YEARLESS: OnceLock<Regex> = OnceLock::new();

/// Personenname aus „Name: Max Muster“ / „Vorname … Familienname …“ (Urkunden, Zeugnisse)
fn person(text: &str) -> Option<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    let c = re(&R, r#"(?im)^\s*(?:name|name des kindes|kind|familienname und vorname|vor- und (?:familien|nach)name)\s*:\s*(\p{Lu}\p{L}+(?:[ -]\p{Lu}\p{L}+){1,3})[\s."'“”]*$"#).captures(text)?;
    Some(c[1].to_string())
}

/// Persönlicher Brief: „Liebe Familie, … Eure Oma Erna“ → „Brief von Oma Erna“
fn personal_letter(lines: &[&str]) -> Option<String> {
    static OPEN: OnceLock<Regex> = OnceLock::new();
    static CLOSE: OnceLock<Regex> = OnceLock::new();
    let strip = |l: &str| l.trim_start_matches(|c: char| !c.is_alphanumeric()).trim().to_string();
    if !lines.iter().take(4).any(|l| re(&OPEN, r"(?i)^(?:liebe[rs]?|hallo|hi|moin|servus)\b").is_match(&strip(l))) {
        return None;
    }
    let close = re(&CLOSE, r"(?i)^(?:eure?r?|deine?r?|dein|euer|ihre?|viele grüße,?|liebe grüße,?|lg,?|alles liebe,?|herzliche grüße,?|bis bald,?)\s*(\p{L}[\p{L} .-]{1,30})?$");
    for (i, l) in lines.iter().enumerate().rev().take(4) {
        if let Some(c) = close.captures(&strip(l)) {
            let name = c.get(1).map(|m| m.as_str().trim().to_string()).filter(|n| !n.is_empty()).or_else(|| lines.get(i + 1).map(|n| n.trim().to_string()))?;
            if name.split_whitespace().count() <= 4 && name.chars().next().is_some_and(char::is_uppercase) {
                return Some(format!("Brief von {name}"));
            }
        }
    }
    None
}

/// Strecke aus Fahrkarte oder Flugbuchung: „Passau Hbf → Hamburg Hbf“ → „Passau → Hamburg“
fn route(lines: &[&str]) -> Option<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    static CLEAN: OnceLock<Regex> = OnceLock::new();
    static LABEL: OnceLock<Regex> = OnceLock::new();
    let r = re(&R, r"(\p{Lu}[\p{L}.-]+(?:\s\p{Lu}[\p{L}.-]+)?(?:\s?\([^)]{1,30}\))?(?:\s?\p{Lu}[\p{L}.-]+)?)(?:\s*(?:→|->)\s*|\s+(?:–|—|-|nach)\s+)(\p{Lu}[\p{L}.-]+(?:\s\p{Lu}[\p{L}.-]+)?(?:\s?\([^)]{1,30}\))?(?:\s?\p{Lu}[\p{L}.-]+)?)");
    let clean = |p: &str| {
        let p = re(&CLEAN, r"\s*\([^)]*\)|\s*(?:Hbf|Hauptbahnhof|Bf|Bahnhof|Flughafen|Airport)\b\.?").replace_all(p, "");
        p.trim().to_string()
    };
    for l in lines.iter().take(20) {
        if is_address(l) || re(&LABEL, r"^[\p{L} .-]+:\s").is_match(l) {
            continue;
        }
        if let Some(c) = r.captures(l) {
            let (a, b) = (clean(&c[1]), clean(&c[2]));
            if a.chars().count() >= 3 && b.chars().count() >= 3 && a != b && !subject_word().is_match(&a) {
                return Some(format!("{a} → {b}"));
            }
        }
    }
    None
}

/// Wofür ein Zertifikat ist: die Zeile nach „hat am Lehrgang“, „Teilnahme an“
fn course(lines: &[&str]) -> Option<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    let lead = re(&R, r"(?i)(lehrgang|kurs|seminar|schulung|weiterbildung|fortbildung|ausbildung|prüfung|veranstaltung|teilnahme an|teilgenommen an)\s*:?\s*$");
    let idx = lines.iter().take(25).position(|l| lead.is_match(l))?;
    let next = lines.get(idx + 1)?;
    let words = next.split_whitespace().count();
    ((1..=8).contains(&words) && !is_address(next) && !next.ends_with('.') && !next.chars().any(|c| c.is_ascii_digit()))
        .then(|| next.split(" (").next().unwrap_or(next).trim().to_string())
}

/// Erster Rechnungsposten ohne Menge und Preis: „Inspektion mit Ölwechsel  1,8 AW  216,00“ → „Inspektion mit Ölwechsel“
fn first_item(lines: &[&str]) -> Option<String> {
    static PRICE: OnceLock<Regex> = OnceLock::new();
    static SKIP: OnceLock<Regex> = OnceLock::new();
    let price = re(&PRICE, r"\d+,\d{2}\s*(?:€|eur|euro)?\s*$");
    let skip = re(&SKIP, r"(?i)^(?:summe|gesamt|zwischensumme|netto|brutto|mwst|ust|umsatzsteuer|rechnungsbetrag|betrag|total|rabatt|skonto|versand|porto|anzahlung|zu zahlen|endbetrag|saldo|guthaben|vorauszahlung|abschlag|gegenstandswert|streitwert|auslagen|pauschale|trinkgeld|pfand)");
    for l in lines.iter().take(40) {
        if !price.is_match(l) || skip.is_match(l) || is_label(l) || l.contains(':') {
            continue;
        }
        let words: Vec<&str> = l.split_whitespace().skip_while(|w| w.chars().any(|c| c.is_ascii_digit()) || w.eq_ignore_ascii_case("x")).take_while(|w| !w.chars().any(|c| c.is_ascii_digit())).take(4).collect();
        let text = words.join(" ");
        let text = text.split(" (").next().unwrap_or(&text).trim_end_matches(['(', ',', '-']).trim().to_string();
        if text.chars().filter(|c| c.is_alphabetic()).count() >= 5 && text.chars().next().is_some_and(char::is_uppercase) {
            return Some(text);
        }
        return None;
    }
    None
}

/// Private Einladung: „Einladung zur Hochzeit von Julia Hofer & Michael Brunner“
fn invitation(lines: &[&str]) -> Option<String> {
    static INV: OnceLock<Regex> = OnceLock::new();
    static NAMES: OnceLock<Regex> = OnceLock::new();
    let text = lines.join("\n");
    let card = text.to_lowercase().contains("glückw") || text.to_lowercase().contains("gratulier");
    if !card && !re(&INV, r"(?i)einladung|einzuladen|laden\s+(?:euch|dich|sie)\b.*\bein\b").is_match(&text) {
        return None;
    }
    let lower = text.to_lowercase();
    let event = [
        ("hochzeit", "zur Hochzeit"), ("geburtstag", "zum Geburtstag"), ("taufe", "zur Taufe"), ("kommunion", "zur Kommunion"),
        ("konfirmation", "zur Konfirmation"), ("firmung", "zur Firmung"), ("jubiläum", "zum Jubiläum"), ("sommerfest", "zum Sommerfest"),
        ("weihnachtsfeier", "zur Weihnachtsfeier"), ("einweihung", "zur Einweihung"), ("abschied", "zum Abschied"), ("party", "zur Party"), ("feier", "zur Feier"),
    ]
    .iter()
    .find(|(k, _)| lower.contains(k))?
    .1;
    let names = re(&NAMES, r"^\p{Lu}\p{Ll}+(?:\s\p{Lu}\p{Ll}+)?\s(?:&|und)\s\p{Lu}\p{Ll}+(?:\s\p{Lu}\p{Ll}+)?$");
    let who = lines.iter().take(12).find(|l| names.is_match(l)).map(|n| format!(" von {n}")).unwrap_or_default();
    if card {
        return Some(format!("Glückwunschkarte {event}"));
    }
    Some(format!("Einladung {event}{who}"))
}

static TOLINE: OnceLock<Regex> = OnceLock::new();
static KIND: OnceLock<Regex> = OnceLock::new();
static LEGALF: OnceLock<Regex> = OnceLock::new();
static CITYZIP: OnceLock<Regex> = OnceLock::new();
static DEPT: OnceLock<Regex> = OnceLock::new();
static PARTY: OnceLock<Regex> = OnceLock::new();
static TRADE: OnceLock<Regex> = OnceLock::new();

/// Absender nur in der Fußzeile: „Malerbetrieb Gerstl GmbH · Fürther Str. 220 · …“
fn footer_sender(lines: &[&str]) -> Option<String> {
    static LEGAL: OnceLock<Regex> = OnceLock::new();
    let legal = re(&LEGAL, r"(?:GmbH|AG|KG|SE|OHG|e\.\s?V\.|eG|mbH|e\.\s?K\.|Versicherungskammer|Versicherung|Bank|Sparkasse)\b");
    for l in lines.iter().rev().take(6) {
        let part = l.split(['·', '|']).next().unwrap_or(l).split(" / ").last().unwrap_or(l).trim();
        let part = part.split(',').next().unwrap_or(part).trim();
        if legal.is_match(part) && part.split_whitespace().count() <= 6 && !is_address(part) && !part.contains(':') {
            return Some(part.to_string());
        }
    }
    None
}

/// Empfänger im Adressfeld eines eigenen Briefs: Zeile vor Straße/PLZ, die nicht der eigene Name ist
fn address_block(lines: &[&str], own: &[String]) -> Option<String> {
    for (k, l) in lines.iter().enumerate().take(16).skip(1) {
        let next = lines.get(k + 1).copied().unwrap_or("");
        let next2 = lines.get(k + 2).copied().unwrap_or("");
        if (is_address(next) || (is_person_line(next, own) && is_address(next2))) && !is_address(l) && !l.contains('·') && !is_person_line(l, own) && l.split_whitespace().count() <= 6 && !l.chars().any(|c| c.is_ascii_digit()) && !own.iter().any(|o| mentions(&l.to_lowercase(), o)) {
            return Some(short_sender(l));
        }
    }
    None
}

/// Absender einer E-Mail: „From: Spotify <no-reply@spotify.com>“ → „Spotify“, „Von: service@paypal.de“ → „Paypal“
fn mail_from(lines: &[&str]) -> Option<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    let c = lines.iter().take(8).find_map(|l| re(&R, r#"(?i)^(?:von|from)\s*:\s*"?([^"<@]*?)"?\s*<?([\w.+-]+)@([\w-]+)\.[\w.]+>?\s*$"#).captures(l))?;
    let name = c[1].trim();
    if name.chars().filter(|c| c.is_alphabetic()).count() >= 3 && name.chars().count() <= MAX_NAME {
        return Some(name.to_string());
    }
    let dom = &c[3];
    if ["gmail", "gmx", "web", "outlook", "hotmail", "yahoo", "t-online", "icloud", "posteo", "mailbox", "example"].contains(&dom.to_lowercase().as_str()) {
        return None;
    }
    Some(capitalize(dom))
}

/// Behörde, Gericht, Kammer – deren Briefkopf ist immer der Absender
fn authority(name: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(?i)^(?:zentrale[s]?\s+)?(?:amtsgericht|landgericht|oberlandesgericht|sozialgericht|arbeitsgericht|verwaltungsgericht|finanzgericht|mahngericht|finanzamt|landratsamt|landkreis|stadt|gemeinde|markt|bezirk|regierung|bundesagentur|agentur für arbeit|jobcenter|familienkasse|polizei|staatsanwaltschaft|bußgeldstelle|zulassungsstelle|bundeszentralamt|deutsche rentenversicherung|zentrum bayern|kfz-zulassung)").is_match(name)
}

/// Erste Zeile des Briefkopfs, wenn sie nach einem Absender aussieht
fn letterhead(lines: &[&str], own: &[String]) -> Option<String> {
    static MAIL: OnceLock<Regex> = OnceLock::new();
    for first in lines.iter().take(3) {
        if let Some(h) = letterhead_line(first, own) {
            return Some(h);
        }
        if re(&MAIL, r"(?i)^(?:von|from|an|to|datum|date|betreff|subject|gesendet)\s*:").is_match(first) || is_person_line(first, own) || is_salutation(first) || first.split_whitespace().count() > 3 {
            return None;
        }
    }
    None
}

fn letterhead_line(first: &str, own: &[String]) -> Option<String> {
    static MAIL: OnceLock<Regex> = OnceLock::new();
    static CUT: OnceLock<Regex> = OnceLock::new();
    if re(&MAIL, r"(?i)^(?:von|from|an|to|datum|date|betreff|subject|gesendet)\s*:").is_match(first) || is_salutation(first) || is_person_line(first, own) {
        return None;
    }
    let part = first.split(['·', '|']).next()?.trim();
    let part = part.split(" – ").next()?.split(" - ").next()?.trim();
    // „Zentrale Bußgeldstelle im Bayerischen Polizeiverwaltungsamt“, „Finanzamt Passau mit Außenstellen“
    let part = re(&CUT, r"\s+(?:im|in der|beim|bei der|mit Außenstellen|mit|für den|für die)\s+.*$").replace(part, "").into_owned();
    let words = part.split_whitespace().count();
    let letters = part.chars().filter(|c| c.is_alphabetic()).count();
    let brand = words == 1 && part.chars().all(|c| c.is_alphanumeric() || c == '-') && !["zwischen", "und", "von", "an", "für", "bei", "der", "die", "das", "den", "dem", "vertrag"].contains(&part.to_lowercase().as_str());
    if words == 0 || letters < 3 || is_address(&part) || (is_sentence(&part) && !brand) || part.ends_with(',') || subject_word().is_match(&part) && !authority(&part) {
        return None;
    }
    if part.chars().any(|c| c.is_ascii_digit()) && !part.contains('&') {
        return None;
    }
    // „HUK-COBURG Haftpflicht-Unterstützungs-Kasse kraftfahrender Beamter …“ → „HUK-COBURG“
    if part.chars().count() > 40 {
        let w = part.split_whitespace().next()?;
        if w.chars().filter(|c| c.is_uppercase()).count() >= 3 {
            return Some(w.to_string());
        }
        // „Bezirksschornsteinfegermeister Thomas Rußwurm“ → „Thomas Rußwurm“
        let ws: Vec<&str> = part.split_whitespace().collect();
        if ws.len() >= 3 && ws[ws.len() - 2..].iter().all(|x| x.chars().next().is_some_and(char::is_uppercase)) {
            return Some(ws[ws.len() - 2..].join(" "));
        }
        return None;
    }
    (words <= 7).then_some(part)
}

/// Empfänger eines eigenen Schreibens (Kündigung, Widerspruch): Firma im Adressfeld
fn recipient(lines: &[&str]) -> Option<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    let company = re(&R, r"(?:GmbH|AG|KG|SE|OHG|e\.\s?V\.|eG|mbH|Versicherung|Krankenkasse|Bank|Sparkasse|Stadtwerke|Finanzamt|Jobcenter|\bAOK|\bBKK|\bIKK|\bDAK|Barmer|BARMER|Techniker|Hausverwaltung|Immobilien|Landratsamt|Stadt\s|Gemeinde|Gericht)\b");
    lines.iter().take(14).find(|l| company.is_match(l) && !is_address(l) && l.split_whitespace().count() <= 6).map(|l| short_sender(l))
}

/// Titel für ein Dokument, oder nichts, wenn sich keiner sicher genug bilden lässt
pub fn generate(i: &Input) -> Option<String> {
    let cleaned = ocr_digits(&crate::ocrfix::clean(&crate::detect::bounded(i.text)));
    let lines: Vec<&str> = cleaned.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.is_empty() {
        return None;
    }
    let mut sender = i.sender.filter(|s| !s.trim().is_empty()).map(str::to_string);
    // Eigenes Schreiben (eigener Name ganz oben): Titel nennt den Empfänger statt eines Absenders
    static ADDRESSEE: OnceLock<Regex> = OnceLock::new();
    let own_letter = lines.first().is_some_and(|l| i.own.iter().any(|o| mentions(&l.to_lowercase(), o)) && !re(&ADDRESSEE, r"(?i)^(?:herrn?|frau|familie|an)\b").is_match(l));
    let to_whom = if own_letter {
        sender.as_deref().filter(|s| !lines.iter().take(3).any(|l| l.contains(s)) && !s.contains(':')).map(short_sender).or_else(|| recipient(&lines)).or_else(|| address_block(&lines, i.own))
    } else {
        None
    };
    // Unsinnige Absender verwerfen: Feldname („Bauvorhaben: …“), Person/Familie, Artikelzeile, Mail-Anbieter
    static ITEM: OnceLock<Regex> = OnceLock::new();
    if sender.as_deref().is_some_and(|s| {
        let l = s.to_lowercase();
        (s.contains(':') && !re(&PARTY, r"(?i)^(?:träger|verkäufer|käufer|auftragnehmer|anbieter|arbeitgeber|vermieter|absender|lieferant|aussteller|firma|versicherer|praxis|kanzlei|unternehmen|händler)\s*:").is_match(s))
            || is_person_line(s, i.own)
            || re(&ITEM, r"(?i)\d+\s*(?:kg|g|l|ml|st|stk|gb|mb)\b").is_match(s)
            || ["example", "gmail", "gmx", "web", "outlook", "hotmail", "yahoo", "t-online", "icloud", "posteo"].contains(&l.as_str())
            || (s.split_whitespace().count() == 1 && subject_word().is_match(s))
            || ["customer", "kunde", "bill to", "billed to", "account", "rechnungsempfänger", "hosting", "server", "software", "gmbh", "ag", "service"].contains(&l.as_str())
            || (s.split_whitespace().count() <= 2 && !re(&LEGALF, r"(?i)\b(?:gmbh|ag|kg|se|e\.?v\.?|eg|inc|ltd|llc)\b").is_match(s)
                && lines.iter().take(12).any(|x| re(&CITYZIP, r"^[\p{L} .-]+,\s*[A-Z]{2}\s+\d{5}").is_match(x) && x.to_lowercase().starts_with(&l)))
    }) {
        sender = None;
    }
    // E-Mail: Absender steht in „Von:“/„From:“ – nie der eigene Postfach-Anbieter aus „An:“
    if let Some(from) = mail_from(&lines) {
        let in_to = sender.as_deref().is_some_and(|s| lines.iter().take(8).any(|l| re(&TOLINE, r"(?i)^(?:an|to|cc)\s*:").is_match(l) && l.to_lowercase().contains(&s.to_lowercase())));
        if sender.is_none() || in_to {
            sender = Some(from);
        }
    }
    if own_letter {
        sender = None;
    } else if let Some(head) = letterhead(&lines, i.own) {
        // Kein Absender erkannt – oder eine Behörde im Briefkopf und der „Absender“ steht erst weit unten
        // (Antragsteller im Mahnbescheid, Auftraggeber beim Inkasso)
        let far = sender.as_deref().is_some_and(|s| !lines.iter().take(4).any(|l| l.to_lowercase().contains(&short_sender(s).to_lowercase())));
        static PRACTICE: OnceLock<Regex> = OnceLock::new();
        let weak_sender = sender.as_deref().is_some_and(|s| s.split_whitespace().count() == 1 && !lines[0].contains(s))
            && re(&PRACTICE, r"(?i)praxis|kanzlei|büro|klinik|zentrum|apotheke|\bdr\.").is_match(&head);
        // Briefkopf in Zeile 1, erkannter Absender erst in Zeile 2 („HUK-COBURG / Allgemeine Versicherung AG“,
        // „Gemeinde Tittling / Kassen- und Steueramt“)
        let second = sender.as_deref().is_some_and(|s| {
            let l = short_sender(s).to_lowercase();
            !lines[0].to_lowercase().contains(&l) && lines.iter().skip(1).take(2).any(|x| x.to_lowercase().contains(&l))
        }) && lines[0].to_lowercase().contains(&head.to_lowercase()) && !re(&DEPT, r"(?i)abteilung|team|service|buchhaltung|verwaltung|personal|sekretariat|klasse").is_match(&head);
        if sender.is_none() || (far && authority(&head)) || weak_sender || second {
            sender = Some(head);
        }
    }
    if sender.is_none() && !own_letter {
        sender = footer_sender(&lines);
    }
    // „Bundesagentur für Arbeit / Familienkasse Bayern Nord“: die Familienkasse schreibt
    if sender.as_deref().is_some_and(|s| s.starts_with("Bundesagentur für Arbeit")) {
        if let Some(unit) = lines.iter().take(4).find(|l| l.starts_with("Familienkasse")) {
            sender = Some(unit.to_string());
        }
    }
    let sender = sender.as_deref();
    let short = sender.map(|s| decaps(&short_sender(s)));

    // Ausweis, Pass, TÜV: fester Titel mit dem Wichtigsten – dem Ablaufdatum
    if let Some(exp) = i.ex.expiry.as_deref().and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) {
        let when = format!("{:02}/{}", exp.month(), exp.year());
        match i.ex.expiry_kind.as_str() {
            "id_card" => return Some(format!("Personalausweis (gültig bis {when})")),
            "passport" => return Some(format!("Reisepass (gültig bis {when})")),
            "tuev" => {
                return Some(match &short {
                    Some(s) => format!("{s} – Prüfbericht Hauptuntersuchung (nächste HU {when})"),
                    None => format!("Prüfbericht Hauptuntersuchung (nächste HU {when})"),
                })
            }
            _ => {}
        }
    }

    if let Some(p) = payment_notice(&lines) {
        let date = i.date.and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()).map(|d| format!(" vom {}", d.format("%d.%m.%Y"))).unwrap_or_default();
        return Some(cut_words(&format!("{p}{date}"), MAX));
    }

    // 1. Betreffzeile suchen: im Kopf bis zur Anrede
    let end = lines.iter().position(|l| is_salutation(l)).unwrap_or(lines.len()).min(45);
    let head = &lines[..end.max(1).min(lines.len())];
    static EXPLICIT: OnceLock<Regex> = OnceLock::new();
    let explicit = re(&EXPLICIT, r"(?i)^(?:betreff|betr\.|subject|thema|gegenstand|hier)\s*[:.]\s*\S");
    let mut best: Option<(i32, usize)> = None;
    for (idx, line) in head.iter().enumerate() {
        let mut score;
        if explicit.is_match(line) {
            score = 100;
        } else {
            let Some(m) = subject_word().find(line) else { continue };
            if is_label(line) || is_address(line) || is_sentence(line) || has_amount(line) || line.chars().count() > 110 {
                continue;
            }
            // „Auftraggeber: Sport Versand Online GmbH“ – Feldname mit Wert, kein Betreff
            if let Some(colon) = line.find(':') {
                let key = &line[..colon];
                if m.start() > colon && key.split_whitespace().count() <= 3 {
                    continue;
                }
                static KEYEND: OnceLock<Regex> = OnceLock::new();
                if re(&KEYEND, r"(?i)(?:nummer|nr\.?|number|no\.?|datum|date|id|zeitraum|period|betrag|amount|total|summe|kennzeichen|zeichen)\s*$").is_match(key) {
                    continue;
                }
            }
            // Datum-Zeilen mit Ort („Musterstadt, den 18.11.2026“)
            if line.contains(", den ") {
                continue;
            }
            // Zeile ist nur der Absender, kein Betreff
            if sender.is_some_and(|s| line.eq_ignore_ascii_case(s)) {
                continue;
            }
            score = 20;
            // Betreffwort am Anfang („Rechnung …“, „Ihre Rechnung …“) ist eine Überschrift
            // ganze Wörter davor (ein Wortteil wie „Abschlags|rechnung“ zählt nicht)
            let before = &line[..m.start()];
            static ORD: OnceLock<Regex> = OnceLock::new();
            let ord = re(&ORD, r"(?i)^(?:\d{1,2}\.|erste|zweite|dritte|letzte|wichtige?|neue[rs]?|vorläufige[rs]?|endgültige[rs]?|geänderte[rs]?|berichtigte[rs]?)$");
            let lead = before.rfind(char::is_whitespace).map_or(0, |p| before[..p].split_whitespace().filter(|w| !ord.is_match(w) && !w.chars().next().is_some_and(char::is_lowercase) && !w.ends_with('-')).count());
            if lead == 0 || (lead == 1 && re(&POSS_START, r"(?i)^(?:ihre?n?r?s?|unsere?n?r?|your|our|zu|zur)\b").is_match(line)) {
                score += 15;
            }
            let words = line.split_whitespace().count();
            if words <= 7 {
                score += 5;
            }
            // Wort ist nur ein Wortteil am Ende eines Feldnamens („Beitragsnummer“) → schwach
            if line.contains(':') {
                score -= 6;
            }
            score -= idx as i32 / 4;
            // Zweite Briefkopfzeile („Gesetzliche Unfallversicherung“, „Klinik für Unfallchirurgie“) ist kein Betreff
            if idx <= 2 && sender.is_some() && re(&KIND, r"(?i)^(?:versicherung|unfall|information|mitteilung|beitrag)").is_match(m.as_str()) {
                score -= 12;
            }
        }
        if best.is_none_or(|(s, _)| score > s) {
            best = Some((score, idx));
        }
    }
    static POSS_START: OnceLock<Regex> = OnceLock::new();
    // „Liebe Eltern, / Einladung zum Laternenfest“: Überschrift direkt unter der Anrede
    if best.is_none() {
        for (idx, l) in lines.iter().enumerate().take((end + 4).min(lines.len())).skip(end + 1) {
            if subject_word().is_match(l) && l.split_whitespace().count() <= 8 && !is_sentence(l) && !l.ends_with('.') && !has_amount(l) {
                best = Some((20, idx));
                break;
            }
        }
    }
    // Kurze Überschrift direkt vor der Anrede, auch ohne Betreffwort („Ihre Elternzeit“)
    if best.is_none() && end < lines.len() && end >= 1 {
        let l = lines[end - 1];
        let words = l.split_whitespace().count();
        if (1..=6).contains(&words) && !is_address(l) && !is_person_line(l, i.own) && !is_label(l) && !has_amount(l) && !l.chars().any(|c| c.is_ascii_digit()) && !l.ends_with('.') && !l.ends_with(',') && !is_sentence(l) && l.chars().next().is_some_and(char::is_uppercase) {
            best = Some((15, end - 1));
        }
    }
    let head: &[&str] = if best.is_some_and(|(_, i)| i >= head.len()) { &lines[..] } else { head };

    let mut subject = String::new();
    let mut detail = String::new();
    if let Some((_, idx)) = best {
        let line = head[idx];
        let next = head.get(idx + 1).copied();
        subject = bescheid(&strip_poss(line), next).unwrap_or_else(|| clean_subject(line, sender));
        // Nackte Überschrift („Rechnung“) + Beschreibung darunter („Malerarbeiten Wohnzimmer und Flur“)
        static CONT: OnceLock<Regex> = OnceLock::new();
        static WORK: OnceLock<Regex> = OnceLock::new();
        let cont = re(&CONT, r"(?i)^(?:(?:für|zur|zum)\b.*(?:\b(?:19|20)\d{2}\b|semester|schuljahr)|(?:schuljahr|wintersemester|sommersemester|semester|kita-jahr|kindergartenjahr|ausbildungsjahr|geschäftsjahr|wirtschaftsjahr|kalenderjahr|veranlagungsjahr)\s+(?:19|20)\d{2})");
        static FULLDATE: OnceLock<Regex> = OnceLock::new();
        let fulldate = re(&FULLDATE, r"\d{1,2}\.\d{1,2}\.\d{2,4}|geb\.|geboren");
        if let Some(n) = next.filter(|n| cont.is_match(n) && !fulldate.is_match(n) && n.split_whitespace().count() <= 7 && !has_period(&subject)) {
            // „Immatrikulationsbescheinigung“ + „für das Wintersemester 2026/27“
            let n = re(&YEARWORD_T, r"(?i)^für\s+(?:das\s+)?").replace(n.trim(), "");
            subject = format!("{subject} {n}");
        } else if subject.to_lowercase().ends_with("vertrag") && next.is_some_and(|n| re(&OBJ, r"(?i)^(?:für|über)\s+(?:die|den|das|ein|eine|einen)?\s*\p{L}").is_match(n) && n.split_whitespace().count() <= 8 && !n.chars().any(|c| c.is_ascii_digit())) {
            // „Betreuungsvertrag / für die Kindertageseinrichtung Kinderhaus Sonnenschein“
            let n = re(&OBJ2, r"(?i)^(?:für|über)\s+(?:die|den|das|ein|eine|einen)?\s*").replace(next.unwrap_or_default(), "");
            detail = clean_subject(&n, sender).replace("Kindertageseinrichtung", "Kita").replace("Kindertagesstätte", "Kita");
        } else if subject.split_whitespace().count() == 1 {
            if let Some(n) = next.filter(|n| description(n) && !is_person_line(n, i.own)) {
                let n = re(&WORK, r"(?i)^(?:erstellung|anfertigung|bearbeitung|lieferung|durchführung|ausführung)\s+(?:der|des|von|eines|einer)\s+").replace(n, "");
                detail = clean_subject(&n, sender);
            }
        }
    }

    // Reise: „Fahrkarte Passau → Hamburg“, „Buchungsbestätigung München → Lissabon“
    static TRAVEL: OnceLock<Regex> = OnceLock::new();
    if re(&TRAVEL, r"(?i)ticket|fahrkarte|flug|buchung|reservierung|reise|boarding").is_match(&subject) {
        if let Some(r) = route(&lines) {
            let both = format!("{subject} {detail}").to_lowercase();
            if both.contains("fahrkarte") {
                subject = "Fahrkarte".into();
            }
            detail = r;
        }
    }
    // Zertifikat, Teilnahmebescheinigung: wofür? („Fachkraft für Arbeitssicherheit“)
    static CERT: OnceLock<Regex> = OnceLock::new();
    if detail.is_empty() && re(&CERT, r"(?i)zertifikat|teilnahme|urkunde|zeugnis|bescheinigung").is_match(&subject) {
        if let Some(c) = course(&lines) {
            detail = c;
        }
    }
    // Nackte Rechnung: erster Posten sagt, wofür („Inspektion mit Ölwechsel“)
    if detail.is_empty() && subject.eq_ignore_ascii_case("rechnung") {
        if let Some(it) = first_item(&lines) {
            detail = it;
        }
    }

    // Lohn- und Gehaltsabrechnungen heißen immer gleich, egal wie der Arbeitgeber sie nennt
    static LOHN: OnceLock<Regex> = OnceLock::new();
    let lohn = re(&LOHN, r"(?i)(?:abrechnung|nachweis|mitteilung)\b.*\b(?:br.tto|netto|bezüge|entgelt|verdienst|gehalt|lohn)|(?:lohn|gehalts|entgelt|verdienst|bezüge)\w*(?:abrechnung|nachweis|mitteilung)|br.tto\s*/\s*netto");
    if lohn.is_match(&subject) || (i.doc_type == Some("Lohnabrechnung") && !subject.to_lowercase().contains("bescheinigung")) {
        let year = re(&YEAR_ONLY, r"\b(?:19|20)\d{2}\b").find(&subject).map(|m| m.as_str().to_string());
        subject = if subject.to_lowercase().contains("gehalt") { "Gehaltsabrechnung".into() } else { "Lohnabrechnung".into() };
        if let (Some(y), false) = (year, period_in_text(&cleaned).is_some()) {
            subject = format!("{subject} {y}");
        }
        detail.clear();
    }
    static YEAR_ONLY: OnceLock<Regex> = OnceLock::new();

    // Kein Betreff, aber eindeutig erkennbar: Kassenbon, Elternbrief, Glückwunschkarte, Einladung
    if subject.is_empty() {
        static BON: OnceLock<Regex> = OnceLock::new();
        static BON2: OnceLock<Regex> = OnceLock::new();
        static PARENTS: OnceLock<Regex> = OnceLock::new();
        static TOPIC: OnceLock<Regex> = OnceLock::new();
        if re(&BON, r"(?im)^\s*(?:summe|total|zu zahlen|gesamt)\b").is_match(&cleaned) && re(&BON2, r"(?i)\bbon\b|\bkasse\s*\d|girocard|ec-karte|rückgeld|\bbar\b|vielen dank für ihren einkauf|kassenbon").is_match(&cleaned) {
            subject = "Kassenbon".into();
        } else if lines.iter().take(8).any(|l| re(&PARENTS, r"(?i)^liebe eltern").is_match(l)) {
            subject = "Elternbrief".into();
            if let Some(t) = re(&TOPIC, r"(?i)\b(klassenfahrt|schullandheim|wandertag|elternabend|ausflug|schulfest|sommerfest|projektwoche|laternenfest|martinsumzug|weihnachtsfeier|faschingsfeier|schwimmkurs|theaterbesuch|fotograf|impfung|läuse|kopfläuse)\w*").captures(&cleaned) {
                detail = capitalize(&t[1].to_lowercase());
            }
        } else if let Some(p) = invitation(&lines) {
            return Some(cut_words(&p, MAX));
        }
    }

    // 2. Kein Betreff: Dokumentart, persönlicher Brief oder „Schreiben vom …“
    if subject.is_empty() || subject.chars().filter(|c| c.is_alphabetic()).count() < 3 {
        subject = match i.doc_type {
            Some("Arzt") => "Arztbrief".into(),
            Some("Versicherung") => "Versicherungsschreiben".into(),
            Some(t) => t.to_string(),
            None if i.ex.kind == "invoice" => "Rechnung".into(),
            None if i.ex.kind == "contract" => "Vertrag".into(),
            None => {
                if let Some(p) = invitation(&lines) {
                    return Some(cut_words(&p, MAX));
                }
                if let Some(p) = personal_letter(&lines) {
                    return Some(cut_words(&p, MAX));
                }
                match (&short, i.date.and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())) {
                    (Some(_), Some(d)) => format!("Schreiben vom {}", d.format("%d.%m.%Y")),
                    (Some(_), None) => "Schreiben".into(),
                    _ => return None,
                }
            }
        };
    }

    // Urkunden und Zeugnisse: wessen?
    static DOCS_OF: OnceLock<Regex> = OnceLock::new();
    if re(&DOCS_OF, r"(?i)urkunde|ausweis").is_match(&subject) {
        if let Some(p) = person(&cleaned) {
            subject = format!("{subject} {p}");
        }
    }

    // 3. Zeitraum
    let mut period = String::new();
    let date = i.date.and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()).or_else(|| first_date(&cleaned));
    let main = subject.split(" – ").next().unwrap_or(&subject).split(" - ").next().unwrap_or(&subject).to_string();
    if !has_period(&subject) && !has_period(&detail) && wants_period(&main, i.doc_type) {
        period = period_in_text(&cleaned).or_else(|| date.map(month_year)).unwrap_or_default();
    } else if !has_period(&subject) && !has_period(&detail) && re(&YEARLY, r"(?i)(bescheid|bescheinigung|jahres|zertifikat|zuwendungsbestätigung)").is_match(&main) && !re(&NOYEAR, r"(?i)mahnbescheid|bußgeld|vollstreckung").is_match(&main) {
        // Bescheide und Bescheinigungen gelten für ein Jahr: „Feuerstättenbescheid 2026“, „Schulbescheinigung 2026/2027“
        period = school_year(&cleaned).or_else(|| period_in_text(&cleaned).filter(|p| p.len() == 4)).or_else(|| date.map(|d| d.year().to_string())).unwrap_or_default();
    }

    // 4. Absender davor (steht er schon im Betreff, dort weg: „Beitragsrechnung ADAC Plus“ → „ADAC – Beitragsrechnung Plus“)
    let prefix = match &short {
        Some(s) => {
            let words: Vec<&str> = subject.split_whitespace().collect();
            let lower = s.to_lowercase();
            if let Some(pos) = words.iter().position(|w| w.to_lowercase() == lower) {
                let rest: Vec<&str> = words.iter().enumerate().filter(|(k, _)| *k != pos).map(|(_, w)| *w).collect();
                let rest = rest.join(" ");
                if subject_word().is_match(&rest) {
                    subject = rest;
                }
            }
            if subject.to_lowercase().contains(&lower) { None } else { Some(s.clone()) }
        }
        None => None,
    };
    let suffix = match &prefix {
        None if own_letter => to_whom.as_ref().filter(|w| !subject.contains(w.as_str())).map(|w| format!(" an {w}")).unwrap_or_default(),
        None if short.is_none() && re(&OWN_LETTER, r"(?i)kündigung|widerspruch|einspruch|antrag|anfrage|beschwerde|reklamation|widerruf").is_match(&subject) => {
            recipient(&lines).map(|r| format!(" an {r}")).unwrap_or_default()
        }
        _ => String::new(),
    };
    static OWN_LETTER: OnceLock<Regex> = OnceLock::new();

    // Zusammensetzen: passt nicht alles, wird erst der Absender abgekürzt („Technische Universität“ → „TU“),
    // dann fällt die Beschreibung weg, dann wird gekürzt
    let mut prefix = prefix;
    let full = prefix.as_ref().map_or(0, |p| p.chars().count() + 3) + join_len(&[&subject, &detail, &period]) + suffix.chars().count();
    if full > MAX {
        prefix = prefix.map(|p| abbreviate(&p));
    }
    // Beschreibung passt nicht neben einen langen Absender: Absender auf zwei Wörter
    if !detail.is_empty() && prefix.as_ref().is_some_and(|p| p.chars().count() > 25 && p.split_whitespace().count() >= 3) {
        let total = prefix.as_ref().map_or(0, |p| p.chars().count() + 3) + join_len(&[&subject, &detail, &period]) + suffix.chars().count();
        if total > MAX {
            prefix = prefix.map(|p| {
                let w: Vec<&str> = p.split_whitespace().collect();
                // Beruf + Name: Name behalten („Malerbetrieb Jens Hoffmann“ → „Jens Hoffmann“)
                if re(&TRADE, r"(?i)(?:betrieb|praxis|kanzlei|meister|büro|service|schornsteinfeger|maler|elektriker|installateur|tischler|schreiner|dachdecker|fliesenleger|steuerberater|steuerberatung|rechtsanwalt|zahnarzt|tierarzt|arzt|ärztin)$").is_match(w[0]) { w[w.len() - 2..].join(" ") } else { w[..2].join(" ") }
            });
        }
    }
    // Immer noch zu lang: Beiwörter vor dem Betreffwort weg („Letzte außergerichtliche Zahlungsaufforderung“)
    let fits = |prefix: &Option<String>, subject: &str| prefix.as_ref().map_or(0, |p| p.chars().count() + 3) + join_len(&[subject, &period]) + suffix.chars().count() <= MAX;
    if !fits(&prefix, &subject) {
        if let Some(m) = subject_word().find(&subject) {
            let start = subject[..m.start()].char_indices().rfind(|(_, c)| c.is_whitespace()).map_or(0, |(p, c)| p + c.len_utf8());
            if start > 0 {
                subject = capitalize(&subject[start..]);
            }
        }
    }
    // … und der Absender auf sein erstes Wort („EOS Deutscher Inkasso-Dienst“ → „EOS“)
    if !fits(&prefix, &subject) {
        prefix = prefix.map(|p| {
            let w: Vec<&str> = p.split_whitespace().collect();
            if w.len() >= 3 && w[0].chars().filter(|c| c.is_uppercase()).count() >= 2 { w[0].to_string() } else if w.len() >= 3 { w[..2].join(" ") } else { p }
        });
    }
    let head_len = prefix.as_ref().map_or(0, |p| p.chars().count() + 3);
    let join = |parts: &[&str]| parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(" ");
    let mut body = join(&[&subject, &detail, &period]);
    if head_len + body.chars().count() + suffix.chars().count() > MAX {
        // Beschreibung so weit kürzen, wie Platz ist („Malerarbeiten Wohnzimmer und Flur“ → „Malerarbeiten Wohnzimmer“)
        let fixed = head_len + suffix.chars().count() + subject.chars().count() + period.chars().count() + 2;
        let d = cut_words(&detail, MAX.saturating_sub(fixed));
        let d = if d.chars().count() >= 4 && d.chars().count() <= MAX.saturating_sub(fixed) { d } else { String::new() };
        body = join(&[&subject, &d, &period]);
    }
    if head_len + body.chars().count() + suffix.chars().count() > MAX {
        let room = MAX.saturating_sub(head_len + suffix.chars().count() + period.chars().count() + 1);
        body = join(&[&cut_words(&subject, room), &period]);
    }
    let body = drop_numbers(&format!("{body}{suffix}"));
    let title = match prefix {
        Some(p) => format!("{p} – {body}"),
        None => body,
    };
    let title = cut_words(title.trim(), MAX);
    (title.chars().filter(|c| c.is_alphabetic()).count() >= 4 && plausible(&title)).then_some(title)
}

/// Sicherheitsbremse: lieber den alten Titel behalten als einen kaputten setzen –
/// Lesefehler-Reste („Abrechnungszeitr aum“, „Bei tragsnachweis“, „2O26“)
fn plausible(title: &str) -> bool {
    static FRAG: OnceLock<Regex> = OnceLock::new();
    static MIX: OnceLock<Regex> = OnceLock::new();
    static SHORT: OnceLock<Regex> = OnceLock::new();
    const OK_SHORT: &[&str] = &["an", "am", "im", "in", "zu", "ab", "bis", "für", "zur", "zum", "vom", "von", "mit", "und", "der", "die", "das", "den", "dem", "des", "über", "auf", "aus", "bei", "per", "inkl", "nach", "vor", "ihr", "für", "or", "of", "to", "the", "and", "for", "gb", "tb", "kw", "st", "i", "ii", "iii", "iv", "als", "ein", "eine", "einer", "eines", "wegen", "gegen", "bzw", "oder", "ohne", "pro", "je", "ist", "um", "es", "wir", "ich", "sie", "neu", "alt", "mit", "bis", "a", "on", "by", "in", "at", "is"];
    // Großes Kurzwort + kleines Wortende: Bruchstück eines getrennten Worts
    let frag = re(&FRAG, r"\b(\p{Lu}\p{Ll}{1,3}) (\p{Ll}{4,})").captures_iter(title).any(|c| {
        !["Für", "Zur", "Zum", "Bis", "Vom", "Mit", "Ihre", "Ihr", "Neue", "Der", "Die", "Das", "Den", "Dem", "Des", "Von", "Nach", "Ab", "Am", "Im", "Auf", "Aus", "Über", "Plus", "Pro"].contains(&&c[1])
    });
    let mix = re(&MIX, r"\b\d+[OolI]\d+\b|\b\d{2,}[OolI]\b|\b[OolI]\d{2,}\b").is_match(title);
    let short = re(&SHORT, r"(?:^|\s)(\p{Ll}{1,3})(?:\s|$)").captures_iter(title).any(|c| !OK_SHORT.contains(&&c[1]));
    !frag && !mix && !short
}

static YEARWORD_T: OnceLock<Regex> = OnceLock::new();
static OBJ: OnceLock<Regex> = OnceLock::new();
static OBJ2: OnceLock<Regex> = OnceLock::new();

fn join_len(parts: &[&str]) -> usize {
    let v: Vec<&&str> = parts.iter().filter(|p| !p.is_empty()).collect();
    v.iter().map(|p| p.chars().count()).sum::<usize>() + v.len().saturating_sub(1)
}

/// Lange Behördennamen so kürzen, wie man sie spricht
fn abbreviate(name: &str) -> String {
    const ABBR: &[(&str, &str)] = &[
        ("Technische Universität", "TU"),
        ("Technischen Universität", "TU"),
        ("Ludwig-Maximilians-Universität", "LMU"),
        ("Hochschule für angewandte Wissenschaften", "HAW"),
        ("Universität", "Uni"),
        ("Deutsche Rentenversicherung", "DRV"),
        ("Allgemeine Ortskrankenkasse", "AOK"),
        ("Industrie- und Handelskammer", "IHK"),
        ("Handwerkskammer", "HWK"),
        ("Kassenärztliche Vereinigung", "KV"),
        ("Zentrum Bayern Familie und Soziales", "ZBFS"),
        ("Bundesagentur für Arbeit", "Arbeitsagentur"),
        ("Agentur für Arbeit", "Arbeitsagentur"),
        ("Landratsamt", "LRA"),
    ];
    for (long, short) in ABBR {
        if name.contains(long) {
            return name.replacen(long, short, 1);
        }
    }
    // Berufsbezeichnung vor dem Namen: „Rechtsanwälte Klein & Kollegen“ → „Klein & Kollegen“
    static JOB: OnceLock<Regex> = OnceLock::new();
    let rest = re(&JOB, r"(?i)^(?:rechtsanw(?:ä|ae)lte|rechtsanwalt(?:skanzlei)?|rechtsanwältin|anwaltskanzlei|kanzlei|steuerberatung|steuerkanzlei|zahnarztpraxis|arztpraxis|praxis|gemeinschaftspraxis|notariat|notar|ingenieurbüro|architekturbüro)\s+").replace(name, "");
    if rest.split_whitespace().count() >= 2 { rest.into_owned() } else { name.to_string() }
}

/// Zahlungsbestätigung eines Zahlungsdienstes: „PayPal – Zahlung an Musterversand“
fn payment_notice(lines: &[&str]) -> Option<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    static PROVIDER: OnceLock<Regex> = OnceLock::new();
    let r = re(&R, r"(?i)^(?:(?:betreff|subject)\s*:\s*)?(?:sie\s+haben\s+)?(?:eine\s+)?(zahlung|überweisung|geld|rückzahlung|erstattung)\s+(an|von)\s+(.+?)\s+(?:gesendet|gesandt|geschickt|überwiesen|erhalten|veranlasst)\b");
    let provider = re(&PROVIDER, r"(?i)^(paypal|klarna|stripe|wise|revolut|n26|amazon pay|apple pay|google pay|sumup|sofort|giropay|wero|paydirekt|skrill|venmo)\b");
    let head: Vec<&&str> = lines.iter().take(10).collect();
    let c = head.iter().find_map(|l| r.captures(l))?;
    let p = head.iter().find_map(|l| provider.captures(l)).map(|m| m[1].to_string())
        .or_else(|| lines.iter().find_map(|l| provider.captures(l)).map(|m| m[1].to_string()))?;
    let what = match (c[1].to_lowercase().as_str(), c[2].to_lowercase().as_str()) {
        ("rückzahlung" | "erstattung", _) => "Erstattung",
        (_, "von") => "Zahlungseingang",
        _ => "Zahlung",
    };
    let dir = if c[2].eq_ignore_ascii_case("von") { "von" } else { "an" };
    let who = short_sender(c[3].trim());
    Some(format!("{p} – {what} {dir} {who}"))
}

/// Zeile ist eine Person (Empfänger im Adressfeld): „Herrn Paul Muster“, „Familie Muster“
fn is_person_line(line: &str, own: &[String]) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    let l = line.to_lowercase();
    re(&R, r"(?i)^(?:herrn?|frau|familie|eheleute|an|z\.\s?hd\.?|c/o)\b").is_match(line) || own.iter().any(|o| mentions(&l, o))
}

/// Name kommt als ganzes Wort vor („Privat“ ja, „Privat-Haftpflichtversicherung“ nein)
fn mentions(lower_line: &str, name: &str) -> bool {
    let n = name.trim().to_lowercase();
    if n.chars().count() < 3 {
        return false;
    }
    let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric() && c != '-');
    lower_line.match_indices(&n).any(|(i, _)| edge(lower_line[..i].chars().next_back()) && edge(lower_line[i + n.len()..].chars().next()))
}

/// „Ihr Bescheid …“ → „Bescheid …“ (für die Bescheid-Regel)
fn strip_poss(line: &str) -> String {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(?i)^(?:ihre?n?r?s?|unsere?n?r?)\s+").replace(line.trim(), "").into_owned()
}

/// Wörter in Dateinamen, die nichts über den Inhalt sagen
const GENERIC: &[&str] = &[
    "scan", "scans", "scanned", "gescannt", "img", "image", "images", "bild", "foto", "photo", "pic", "picture", "dsc", "dscn", "dcim", "pxl", "mvimg", "document",
    "documents", "dokument", "dokumente", "doc", "docs", "file", "datei", "unbenannt", "untitled", "unnamed", "neu", "new", "kopie", "copy", "final", "druck", "print",
    "ausdruck", "pdf", "jpg", "jpeg", "png", "heic", "tif", "tiff", "whatsapp", "signal", "telegram", "screenshot", "bildschirmfoto", "seite", "page", "cam",
    "camscanner", "scanner", "adobe", "acrobat", "export", "download", "attachment", "anhang", "mail", "email", "e-mail", "nr", "no", "nummer", "und", "the", "from",
    "von", "vom", "at", "um", "am", "ocr", "edited", "bearbeitet", "version", "teil", "part", "original", "digital", "scansnap", "fax", "eingang", "post",
    "posteingang", "genius", "scanbot", "lens", "office", "notebloc", "tinyscanner", "iphone", "android", "samsung", "epson", "canon", "brother", "hp", "uhr",
    "dokumentenscan", "scandokument", "beleg", "belege", "rechnung", "rechnungen", "invoice", "receipt", "angebot", "offer", "quote", "quittung", "mahnung",
    "brief", "schreiben", "bescheid", "kontoauszug", "auszug", "gutschrift", "lieferschein", "bestellung", "order", "abrechnung", "police", "bescheinigung",
    "unterlagen", "unterlage", "info", "information", "januar", "februar", "märz", "april", "mai", "juni", "juli", "august", "september", "oktober", "november",
    "dezember", "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "okt", "nov", "dec", "dez", "montag", "dienstag", "mittwoch", "donnerstag",
    "freitag", "samstag", "sonntag", "vertrag", "contract", "dokumentation", "kundenkopie", "ausfertigung", "anlage", "anlagen", "re", "aw", "fw", "fwd", "wg",
];

/// Sagt dieser Titel nichts über den Inhalt? „Scan 2026-12-01“, „IMG_4711“, „Rechnung 0045123987“,
/// „Angebot 2026903854“ – oder nur der Absendername („intrum“). Alles mit einem echten Wort
/// („Mietvertrag Wohnung“, „sponsoring rahmenvertrag“) bleibt.
pub fn is_weak(title: &str, sender: Option<&str>) -> bool {
    let sender_words: Vec<String> = sender
        .map(|s| s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 3).map(str::to_string).collect())
        .unwrap_or_default();
    let sender_flat: String = sender.map(|s| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()).unwrap_or_default();
    let mut strong = 0;
    for token in title.to_lowercase().split(|c: char| !c.is_alphanumeric()) {
        let letters = token.chars().filter(|c| c.is_alphabetic()).count();
        let digits = token.chars().filter(|c| c.is_ascii_digit()).count();
        if token.is_empty() || letters <= 2 || digits * 2 >= token.chars().count() {
            continue;
        }
        // „img4711“, „scan0001“: Allerweltswort mit Nummer
        let stem: String = token.chars().filter(|c| c.is_alphabetic()).collect();
        if GENERIC.contains(&token) || (digits > 0 && GENERIC.contains(&stem.as_str())) {
            continue;
        }
        if token.chars().count() >= 3 && (sender_words.iter().any(|w| w == token) || (token.chars().count() >= 4 && sender_flat.contains(token))) {
            continue;
        }
        strong += 1;
    }
    strong == 0
}

// ---------------------------------------------------------------------------
// Lernen aus eigenen Titeln: Wer seine Vodafone-Rechnungen „Handy Rechnung 11/2026“ nennt,
// bekommt die nächste als „Handy Rechnung 12/2026“ – nicht das Standardformat.

/// Muster eines Titels: Zeitangaben werden zu Platzhaltern.
/// „Handy Rechnung 11/2026“ → „Handy Rechnung {MM}/{YYYY}“, „Strom 2025“ → „Strom {YYYY}“.
/// Ohne Zeitangabe kein Muster (sonst hießen alle Dokumente gleich).
pub fn template_of(title: &str) -> Option<String> {
    static DATE: OnceLock<Regex> = OnceLock::new();
    static MY: OnceLock<Regex> = OnceLock::new();
    static YM: OnceLock<Regex> = OnceLock::new();
    static NAME: OnceLock<Regex> = OnceLock::new();
    static YEAR: OnceLock<Regex> = OnceLock::new();
    static SHORTY: OnceLock<Regex> = OnceLock::new();
    let t = title.trim();
    let t = re(&DATE, r"\b\d{1,2}\.\d{1,2}\.(?:19|20)\d{2}\b").replace_all(t, "{DATE}");
    // 11/2026, 11.2026, 11-2026, 3/2026
    let t = re(&MY, r"\b(0[1-9]|1[0-2]|[1-9])([./-])((?:19|20)\d{2})\b").replace_all(&t, |c: &regex::Captures| {
        let m = if c[1].len() == 2 { "{MM}" } else { "{M}" };
        format!("{m}{}{{YYYY}}", &c[2])
    });
    // 2026-11, 2026_11
    let t = re(&YM, r"\b((?:19|20)\d{2})([-_.])(0[1-9]|1[0-2])\b").replace_all(&t, "{YYYY}${2}{MM}");
    // November 2026, Nov 2026, Nov. 26
    let t = re(&NAME, r"(?i)\b(januar|februar|märz|april|mai|juni|juli|august|september|oktober|november|dezember|jan|feb|mär|mrz|apr|jun|jul|aug|sep|sept|okt|nov|dez)\b(\.?)").replace_all(&t, |c: &regex::Captures| {
        let full = c[1].chars().count() > 4 || c[1].eq_ignore_ascii_case("mai") || c[1].eq_ignore_ascii_case("juni") || c[1].eq_ignore_ascii_case("juli") || c[1].eq_ignore_ascii_case("märz");
        let upper = c[1].chars().next().is_some_and(char::is_uppercase);
        let tag = match (full, upper) {
            (true, true) => "{MONTH}",
            (true, false) => "{month}",
            (false, true) => "{MON}",
            (false, false) => "{mon}",
        };
        format!("{tag}{}", &c[2])
    });
    let t = re(&YEAR, r"\b(?:19|20)\d{2}\b").replace_all(&t, "{YYYY}");
    // „{MON} 26“ – zweistellige Jahreszahl nach einem Monat
    let t = re(&SHORTY, r"(\{(?:MONTH|month|MON|mon)\}\.?\s?)(\d{2})\b").replace_all(&t, "${1}{YY}").into_owned();
    // Übrig gebliebene lange Nummern machen jedes Dokument einzigartig → kein brauchbares Muster
    if t.split(|c: char| !c.is_ascii_digit()).any(|r| r.len() >= 4) || !t.contains('{') {
        return None;
    }
    Some(t)
}

/// Zeitraum, für den ein Dokument gilt: (Monat, Jahr) – aus dem Text oder dem Datum
pub fn period_of(text: &str, date: Option<&str>) -> (Option<u32>, Option<i32>) {
    let cleaned = ocr_digits(&crate::ocrfix::clean(&crate::detect::bounded(text)));
    let date = date.and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()).or_else(|| first_date(&cleaned));
    if let Some(p) = period_in_text(&cleaned) {
        // „November 2026“, „November–Dezember 2026“
        if let Some(i) = MONTHS.iter().position(|m| p.starts_with(m)) {
            if let Some(y) = p.split_whitespace().last().and_then(|y| y.parse().ok()) {
                return (Some(i as u32 + 1), Some(y));
            }
        }
        // „11/2025–10/2026“
        if let Some((m, y)) = p.split('–').next().and_then(|a| a.split_once('/')) {
            if let (Ok(m), Ok(y)) = (m.parse(), y.parse()) {
                return (Some(m), Some(y));
            }
        }
        // „2025“: Jahr, Monat aus dem Datum
        if let Ok(y) = p.parse::<i32>() {
            return (date.map(|d| d.month()), Some(y));
        }
    }
    (date.map(|d| d.month()), date.map(|d| d.year()))
}

/// Muster mit Zeitangaben füllen
pub fn fill_template(t: &str, month: Option<u32>, year: Option<i32>, date: Option<&str>) -> Option<String> {
    const SHORT: [&str; 12] = ["Jan", "Feb", "Mär", "Apr", "Mai", "Jun", "Jul", "Aug", "Sep", "Okt", "Nov", "Dez"];
    let mut out = t.to_string();
    if out.contains("{DATE}") {
        let d = NaiveDate::parse_from_str(date?, "%Y-%m-%d").ok()?;
        out = out.replace("{DATE}", &d.format("%d.%m.%Y").to_string());
    }
    if ["{MM}", "{M}", "{MONTH}", "{month}", "{MON}", "{mon}"].iter().any(|k| out.contains(k)) {
        let m = month? as usize;
        if !(1..=12).contains(&m) {
            return None;
        }
        out = out
            .replace("{MM}", &format!("{m:02}"))
            .replace("{M}", &m.to_string())
            .replace("{MONTH}", MONTHS[m - 1])
            .replace("{month}", &MONTHS[m - 1].to_lowercase())
            .replace("{MON}", SHORT[m - 1])
            .replace("{mon}", &SHORT[m - 1].to_lowercase());
    }
    if out.contains("{YYYY}") || out.contains("{YY}") {
        let y = year?;
        out = out.replace("{YYYY}", &y.to_string()).replace("{YY}", &format!("{:02}", y % 100));
    }
    (!out.contains('{')).then_some(out)
}

/// Gelernter Titel aus den bisherigen eigenen Titeln desselben Absenders (neueste zuerst).
/// Mindestens zwei Beispiele mit demselben Muster, und das Muster muss die Mehrheit sein –
/// sonst gibt es keine eindeutige Gewohnheit und die Regeln entscheiden.
pub fn learned(examples: &[String], text: &str, date: Option<&str>) -> Option<String> {
    let recent: Vec<Option<String>> = examples.iter().take(8).map(|t| template_of(t)).collect();
    let mut counts: Vec<(String, usize)> = Vec::new();
    for t in recent.iter().flatten() {
        match counts.iter_mut().find(|(x, _)| x == t) {
            Some(c) => c.1 += 1,
            None => counts.push((t.clone(), 1)),
        }
    }
    // Bei Gleichstand gewinnt das zuletzt benutzte Muster (steht vorne)
    let (best, n) = counts.into_iter().fold(None::<(String, usize)>, |acc, c| match acc {
        Some(a) if a.1 >= c.1 => Some(a),
        _ => Some(c),
    })?;
    if n < 2 || n * 2 < recent.len() {
        return None;
    }
    let (month, year) = period_of(text, date);
    let title = fill_template(&best, month, year, date)?;
    // Genau derselbe Titel existiert schon (z. B. Monat nicht erkannt) → lieber nicht
    (!examples.iter().any(|e| e == &title)).then_some(title)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titel(text: &str, doc_type: Option<&str>, sender: Option<&str>) {
        generate(&Input { text, sender, doc_type, date: None, ex: &Extracted::default(), own: &[] });
    }

    #[test]
    fn riesige_zeilen_bremsen_nicht() {
        let start = std::time::Instant::now();
        clean_subject(&"Re: ".repeat(200_000), Some("Telekom"));
        short_sender(&"Firma GmbH ".repeat(100_000));
        for text in [format!("Betreff: {}", "Re: Ihr Schreiben vom ".repeat(50_000)), format!("Von: {}<a@b.de>\nBetreff: Hallo", "Firma GmbH ".repeat(50_000))] {
            titel(&text, None, None);
        }
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    }

    /// Zeichen, die beim Kleinschreiben ihre Länge ändern, und geschützte Leerzeichen
    #[test]
    fn sonderzeichen_stuerzen_nicht_ab() {
        for name in ["A\u{212A}\u{212A}", "GROẞ", "İİ"] {
            for s in ["Akkü Rechnung", "groß Rechnung für März", "i̇i̇ Rechnung"] {
                clean_subject(s, Some(name));
            }
        }
        let long = format!("Rechnung\u{a0}{}", "wort\u{a0}".repeat(40));
        titel("Betreff: Rechnung Nummer 4711 vom 01.12.2026", Some(&long), Some(&long));
        titel(&format!("Betreff: {}\u{a0}Zahlungsaufforderung", "Letzte\u{a0}außergerichtliche\u{a0}".repeat(4)), None, Some("Telekom"));
    }

    #[test]
    fn weak_names() {
        for t in ["Scan 2026-12-01", "IMG_4711", "img4711", "scan0001", "Dokument", "Angebot 2026903854", "Rechnung 0045123987", "PXL 20261201 103512", "WhatsApp Image 2026-12-01 at 10.12.33", "Unbenannt 3", "doc00123420261201", "CamScanner 12-01-2026 10.12", "Rechnung Dezember 2026", "Bildschirmfoto 2026-12-01 um 10.12.33"] {
            assert!(is_weak(t, None), "{t}");
        }
        assert!(is_weak("intrum", Some("Intrum Deutschland GmbH")));
        assert!(is_weak("nexora", Some("NexoraHost")));
        for t in ["Mietvertrag Wohnung", "sponsoring ramenvertrag", "Hs Arbeitsvertrag", "Steuer 2025 Belege Handwerker", "sponsoringvertrag dh agrar nexorahost 2026 final", "HDI Altersversorgung", "Kooperationsvereinbarung"] {
            assert!(!is_weak(t, None), "{t}");
        }
    }

    #[test]
    fn senders_short() {
        assert_eq!(short_sender("Telefónica Germany GmbH & Co. OHG"), "Telefónica");
        assert_eq!(short_sender("Otto (GmbH & Co KG)"), "Otto");
        assert_eq!(short_sender("Allianz Versicherungs-AG"), "Allianz");
        assert_eq!(short_sender("Dr. med. dent. Sabine Huber"), "Dr. Sabine Huber");
        assert_eq!(short_sender("Vodafone Deutschland GmbH"), "Vodafone");
        assert_eq!(short_sender("ADAC e.V."), "ADAC");
        assert_eq!(short_sender("Amazon EU S.à r.l."), "Amazon");
        assert_eq!(short_sender("Barclays Bank Ireland PLC"), "Barclays Bank");
        assert_eq!(short_sender("Finanzamt Musterstadt"), "Finanzamt Musterstadt");
        assert_eq!(short_sender("1&1 Telecom GmbH"), "1&1 Telecom");
    }

    #[test]
    fn lernen() {
        assert_eq!(template_of("Handy Rechnung 11/2026").as_deref(), Some("Handy Rechnung {MM}/{YYYY}"));
        assert_eq!(template_of("Strom 2025").as_deref(), Some("Strom {YYYY}"));
        assert_eq!(template_of("Vodafone Rechnung November 2026").as_deref(), Some("Vodafone Rechnung {MONTH} {YYYY}"));
        assert_eq!(template_of("2026-11 Telekom").as_deref(), Some("{YYYY}-{MM} Telekom"));
        assert_eq!(template_of("Rechnung 4471123"), None);
        assert_eq!(template_of("Mietvertrag Wohnung"), None);
        let ex = vec!["Handy Rechnung 11/2026".to_string(), "Handy Rechnung 10/2026".to_string(), "Handy Rechnung 09/2026".to_string()];
        assert_eq!(learned(&ex, "Ihre Rechnung für Dezember 2026", Some("2026-12-03")).as_deref(), Some("Handy Rechnung 12/2026"));
        // Nur ein Beispiel: keine Gewohnheit
        assert_eq!(learned(&ex[..1], "Ihre Rechnung für Dezember 2026", Some("2026-12-03")), None);
        // Uneinheitlich: Regeln entscheiden
        let mixed = vec!["Handy 11/2026".to_string(), "Rechnung Vodafone Okt".to_string(), "Vodafone".to_string(), "Handy 09/2026".to_string(), "Sonstiges".to_string()];
        assert_eq!(learned(&mixed, "Rechnung Dezember 2026", Some("2026-12-03")), None);
        // Gleicher Titel gibt es schon → nicht doppelt
        assert_eq!(learned(&ex, "Ihre Rechnung für November 2026", Some("2026-11-03")), None);
        // Jahresmuster
        let y = vec!["Stadtwerke Strom 2025".to_string(), "Stadtwerke Strom 2024".to_string()];
        assert_eq!(learned(&y, "Jahresabrechnung Abrechnungszeitraum 01.01.2026 – 31.12.2026", Some("2027-01-15")).as_deref(), Some("Stadtwerke Strom 2026"));
    }

    #[test]
    fn bescheide() {
        assert_eq!(bescheid("Bescheid für 2025 über Einkommensteuer und Solidaritätszuschlag", None).as_deref(), Some("Einkommensteuerbescheid 2025"));
        assert_eq!(bescheid("Bescheid über Gewerbesteuer für 2025", None).as_deref(), Some("Gewerbesteuerbescheid 2025"));
        assert_eq!(bescheid("Bescheid über die Elternbeiträge für das Kita-Jahr 2026/2027", None).as_deref(), Some("Bescheid über Elternbeiträge 2026/2027"));
    }

    #[test]
    fn cleaning() {
        assert_eq!(clean_subject("Ihre Rechnung für Dezember 2026", None), "Rechnung Dezember 2026");
        assert_eq!(clean_subject("Rechnung Nr. 2026-1187", None), "Rechnung");
        assert_eq!(clean_subject("Kreditkartenabrechnung vom 28.11.2026", None), "Kreditkartenabrechnung");
        assert_eq!(clean_subject("Mieterhöhungsverlangen nach § 558 BGB", None), "Mieterhöhungsverlangen");
        assert_eq!(clean_subject("Kontoauszug 12/2026   Blatt 1", None), "Kontoauszug 12/2026");
        assert_eq!(clean_subject("Ihre Telekom Mobilfunk Rechnung", Some("Telekom Deutschland GmbH")), "Mobilfunk Rechnung");
        assert_eq!(clean_subject("Invoice no. 082000123456", None), "Rechnung");
        assert_eq!(clean_subject("Betreff: Ihre Anfrage vom 3. Dezember 2026 – Angebot Dachsanierung", None), "Angebot Dachsanierung");
        assert_eq!(bescheid("Bescheid für 2025", Some("über Einkommensteuer, Solidaritätszuschlag und Kirchensteuer")).as_deref(), Some("Einkommensteuerbescheid 2025"));
    }
}
