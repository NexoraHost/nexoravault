//! Erkennt Absender und Dokumentart direkt aus dem Text – auch bei einer frischen Installation,
//! in der es noch keine Absender, Regeln oder Gelerntes gibt. Ohne KI, nur mit Regeln, die
//! für deutsche Briefe, Rechnungen und Verträge passen. Läuft in Millisekunden.

use regex::Regex;
use std::borrow::Cow;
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

/// Längste Zeile (Zeichen), die beim Erkennen angesehen wird – der Rest der Zeile zählt nicht
const MAX_LINE: usize = 2000;
/// Längster Text (Byte): darüber genügen Anfang und Ende, dort stehen Briefkopf und Fußzeile
const MAX_TEXT: usize = 400_000;

/// Text für die Erkennung begrenzen: Präparierte Dokumente mit einer einzigen Riesenzeile
/// sollen die Regeln nicht minutenlang beschäftigen. Normale Briefe bleiben unverändert.
pub fn bounded(text: &str) -> Cow<'_, str> {
    let mut out = Cow::Borrowed(text);
    if text.len() > MAX_TEXT {
        let mut a = MAX_TEXT / 4 * 3;
        while !text.is_char_boundary(a) {
            a -= 1;
        }
        let mut b = text.len() - MAX_TEXT / 4;
        while !text.is_char_boundary(b) {
            b += 1;
        }
        out = Cow::Owned(format!("{}\n{}", &text[..a], &text[b..]));
    }
    if out.lines().any(|l| l.len() > MAX_LINE) {
        let cut: Vec<&str> = out.lines().map(|l| l.char_indices().nth(MAX_LINE).map_or(l, |(i, _)| &l[..i])).collect();
        out = Cow::Owned(cut.join("\n"));
    }
    out
}

/// Steht `prefix` (Groß-/Kleinschreibung egal) am Anfang von `s`? Dann die Länge in `s` in Byte.
/// Nicht einfach `prefix.len()`: Manche Zeichen ändern beim Umwandeln ihre Länge („ẞ“, „İ“).
pub fn prefix_len(s: &str, prefix: &str) -> Option<usize> {
    let mut want = prefix.chars().flat_map(char::to_lowercase).peekable();
    for (i, c) in s.char_indices() {
        if want.peek().is_none() {
            return Some(i);
        }
        for l in c.to_lowercase() {
            if want.next() != Some(l) {
                return None;
            }
        }
    }
    want.peek().is_none().then_some(s.len())
}

/// Zeile mit Kontodaten (nicht bloß ein Bankname): „Bankverbindung: Sparkasse … IBAN …“
fn is_account_line(line: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"(?i)\b(iban|bic|swift|blz|bankverbindung|konto(nr|nummer)?|kreditinstitut)\b").is_match(line)
}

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
        (?:GmbH[\x20\t]*&[\x20\t]*Co\.?[\x20\t]*(?:KG|OHG)|PartG(?:[\x20\t]*mbB)?|mbB|SARL|S\.A\.R\.L\.|e\.[\x20\t]?K\.|e\.[\x20\t]?Kfm\.|gGmbH|GmbH|mbH|AG|KGaA|KG|SE|OHG|GbR|UG(?:[\x20\t]*\(haftungsbeschränkt\))?|e\.[\x20\t]?V\.|eG|a\.[\x20\t]?G\.|AöR|PLC|plc|Ltd\.?|Limited|Inc\.?|LLC|S\.A\.|N\.V\.|B\.V\.|S\.p\.A\.|S\.à[\x20\t]r\.l\.))
        (?:[^\w]|$)",
    )
}

