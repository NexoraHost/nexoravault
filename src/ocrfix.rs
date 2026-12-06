//! Typische Lesefehler der Texterkennung glätten, bevor Absender, Datum und Beträge gesucht
//! werden. Der gespeicherte Text bleibt unverändert – das hier dient nur der Erkennung.

use regex::{Captures, Regex};
use std::borrow::Cow;
use std::sync::OnceLock;

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("Regex"))
}

/// „01:12.2026“, „18,11.2026“ → „01.12.2026“; „129, 99 €“ → „129,99 €“; „.44,99 €“ → „44,99 €“;
/// „Stadtwerke'Musterstadt“, „Zu:zahlen“ → mit Leerzeichen; Leerzeilen-Ketten zusammen.
pub fn clean(text: &str) -> Cow<'_, str> {
    static DATE: OnceLock<Regex> = OnceLock::new();
    static SPLIT_CENT: OnceLock<Regex> = OnceLock::new();
    static LEAD: OnceLock<Regex> = OnceLock::new();
    static QUOTE: OnceLock<Regex> = OnceLock::new();
    static GLUE: OnceLock<Regex> = OnceLock::new();
    static BLANK: OnceLock<Regex> = OnceLock::new();
    static DOT: OnceLock<Regex> = OnceLock::new();
    static SMALL: OnceLock<Regex> = OnceLock::new();
    static UNIT: OnceLock<Regex> = OnceLock::new();
    static DEG: OnceLock<Regex> = OnceLock::new();
    static TAIL: OnceLock<Regex> = OnceLock::new();
    static EDGE: OnceLock<Regex> = OnceLock::new();
    static STOP: OnceLock<Regex> = OnceLock::new();

    let mut out: Cow<str> = Cow::Borrowed(text);
    let mut apply = |r: &Regex, f: &dyn Fn(&Captures) -> String| {
        if r.is_match(&out) {
            out = Cow::Owned(r.replace_all(&out, |c: &Captures| f(c)).into_owned());
        }
    };
    // Krümel am Zeilenanfang/-ende: „..Musterweg 1“, „'Rechnungsdatum“, „Finanzamt Musterstadt :“, „HUK-COBURG \“
    apply(re(&EDGE, r"(?m)^[ \t]*[.:;,'‘’‚]+[ \t]*|[ \t]+[:;.,'‘’‚\\|]+[ \t]*$|[:;]+[ \t]*$"), &|_| String::new());
    // Datum mit falschen Trennzeichen: „01:12.2026“, „25:11:2026“, „18,11.2026“
    apply(re(&DATE, r"\b(\d{1,2})([.,:;]) ?(\d{1,2})([.,:;])((?:19|20)\d{2})\b"), &|c| {
        let (d, m): (u32, u32) = (c[1].parse().unwrap_or(0), c[3].parse().unwrap_or(0));
        if (&c[2] == "." && &c[4] == ".") || !(1..=31).contains(&d) || !(1..=12).contains(&m) {
            c[0].to_string()
        } else {
            format!("{}.{}.{}", &c[1], &c[3], &c[5])
        }
    });
    // Cent abgerissen: „129, 99 €“
    apply(re(&SPLIT_CENT, r"(\d),[ \t](\d{2})[ \t]?(€|EUR\b|Euro\b)"), &|c| format!("{},{} {}", &c[1], &c[2], &c[3]));
    // Punkt/Komma/Strich-Krümel vor einer Zahl: „(inkl. 19 % USt) .44,99 €“, „‚54,12“
    apply(re(&LEAD, r"([ \t(])[.,:;‚'’‘“„](\d)"), &|c| format!("{}{}", &c[1], &c[2]));
    // Anführungs-/Hochkomma-Krümel zwischen Wörtern und Zahlen, oder am Wortende („wird’ am“)
    apply(re(&QUOTE, r"([\p{L}\d])[‘’‚´`']+([\p{L}\d])"), &|c| format!("{} {}", &c[1], &c[2]));
    apply(re(&TAIL, r"([\p{L}\d])[‘’‚´`]+([ \t\n]|$)"), &|c| format!("{}{}", &c[1], &c[2]));
    // „Zu:zahlen“, „Vodafone:GmbH“, „1:Monat“: Doppelpunkt ohne Leerzeichen vor einem Wort
    apply(re(&GLUE, r"([\p{L}\d]):(\p{L}{2,})"), &|c| format!("{} {}", &c[1], &c[2]));
    // „wir.wie“, „Paul.Muster“: Punkt statt Leerzeichen – Internetadressen bleiben
    const TLD: &[&str] = &["de", "com", "net", "org", "eu", "at", "ch", "info", "io", "biz", "shop", "online"];
    apply(re(&DOT, r"(^|[\s(])(\p{L}{2,})\.(\p{L}{2,})([\s,;:)!?]|$)"), &|c| {
        if TLD.contains(&c[3].to_lowercase().as_str()) || c[2].eq_ignore_ascii_case("www") {
            c[0].to_string()
        } else {
            format!("{}{} {}{}", &c[1], &c[2], &c[3], &c[4])
        }
    });
    // „Wird. per Lastschrift“: Punkt nach einem Wort, danach geht der Satz klein weiter
    // (Abkürzungen wie „med.“, „Str.“, „Nr.“ sind kürzer und bleiben)
    apply(re(&STOP, r"(\p{L}{4,})\.[ \t]+(\p{Ll}{2,})"), &|c| format!("{} {}", &c[1], &c[2]));
    // „innerhalb-von 14 Tagen“
    apply(re(&SMALL, r"(\p{Ll})-(von|bis|am|zum|zur|ab|auf|den|der|die|das)\b"), &|c| format!("{} {}", &c[1], &c[2]));
    // „24. Monate“ → „24 Monate“
    apply(re(&UNIT, r"(\d)\.[ \t](Monat|Jahr|Woche|Tag)"), &|c| format!("{} {}", &c[1], &c[2]));
    // „0130°00“: Gradzeichen statt Leerzeichen in Zahlengruppen
    apply(re(&DEG, r"(\d)[°º](\d)"), &|c| format!("{} {}", &c[1], &c[2]));
    // Tesseract setzt gern Leerzeilen zwischen Beschriftung und Wert
    apply(re(&BLANK, r"\n[ \t]*\n(?:[ \t]*\n)*"), &|_| "\n\n".to_string());
    out
}

