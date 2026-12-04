//! Erkennt Absender und Dokumentart direkt aus dem Text – auch bei einer frischen Installation,
//! in der es noch keine Absender, Regeln oder Gelerntes gibt. Ohne KI, nur mit Regeln, die
//! für deutsche Briefe, Rechnungen und Verträge passen. Läuft in Millisekunden.

use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("Regex"))
}

/// Wörter, die nie ein Absender sind (Überschriften, Anreden, Feldnamen)
const NOT_A_NAME: &[&str] = &[
    "rechnung", "seite", "datum", "herr", "frau", "herrn", "familie", "kundennummer", "rechnungsnummer", "vertragsnummer", "betreff", "telefon", "fax", "e-mail",
    "email", "internet", "kunde", "kundin", "an", "von", "per", "mahnung", "vertrag", "gutschrift", "angebot", "lieferschein", "kontoauszug", "bescheid",
    "sehr geehrte", "sehr geehrter", "sehr geehrte damen und herren", "hallo", "guten tag", "ihre rechnung", "ihr vertrag", "ihre bestellung", "bestellung",
    "quittung", "beleg", "abrechnung", "steuernummer", "ust-idnr", "iban", "bic", "bankverbindung", "postfach", "deutschland", "germany", "absender",
];

/// Freemailer und Allerweltsdomains: aus denen lässt sich kein Absender ableiten
const MAIL_PROVIDERS: &[&str] = &[
    "gmail", "googlemail", "gmx", "web", "t-online", "outlook", "hotmail", "live", "yahoo", "icloud", "me", "posteo", "mail", "freenet", "aol", "arcor", "online",
    "mailbox", "protonmail", "proton", "ionos", "google", "microsoft", "apple", "paypal", "bit", "linkedin", "facebook", "instagram", "youtube", "twitter", "x",
];

/// Zeilen mit Bankdaten: Banknamen dort sind die Bank des Absenders, nicht der Absender
fn is_bank_line(line: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(?i)\b(iban|bic|swift|blz|bankverbindung|konto(nr|nummer)?|kreditinstitut|sparkasse|volksbank|raiffeisen|commerzbank|postbank|deutsche bank|bank\b)").is_match(line)
}

fn clean(name: &str) -> Option<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = name.trim_matches(|c: char| !c.is_alphanumeric() && c != ')' && c != '.').trim().to_string();
    let letters = name.chars().filter(|c| c.is_alphabetic()).count();
    if letters < 3 || name.chars().count() > 60 {
        return None;
    }
    // Überwiegend Ziffern/Zeichen (OCR-Müll, Nummern) → kein Name
    if letters * 2 < name.chars().count() {
        return None;
    }
    let lower = name.to_lowercase();
    if NOT_A_NAME.contains(&lower.as_str()) || lower.starts_with("sehr geehrte") || lower.starts_with("seite ") {
        return None;
    }
    Some(name)
}

/// Füllwörter vor dem eigentlichen Namen weglassen: „Ihre Rechnung Vodafone GmbH“ → „Vodafone GmbH“
fn strip_lead(name: &str) -> String {
    const LEAD: &[&str] = &[
        "ihre", "ihr", "ihrer", "unsere", "unser", "rechnung", "von", "der", "die", "das", "den", "dem", "an", "bei", "sitz", "firma", "absender", "mit", "für",
        "und", "kunde", "vertrag", "angebot", "mahnung", "gutschrift", "betreff", "re", "aw", "fwd", "wg", "im", "auftrag", "namens", "durch", "hiermit",
    ];
    let words: Vec<&str> = name.split_whitespace().collect();
    let skip = words.iter().take_while(|w| LEAD.contains(&w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase().as_str())).count();
    // Die Rechtsform allein ist kein Name
    if skip + 1 >= words.len() {
        return name.to_string();
    }
    words[skip..].join(" ")
}

/// Firmenname mit Rechtsform, z. B. „Vodafone GmbH“, „Allianz Versicherungs-AG“, „Muster e. V.“
fn company_regex() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(
        &R,
        r"(?x)
        \b([A-ZÄÖÜ0-9][\w&.\-+']*(?:[\x20\t]+(?:&[\x20\t]+)?[A-ZÄÖÜ0-9][\w&.\-+']*){0,4}
        [\x20\t-]*
        (?:GmbH[\x20\t]*&[\x20\t]*Co\.?[\x20\t]*KG|gGmbH|GmbH|mbH|AG|KGaA|KG|SE|OHG|GbR|UG(?:[\x20\t]*\(haftungsbeschränkt\))?|e\.[\x20\t]?V\.|eG|Ltd\.?|Limited|Inc\.?|LLC|S\.A\.|B\.V\.|S\.à[\x20\t]r\.l\.))
        (?:[^\w]|$)",
    )
}