/// „12345 Musterstadt“, „4711 …“: beginnt mit einer reinen Zahl (anders als „1&1“, „3M“)
fn starts_with_number(name: &str) -> bool {
    name.split_whitespace().next().is_some_and(|w| w.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// Straße („Kaiserplatz“, „Promenadeplatz 2“) oder Abteilung („Rathaus“, „Stadtkasse“,
/// „Direktion Landshut“) statt Absendername
fn is_street_or_unit(part: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(
        &R,
        r"(?i)(?:straße|strasse|str\.|weg|platz|allee|gasse|ring|damm|ufer|chaussee|steig|pfad)\s*\d*\s*[a-z]?$|^(?:rathaus|stadtkasse|kreiskasse|kämmerei|steueramt|direktion|regionaldirektion|bezirksdirektion|landesdirektion|geschäftsstelle|filiale|niederlassung|zweigstelle|kundenservice|kundencenter|servicecenter|service-center|hauptverwaltung|zentrale|verwaltung)\b",
    )
    .is_match(part.trim())
}

/// Zeile ist eine Funktion/Rolle, kein Name: „Der Bürgermeister“, „Inh. Peter Schmidt“
fn is_role(part: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(
        &R,
        r"(?i)^(?:inh\.|inhaber(?:in)?\b|der\s+(?:ober)?bürgermeister|die\s+(?:ober)?bürgermeisterin|der\s+landrat|die\s+landrätin|der\s+präsident|die\s+präsidentin|der\s+vorstand|abteilung\b|fachbereich\b|referat\b|geschäftsführ|vertreten\s+durch|i\.\s?a\.|z\.\s?hd\.|ordnungsamt|bußgeldstelle|steuerverwaltung)",
    )
    .is_match(part.trim())
}

/// Sieht die Zeile wie ein Name im Briefkopf aus? Kurz, ohne Ziffern, Wörter groß geschrieben
/// (Titel wie „Dr. med. dent.“ dürfen klein sein).
fn header_name(line: &str) -> bool {
    let plain = line.chars().all(|c| c.is_alphabetic() || " &-.'".contains(c));
    let words: Vec<&str> = line.split_whitespace().collect();
    const SMALL: &[&str] = &["am", "an", "der", "die", "das", "dem", "den", "im", "in", "von", "vom", "zum", "zur", "und", "für", "auf", "bei"];
    let capitalized = words.first().is_some_and(|w| w.chars().next().is_some_and(|c| c.is_uppercase() || c.is_ascii_digit()) || w.ends_with('.'))
        && words.iter().all(|w| w.chars().next().is_some_and(|c| c.is_uppercase() || c == '&') || w.ends_with('.') || SMALL.contains(w));
    line.chars().count() <= 50 && plain && capitalized && (1..=6).contains(&words.len()) && words.iter().any(|w| w.chars().count() >= 3 && !w.ends_with('.'))
}

/// Behörden, Banken, Kassen: oft ohne Rechtsform, stehen aber oben im Briefkopf
fn is_institution(line: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(
        &R,
        r"(?i)^(?:sparkasse|kreissparkasse|stadtsparkasse|volksbank|raiffeisenbank|vr[\s-]bank|commerzbank|postbank|deutsche bank|finanzamt|hauptzollamt|zollamt|stadt|landeshauptstadt|gemeinde|markt|landratsamt|landkreis|kreis|kreisverwaltung|bezirksamt|standesamt|amtsgericht|landgericht|jobcenter|agentur für arbeit|bundesagentur|familienkasse|deutsche rentenversicherung|rentenversicherung|krankenkasse|aok|techniker krankenkasse|barmer|dak|ikk|bkk|knappschaft|polizei|bürgeramt|einwohnermeldeamt|kfz-zulassungsstelle|zulassungsstelle|universität|hochschule|ard zdf|beitragsservice)\b",
    )
    .is_match(line.trim())
}

/// Zweite Kopfzeile, die zum Namen gehört: „ARD ZDF Deutschlandradio“ + „Beitragsservice“
fn name_suffix(line: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    let l = line.trim();
    !l.contains(' ') && re(&R, r"(?i)^\p{Lu}\w*(?:service|verwaltung|kasse|zentrale|stelle)$").is_match(l)
}

/// Absender eines Dokuments, oder nichts, wenn er nicht sicher genug zu erkennen ist.
/// `own` sind eigene Namen (Bereich, Nutzer), die nie als Absender gelten – das ist der Empfänger.
pub fn sender(text: &str, own: &[String]) -> Option<String> {
    let text = bounded(text);
    let text = crate::ocrfix::clean(&text);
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
    let sep = re(&SEP, r"\s*(?:·|•|\||∙|‧|–|—|»|«|\s[-:]\s|\s\.-|\.-\s|,)\s*|\s+-[’'‘]");
    static PLZ: OnceLock<Regex> = OnceLock::new();
    let plz = re(&PLZ, r"\b\d{5}\.?\s+[A-ZÄÖÜ]");
    for (i, line) in head.iter().enumerate().take(15) {
        let parts: Vec<&str> = sep.split(line).filter(|p| !p.trim().is_empty()).collect();
        let two = parts.len() == 2 && plz.is_match(parts[1]) && !parts[0].chars().any(|c| c.is_ascii_digit()) && parts[0].split_whitespace().count() <= 6;
        if (parts.len() >= 3 || two) && plz.is_match(line) && !is_account_line(line) {
            // „Der Bürgermeister · Hauptstr. 1 · …“: der Name steht in der Zeile darüber
            if is_role(parts[0]) {
                if let Some(name) = (0..i).rev().map(|j| head[j]).find(|l| header_name(l)).and_then(clean).filter(|n| !is_own(n)) {
                    return Some(name);
                }
                continue;
            }
            // „Kaiserplatz · 60311 Frankfurt“, „Rathaus · …“, „Direktion Landshut · …“: Straße oder
            // Abteilung – der Name steht in einer Zeile darüber
            if is_street_or_unit(parts[0]) {
                let above = (0..i).rev().map(|j| head[j]).find_map(|l| {
                    let first = sep.split(l).find(|p| !p.trim().is_empty()).unwrap_or(l).trim();
                    let company = company_regex().captures(l).map(|c| c[1].to_string());
                    company.or_else(|| (header_name(first) && !is_role(first) && !is_street_or_unit(first)).then(|| first.to_string())).and_then(|n| clean(&n)).filter(|n| !is_own(n))
                });
                if let Some(name) = above {
                    return Some(name);
                }
                continue;
            }
            if let Some(name) = clean(parts[0]).filter(|n| !is_own(n) && !starts_with_number(n)) {
                return Some(name);
            }
        }
    }

    // 1b. Behörde, Bank oder Kasse ganz oben im Briefkopf (ohne Rechtsform)
    if let Some(first) = head.iter().take(3).find(|l| is_institution(l) && header_name(l)) {
        if let Some(name) = clean(first).filter(|n| !is_own(n)) {
            let idx = head.iter().position(|l| l == first).unwrap_or(0);
            return Some(match head.get(idx + 1) {
                Some(next) if name_suffix(next) => format!("{name} {}", next.trim()),
                _ => name,
            });
        }
    }

    // 2. Firmen mit Rechtsform: Kopf und Fußzeile zählen doppelt, Bankzeilen gar nicht
    let mut score: HashMap<String, (usize, usize)> = HashMap::new(); // Name → (Punkte, erste Stelle)
    static BOOKING: OnceLock<Regex> = OnceLock::new();
    let booking = re(&BOOKING, r"^\d{1,2}\.\d{1,2}\.");
    for (i, line) in lines.iter().enumerate() {
        // Bankzeilen und Buchungen („02.12. Gehalt Muster GmbH“) nennen andere, nicht den Absender
        if is_bank_line(line) || booking.is_match(line) {
            continue;
        }
        let weight = if i < 25 || i + 15 >= lines.len() { 2 } else { 1 };
        for c in company_regex().captures_iter(line) {
            // Abgeschnittener Langname („… kraftfahrender Beamter Deutschlands a. G.“) ist kein Name
            // (nur die letzten Zeichen ansehen – ohne Leerzeichen wäre „das Wort davor“ die ganze Zeile)
            let before = line[..c.get(1).map_or(0, |g| g.start())].trim_end();
            let from = before.char_indices().rev().nth(63).map_or(0, |(i, _)| i);
            let before = before[from..].split_whitespace().last().unwrap_or("");
            if before.chars().count() >= 6 && before.chars().all(|c| c.is_lowercase() || c == '-') {
                continue;
            }
            let Some(name) = clean(&strip_lead(&c[1])) else { continue };
            if is_own(&name) || starts_with_number(&name) {
                continue;
            }
            let e = score.entry(name).or_insert((0, i));
            e.0 += weight;
        }
    }
    if let Some((name, _)) = score.into_iter().max_by(|a, b| a.1 .0.cmp(&b.1 .0).then(b.1 .1.cmp(&a.1 .1)).then(b.0.chars().count().cmp(&a.0.chars().count())).then(b.0.cmp(&a.0))) {
        return Some(name);
    }

    // 2b. Marktplatz-Rechnungen: „Verkauft von Amazon EU S.à r.l.“ (Rechtsform oft verlesen)
    static SOLD: OnceLock<Regex> = OnceLock::new();
    let sold = re(&SOLD, r"(?im)^[ \t]*(?:verkauft\s+von|verkäufer\s*:?)\s+(\p{Lu}[^\s,]*(?:[ \t]+\p{Lu}[^\s,]*){0,3})");
    if let Some(c) = sold.captures(&text) {
        let name: Vec<&str> = c[1].split_whitespace().take_while(|w| !w.contains('.')).collect();
        if let Some(name) = clean(&name.join(" ")).filter(|n| !is_own(n)) {
            return Some(name);
        }
    }

    // 3. Internetadresse oder E-Mail-Domain des Absenders: „www.telekom.de“ → „Telekom“
    static DOMAIN: OnceLock<Regex> = OnceLock::new();
    let domain = re(&DOMAIN, r"(?i)(?:www\.|@|https?://)([a-z0-9äöü][a-z0-9äöü\-]{1,40})\.(?:de|com|at|ch|eu|net|org|info|biz|io|shop|online)\b");
    let mut domains: HashMap<String, usize> = HashMap::new();
    for line in head.iter().chain(foot.iter()) {
        // Zeile, die nur eine Adresse ist: „amazon.de“ (E-Mail-Kopf)
        static BARE: OnceLock<Regex> = OnceLock::new();
        let bare = re(&BARE, r"(?i)^([a-z0-9äöü][a-z0-9äöü\-]{1,40})\.(?:de|com|at|ch|eu)$").captures(line.trim()).map(|c| c[1].to_lowercase());
        if let Some(d) = bare.filter(|d| !MAIL_PROVIDERS.contains(&d.as_str())) {
            *domains.entry(d).or_default() += 2;
        }
        for c in domain.captures_iter(line) {
            let d = c[1].to_lowercase();
            if !MAIL_PROVIDERS.contains(&d.as_str()) {
                *domains.entry(d).or_default() += 1;
            }
        }
    }
    if let Some((d, _)) = domains.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0))) {
        let mut chars = d.chars();
        let pretty: String = chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default();
        if let Some(name) = clean(&pretty).filter(|n| !is_own(n)) {
            return Some(name);
        }
    }

    // 4. Briefkopf: kurze erste Zeile, nur Wörter mit großem Anfangsbuchstaben („Allianz Versicherung“)
    // (auch mit Titel: „Dr. med. dent. Sabine Huber“)
    let first = head[0];
    if header_name(first) && first.split_whitespace().filter(|w| !w.ends_with('.')).count() <= 4 {
        if let Some(name) = clean(first).filter(|n| !is_own(n)) {
            return Some(match head.get(1) {
                Some(next) if name_suffix(next) => format!("{name} {}", next.trim()),
                _ => name,
            });
        }
    }
    None
}