#[cfg(test)]
mod tests {
    use super::clean;

    #[test]
    fn glaettet() {
        assert_eq!(clean("Datum 01:12.2026 und 18,11.2026"), "Datum 01.12.2026 und 18.11.2026");
        assert_eq!(clean("Offener Betrag 129, 99€"), "Offener Betrag 129,99 €");
        assert_eq!(clean("Rechnungsbetrag (inkl. 19 % USt) .44,99 €"), "Rechnungsbetrag (inkl. 19 % USt) 44,99 €");
        assert_eq!(clean("Stadtwerke'Musterstadt"), "Stadtwerke Musterstadt");
        assert_eq!(clean("Zu:zahlen bis"), "Zu zahlen bis");
        assert_eq!(clean("1.012,40 € und 2.106,20 €"), "1.012,40 € und 2.106,20 €");
        assert_eq!(clean("www.telekom.de"), "www.telekom.de");
        assert_eq!(clean("Infos: info.service@vodafone.com"), "Infos: info.service@vodafone.com");
        assert_eq!(clean("buchen wir.wie gewohnt"), "buchen wir wie gewohnt");
        assert_eq!(clean("Vodafone:GmbH, 1:Monat, Laufzeit 24. Monate"), "Vodafone GmbH, 1 Monat, Laufzeit 24 Monate");
        assert_eq!(clean("Der Betrag wird’ am 10.12."), "Der Betrag wird am 10.12.");
        assert_eq!(clean("Zahlbar innerhalb-von 14 Tagen"), "Zahlbar innerhalb von 14 Tagen");
        assert_eq!(clean("Finanzamt Musterstadt :\n..Musterweg 1\n'Rechnungsdatum: 25:11:2026"), "Finanzamt Musterstadt\nMusterweg 1\nRechnungsdatum: 25.11.2026");
        assert_eq!(clean("Wird. per Lastschrift eingezogen."), "Wird per Lastschrift eingezogen.");
        assert_eq!(clean("Konto DE89 3704 0044 ‘0532"), "Konto DE89 3704 0044 0532");
        assert_eq!(clean("Dr. med. dent. Sabine Huber"), "Dr. med. dent. Sabine Huber");
        assert!(matches!(clean("Rechnung 12,50 €"), std::borrow::Cow::Borrowed(_)));
    }
}