/// Absender eines Dokuments, oder nichts, wenn er nicht sicher genug zu erkennen ist.
/// `own` sind eigene Namen (Bereich, Nutzer), die nie als Absender gelten – das ist der Empfänger.
pub fn sender(text: &str, own: &[String]) -> Option<String> {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.is_empty() {
        return None;
    }
    // Eigener Name als ganze Wörter („Paul Muster“ in „Herrn Paul Muster“), nicht als
    // Wortteil – sonst wäre „Paulaner GmbH“ für Nutzer „paul“ gesperrt.
    let words = |s: &str| s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() >= 2).map(str::to_string).collect::<Vec<_>>();
    let own_words: Vec<Vec<String>> = own.iter().map(|o| words(o)).filter(|w| !w.is_empty() && w.iter().map(String::len).sum::<usize>() >= 3).collect();
    let is_own = |name: &str| {
        let n = words(name);
        own_words.iter().any(|o| o.iter().all(|w| n.contains(w)) || (!n.is_empty() && n.iter().all(|w| o.contains(w))))
    };
    let head: Vec<&str> = lines.iter().take(25).copied().collect();
    let foot: Vec<&str> = lines.iter().rev().take(15).copied().collect();

    // 1. Absenderzeile über dem Adressfeld: „Vodafone GmbH · Ferdinand-Braun-Platz 1 · 40549 Düsseldorf“
    static SEP: OnceLock<Regex> = OnceLock::new();
    let sep = re(&SEP, r"\s*(?:·|•|\||∙|‧|–|—|\s-\s|,)\s*");
    static PLZ: OnceLock<Regex> = OnceLock::new();
    let plz = re(&PLZ, r"\b\d{5}\s+[A-ZÄÖÜ]");
    for line in head.iter().take(15) {
        let parts: Vec<&str> = sep.split(line).filter(|p| !p.trim().is_empty()).collect();
        if parts.len() >= 3 && plz.is_match(line) && !is_bank_line(line) {
            if let Some(name) = clean(parts[0]).filter(|n| !is_own(n) && !n.chars().next().is_some_and(|c| c.is_ascii_digit())) {
                return Some(name);
            }
        }
    }

    // 2. Firmen mit Rechtsform: Kopf und Fußzeile zählen doppelt, Bankzeilen gar nicht
    let mut score: HashMap<String, (usize, usize)> = HashMap::new(); // Name → (Punkte, erste Stelle)
    for (i, line) in lines.iter().enumerate() {
        if is_bank_line(line) {
            continue;
        }
        let weight = if i < 25 || i + 15 >= lines.len() { 2 } else { 1 };
        for c in company_regex().captures_iter(line) {
            let Some(name) = clean(&strip_lead(&c[1])) else { continue };
            if is_own(&name) {
                continue;
            }
            let e = score.entry(name).or_insert((0, i));
            e.0 += weight;
        }
    }
    if let Some((name, _)) = score.into_iter().max_by(|a, b| a.1 .0.cmp(&b.1 .0).then(b.1 .1.cmp(&a.1 .1))) {
        return Some(name);
    }

    // 3. Internetadresse oder E-Mail-Domain des Absenders: „www.telekom.de“ → „Telekom“
    static DOMAIN: OnceLock<Regex> = OnceLock::new();
    let domain = re(&DOMAIN, r"(?i)(?:www\.|@|https?://)([a-z0-9äöü][a-z0-9äöü\-]{1,40})\.(?:de|com|at|ch|eu|net|org|info|biz|io|shop|online)\b");
    let mut domains: HashMap<String, usize> = HashMap::new();
    for line in head.iter().chain(foot.iter()) {
        for c in domain.captures_iter(line) {
            let d = c[1].to_lowercase();
            if !MAIL_PROVIDERS.contains(&d.as_str()) {
                *domains.entry(d).or_default() += 1;
            }
        }
    }
    if let Some((d, _)) = domains.into_iter().max_by_key(|(_, n)| *n) {
        let mut chars = d.chars();
        let pretty: String = chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default();
        if let Some(name) = clean(&pretty).filter(|n| !is_own(n)) {
            return Some(name);
        }
    }

    // 4. Briefkopf: kurze erste Zeile, nur Wörter mit großem Anfangsbuchstaben („Allianz Versicherung“)
    let first = head[0];
    let plain = first.chars().all(|c| c.is_alphabetic() || c == ' ' || c == '&' || c == '-' || c == '.');
    let capitalized = first.split_whitespace().all(|w| w.chars().next().is_some_and(|c| c.is_uppercase() || c == '&'));
    if first.chars().count() <= 40 && plain && capitalized && first.split_whitespace().count() <= 4 {
        if let Some(name) = clean(first).filter(|n| !is_own(n)) {
            return Some(name);
        }
    }
    None
}