/// Derselbe Absender, nur anders geschrieben? „Stadtwerke Musterstadt“ = „Stadtwerke
/// Musterstadt GmbH“, „Allianz Versicherung“ = „Allianz Versicherungs-AG“. Bewusst streng:
/// Rechtsform und Satzzeichen zählen nicht, sonst höchstens zwei Buchstaben Unterschied am Ende.
pub fn same_company(a: &str, b: &str) -> bool {
    let (a, b) = (company_key(a), company_key(b));
    let (short, long) = if a.chars().count() <= b.chars().count() { (a, b) } else { (b, a) };
    short.chars().count() >= COMPANY_MIN && long.starts_with(&short) && long.chars().count() - short.chars().count() <= COMPANY_TAIL
}

/// Kürzere Namen werden nie als „dieselbe Firma“ erkannt
pub const COMPANY_MIN: usize = 5;
/// So viele Buchstaben darf ein Name am Ende länger sein
pub const COMPANY_TAIL: usize = 2;

/// Firmenname auf das Vergleichbare reduziert (siehe [`same_company`])
pub fn company_key(name: &str) -> String {
    const FORMS: &[&str] = &["gmbh", "mbh", "ggmbh", "ag", "kg", "kgaa", "se", "ohg", "gbr", "ug", "ev", "eg", "co", "ltd", "limited", "inc", "llc", "haftungsbeschränkt"];
    // Akzente/Umlaute zählen nicht: die Texterkennung liest „Musterstädt“, „Telefönica“
    name.to_lowercase()
        .chars()
        .map(|c| match c {
            'ä' | 'á' | 'à' | 'â' => 'a',
            'ö' | 'ó' | 'ò' | 'ô' => 'o',
            'ü' | 'ú' | 'ù' | 'û' => 'u',
            'é' | 'è' | 'ê' => 'e',
            c => c,
        })
        .collect::<String>()
        .replace("e. v.", "ev")
        .replace("e.v.", "ev")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !FORMS.contains(w))
        .collect::<String>()
}

#[test]
fn same_company_ignores_ocr_accents() {
    assert!(same_company("Stadtwerke Musterstädt GmbH", "Stadtwerke Musterstadt"));
    assert!(same_company("Telefönica Germany GmbH & Co. OHG", "Telefónica Germany GmbH & Co. OHG"));
}

/// Postanschrift des Absenders aus dem Briefkopf, Absenderzeile oder Fußzeile:
/// „Telekom Deutschland GmbH · Landgrabenweg 151 · 53227 Bonn“ → „Landgrabenweg 151\n53227 Bonn“.
/// Gesucht wird nur in Zeilen mit dem Namen des Absenders (und den drei darunter) –
/// die eigene Anschrift im Adressfeld wird so nie genommen.
pub fn sender_address(text: &str, provider: &str) -> Option<String> {
    static STREET: OnceLock<Regex> = OnceLock::new();
    static ZIP: OnceLock<Regex> = OnceLock::new();
    static SPLIT: OnceLock<Regex> = OnceLock::new();
    let street = re(
        &STREET,
        r"(?i)^(?:postfach\s+\d[\d ]{1,9}|[\p{L}][\p{L}.\- ]{1,40}?(?:stra(?:ß|ss)e|str\.|weg|platz|allee|ring|gasse|damm|ufer|chaussee|markt|park|hof|pfad|steig|berg|feld|kamp)\s*\d{1,4}\s?[a-z]?(?:\s*[-–/]\s*\d{1,4}[a-z]?)?)$",
    );
    let zip = re(&ZIP, r"^\d{5}\s+\p{Lu}[\p{L} .()/\-]{1,40}$");
    let split = re(&SPLIT, r"\s*(?:[·•|,;]|\s[-–]\s)\s*");
    let key: String = provider
        .split(|c: char| !c.is_alphanumeric() && c != '&')
        .find(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 3)?
        .to_lowercase();
    let text = bounded(text);
    let text = crate::ocrfix::clean(&text);
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let pick = |parts: &[&str]| -> Option<String> {
        let s = parts.iter().position(|p| street.is_match(p))?;
        let z = parts[s + 1..].iter().find(|p| zip.is_match(p))?;
        Some(format!("{}\n{}", parts[s], z))
    };
    // Erst Kopf (40 Zeilen), dann Fußzeile (letzte 25)
    let head = 0..lines.len().min(40);
    let foot = lines.len().saturating_sub(25).max(head.end)..lines.len();
    for i in head.chain(foot) {
        if !lines[i].to_lowercase().contains(&key) {
            continue;
        }
        let one: Vec<&str> = split.split(lines[i]).map(str::trim).filter(|p| !p.is_empty()).collect();
        if let Some(a) = pick(&one) {
            return Some(a);
        }
        let below: Vec<&str> = lines[i + 1..lines.len().min(i + 4)].iter().flat_map(|l| split.split(l)).map(str::trim).filter(|p| !p.is_empty()).collect();
        if let Some(a) = pick(&below) {
            return Some(a);
        }
    }
    None
}