/// Derselbe Absender, nur anders geschrieben? „Stadtwerke Musterstadt“ = „Stadtwerke
/// Musterstadt GmbH“, „Allianz Versicherung“ = „Allianz Versicherungs-AG“. Bewusst streng:
/// Rechtsform und Satzzeichen zählen nicht, sonst höchstens zwei Buchstaben Unterschied am Ende.
pub fn same_company(a: &str, b: &str) -> bool {
    const FORMS: &[&str] = &["gmbh", "mbh", "ggmbh", "ag", "kg", "kgaa", "se", "ohg", "gbr", "ug", "ev", "eg", "co", "ltd", "limited", "inc", "llc", "haftungsbeschränkt"];
    let squash = |s: &str| -> String {
        s.to_lowercase()
            .replace("e. v.", "ev")
            .replace("e.v.", "ev")
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty() && !FORMS.contains(w))
            .collect::<String>()
    };
    let (a, b) = (squash(a), squash(b));
    let (short, long) = if a.chars().count() <= b.chars().count() { (a, b) } else { (b, a) };
    short.chars().count() >= 5 && long.starts_with(&short) && long.chars().count() - short.chars().count() <= 2
}

/// Dokumentart aus Überschrift und Anfang des Textes. Spezielle Arten zuerst
/// („Mahnung“ steht oft neben „Rechnung“, gemeint ist aber die Mahnung).
pub fn doc_type(title: &str, text: &str, kind: &str) -> Option<&'static str> {
    const TYPES: &[(&str, &str)] = &[
        (r"mahnung|zahlungserinnerung|letzte erinnerung", "Mahnung"),
        (r"gutschrift|rückerstattung", "Gutschrift"),
        (r"kündigungsbestätigung|bestätigung (?:ihrer|der) kündigung|^[ \t]*kündigung", "Kündigung"),
        (r"lohnabrechnung|gehaltsabrechnung|entgeltabrechnung|verdienstabrechnung|bezügemitteilung", "Lohnabrechnung"),
        (r"kontoauszug|kontostand|umsatzübersicht", "Kontoauszug"),
        (r"(?:steuer|einkommensteuer|grundsteuer|beitrags|renten|bewilligungs|leistungs|änderungs|feststellungs|zuwendungs|gebühren)bescheid|^[ \t]*bescheid\b", "Bescheid"),
        (r"versicherungsschein|police|nachtrag zum versicherungsschein|beitragsrechnung", "Versicherung"),
        (r"auftragsbestätigung|bestellbestätigung", "Bestellung"),
        (r"lieferschein", "Lieferschein"),
        (r"angebot|kostenvoranschlag", "Angebot"),
        (r"jahresabrechnung|verbrauchsabrechnung|nebenkostenabrechnung|betriebskostenabrechnung|abschlagsrechnung", "Abrechnung"),
        (r"rechnung|invoice|rechnungsnummer|rechnungsdatum", "Rechnung"),
        (r"quittung|kassenbon|kassenbeleg|zahlungsbeleg", "Quittung"),
        (r"vertrag|vereinbarung", "Vertrag"),
        (r"arztbrief|befund|attest|arbeitsunfähigkeitsbescheinigung|rezept", "Arzt"),
        (r"zeugnis|bescheinigung|zertifikat|urkunde", "Bescheinigung"),
    ];
    static RES: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    let res = RES.get_or_init(|| TYPES.iter().map(|(p, n)| (Regex::new(&format!(r"(?im)(?:\b|^)(?:{p})\b")).expect("Regex"), *n)).collect());
    // Nur der Anfang zählt: weiter unten steht z. B. „Vertrag“ in fast jeder Rechnung
    let end = text.char_indices().nth(1200).map_or(text.len(), |(i, _)| i);
    let head = format!("{title}\n{}", &text[..end]);
    if let Some((_, name)) = res.iter().find(|(r, _)| r.is_match(&head)) {
        return Some(name);
    }
    match kind {
        "invoice" => Some("Rechnung"),
        "contract" => Some("Vertrag"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn senders() {
        let own = vec!["Paul Muster".to_string()];
        let letter = "Vodafone GmbH · Ferdinand-Braun-Platz 1 · 40549 Düsseldorf\nHerrn\nPaul Muster\nHauptstr. 1\n12345 Musterstadt\nRechnung\nBankverbindung: Deutsche Bank AG IBAN DE00";
        assert_eq!(sender(letter, &own).as_deref(), Some("Vodafone GmbH"));
        let footer = "Ihre Rechnung\nSehr geehrter Herr Muster,\nText\nText\nStadtwerke Musterstadt GmbH, Sitz Musterstadt\nSparkasse Musterstadt AG IBAN DE00\nStadtwerke Musterstadt GmbH";
        assert_eq!(sender(footer, &own).as_deref(), Some("Stadtwerke Musterstadt GmbH"));
        assert_eq!(sender("Telekom\nRechnung Nr. RE-1\nKundennummer: 4713-2", &own).as_deref(), Some("Telekom"));
        assert_eq!(sender("Rechnung\n12.01.2024\nService: www.check24.de", &own).as_deref(), Some("Check24"));
        assert_eq!(sender("Fragen? max@gmail.com\n12345", &own), None);
        assert_eq!(sender("Ihre Rechnung Vodafone GmbH\nText", &own).as_deref(), Some("Vodafone GmbH"));
        let own = vec!["paul".to_string()];
        assert_eq!(sender("Paulaner Brauerei GmbH\nRechnung", &own).as_deref(), Some("Paulaner Brauerei GmbH"));
        let allianz = "Allianz\n\nAllianz Versicherungs-AG, 10900 Berlin\n\nHerrn Paul Muster Versicherungsschein-Nr. AS-55/1234\nNachtrag\nAllianz Versicherungs-AG - Vorsitzender des Aufsichtsrats: Max Beispiel - Sitz München";
        assert_eq!(sender(allianz, &own).as_deref(), Some("Allianz Versicherungs-AG"));
        // Der Empfänger (eigene Firma) ist nie der Absender
        let own = vec!["NexoraHost".to_string()];
        assert_eq!(sender("NexoraHost GmbH\nRechnung\nHetzner Online GmbH\nHetzner Online GmbH", &own).as_deref(), Some("Hetzner Online GmbH"));
    }

    #[test]
    fn same_companies() {
        assert!(same_company("Stadtwerke Musterstadt", "Stadtwerke Musterstadt GmbH"));
        assert!(same_company("Allianz Versicherung", "Allianz Versicherungs-AG"));
        assert!(same_company("Muster e. V.", "Muster eV"));
        assert!(!same_company("Telekom", "Telekommunikation GmbH"));
        assert!(!same_company("Vodafone", "Telekom"));
        assert!(!same_company("AOK", "AOK Bayern"));
    }

    #[test]
    fn types() {
        assert_eq!(doc_type("Scan", "Vodafone\nRechnung Nr. RE-1", ""), Some("Rechnung"));
        assert_eq!(doc_type("Scan", "Zahlungserinnerung zur Rechnung 4711", "invoice"), Some("Mahnung"));
        assert_eq!(doc_type("Steuerbescheid 2024", "", ""), Some("Bescheid"));
        assert_eq!(doc_type("x", "nichts", "contract"), Some("Vertrag"));
        assert_eq!(doc_type("x", "nichts", ""), None);
        assert_eq!(doc_type("x", "Rechnung\nBitte geben Sie uns Bescheid zu Ihrer Bestellung", ""), Some("Rechnung"));
        assert_eq!(doc_type("x", "Kündigung\nhiermit kündige ich", ""), Some("Kündigung"));
    }
}