/// Dokumentart aus Überschrift und Anfang des Textes. Spezielle Arten zuerst
/// („Mahnung“ steht oft neben „Rechnung“, gemeint ist aber die Mahnung).
pub fn doc_type(title: &str, text: &str, kind: &str) -> Option<&'static str> {
    const TYPES: &[(&str, &str)] = &[
        (r"mahnung|zahlungserinnerung|letzte erinnerung", "Mahnung"),
        (r"gutschrift|rückerstattung", "Gutschrift"),
        (r"kündigungsbestätigung|bestätigung (?:ihrer|der) kündigung|^[ \t]*kündigung", "Kündigung"),
        (r"lohnabrechnung|gehaltsabrechnung|entgeltabrechnung|verdienstabrechnung|bezügemitteilung|brutto/netto|netto-bezüge|bezügeabrechnung", "Lohnabrechnung"),
        (r"\w*kontoauszug|kontostand|umsatzübersicht|\w*kartenabrechnung", "Kontoauszug"),
        (r"\w+bescheid|^[ \t]*bescheid\b", "Bescheid"),
        (r"versicherungsschein|police|nachtrag zum versicherungsschein|beitragsrechnung", "Versicherung"),
        (r"auftragsbestätigung|bestellbestätigung", "Bestellung"),
        (r"lieferschein", "Lieferschein"),
        (r"angebot|kostenvoranschlag", "Angebot"),
        (r"\w*(?:abrechnung|abschlagsrechnung|schlussrechnung)", "Abrechnung"),
        (r"rechnung|invoice|rechnungsnummer|rechnungsdatum", "Rechnung"),
        (r"quittung|kassenbon|kassenbeleg|zahlungsbeleg", "Quittung"),
        (r"\w*vertrag|\w*vereinbarung", "Vertrag"),
        (r"arztbrief|befund|attest|arbeitsunfähigkeitsbescheinigung|rezept", "Arzt"),
        (r"\w*(?:zeugnis|bescheinigung|zertifikat|urkunde)", "Bescheinigung"),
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
    #[test]
    fn address_of_sender() {
        let t = "Telekom Deutschland GmbH · Landgrabenweg 151 · 53227 Bonn\nHerrn\nMax Muster\nHauptstraße 5\n12345 Musterstadt\nIhr Mobilfunkvertrag";
        assert_eq!(super::sender_address(t, "Telekom Deutschland GmbH").as_deref(), Some("Landgrabenweg 151\n53227 Bonn"));
        let t = "Allianz Versicherungs-AG\nKundenservice\nKöniginstraße 28\n80802 München\n\nMax Muster\nHauptstraße 5\n12345 Musterstadt";
        assert_eq!(super::sender_address(t, "Allianz Versicherungs-AG").as_deref(), Some("Königinstraße 28\n80802 München"));
        let t = "Max Muster\nHauptstraße 5\n12345 Musterstadt\nVertrag\n…\nStadtwerke Musterstadt GmbH, Postfach 1234, 12300 Musterstadt";
        assert_eq!(super::sender_address(t, "Stadtwerke Musterstadt").as_deref(), Some("Postfach 1234\n12300 Musterstadt"));
        // Nur die eigene Anschrift: nichts
        assert_eq!(super::sender_address("Max Muster\nHauptstraße 5\n12345 Musterstadt\nTelekom", "Telekom"), None);
    }

    use super::*;

    #[test]
    fn riesenzeilen_bremsen_nicht() {
        let start = std::time::Instant::now();
        assert_eq!(sender(&"1AG,".repeat(500_000), &[]), None);
        assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
        // Normale Texte bleiben, wie sie sind; lange behalten Anfang und Ende
        assert!(matches!(bounded("Rechnung\nText"), Cow::Borrowed(_)));
        let long = format!("Kopf\n{}Fuß", "Zeile äöü\n".repeat(100_000));
        let b = bounded(&long);
        assert!(b.len() <= MAX_TEXT + 10 && b.starts_with("Kopf") && b.ends_with("Fuß"));
    }

    #[test]
    fn laenge_im_original() {
        assert_eq!(prefix_len("Akk GmbH", "A\u{212A}\u{212A}"), Some(3));
        assert_eq!(prefix_len("GROẞ Versicherung", "groß"), Some("GROẞ".len()));
        assert_eq!(prefix_len("Tel", "Telekom"), None);
        assert_eq!(prefix_len("Telekom", "Telekom"), Some(7));
    }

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
