//! Prüf-Sammlung für die Erkennung: typische deutsche Briefe (so, wie sie nach dem Scannen als
//! Text aussehen) mit den richtigen Antworten. `cargo test eval -- --nocapture` zeigt jede
//! Abweichung und die Trefferquote je Angabe. Neue Fehlerfälle aus der Praxis gehören hier hinein.

use crate::{contracts, dates, detect, extract, paper};

/// „-“ heißt: hier darf nichts erkannt werden
#[derive(Default, Clone, Copy)]
struct Case {
    name: &'static str,
    text: &'static str,
    sender: Option<&'static str>,
    date: Option<&'static str>,
    amount: Option<i64>,
    due: Option<&'static str>,
    iban: Option<bool>,
    doc_type: Option<&'static str>,
    kind: Option<&'static str>,
    category: Option<&'static str>,
    paid: Option<bool>,
    keep: Option<bool>,
}

const OWN: &[&str] = &["Paul Muster", "Privat"];

fn cases() -> Vec<Case> {
    vec![
        Case {
            name: "Vodafone Kabel Rechnung",
            text: "Vodafone Deutschland GmbH · Postfach 10 20 30 · 40549 Düsseldorf\n\nHerrn\nPaul Muster\nMusterweg 1\n12345 Musterstadt\n\nKundennummer 112233445\nRechnungsnummer 0045123987\nDatum 02.12.2026\n\nIhre Rechnung für Dezember 2026\n\nGigaZuhause Kabel 250        39,99 €\nTV Connect Start              5,00 €\nRechnungsbetrag (inkl. 19 % USt)   44,99 €\n\nDer Rechnungsbetrag wird am 09.12.2026 von Ihrem Konto DE89 3704 0044 0532 0130 00 abgebucht.\n\nVodafone Deutschland GmbH, Ferdinand-Braun-Platz 1, 40549 Düsseldorf",
            sender: Some("Vodafone"),
            date: Some("2026-12-02"),
            amount: Some(4499),
            due: Some("2026-12-09"),
            iban: Some(true),
            doc_type: Some("Rechnung"),
            kind: Some("invoice"),
            paid: Some(true),
            ..Default::default()
        },
        Case {
            name: "Telekom Mobilfunk Rechnung, Kopf rechts",
            text: "T\n\nTelekom Deutschland GmbH, 53171 Bonn\nHerrn Paul Muster                        Datum      05.12.2026\nMusterweg 1                              Kundenkonto 4711 0815 22\n12345 Musterstadt                        Rechnung   Nr. 7788 5566 0012\n\nIhre Telekom Mobilfunk Rechnung\nDezember 2026\n\nMagentaMobil M        39,95 €\nSumme netto           33,57 €\nUmsatzsteuer 19 %      6,38 €\nRechnungsbetrag       39,95 €\n\nDen Rechnungsbetrag buchen wir frühestens am 12.12.2026 von Ihrem Konto ab.\nTelekom Deutschland GmbH · Landgrabenweg 151 · 53227 Bonn · Amtsgericht Bonn HRB 59 19",
            sender: Some("Telekom"),
            date: Some("2026-12-05"),
            amount: Some(3995),
            due: Some("2026-12-12"),
            doc_type: Some("Rechnung"),
            kind: Some("invoice"),
            paid: Some(true),
            ..Default::default()
        },
        Case {
            name: "Stadtwerke Jahresabrechnung mit Nachzahlung",
            text: "Stadtwerke Musterstadt GmbH · Werkstr. 2 · 12345 Musterstadt\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nMusterstadt, 20.11.2026\n\nJahresverbrauchsabrechnung Strom\nAbrechnungszeitraum 01.11.2025 – 31.10.2026\nVertragskonto 300012345\n\nVerbrauch 2.450 kWh\nGesamtbetrag der Abrechnung       1.012,40 €\nabzüglich geleisteter Abschläge   -  924,00 €\nNachzahlung                         88,40 €\n\nDie Nachzahlung ist fällig am 15.12.2026.\nIhr neuer Abschlag ab Januar 2027 beträgt 84,00 € monatlich.\nBankverbindung: Sparkasse Musterstadt IBAN DE02 1203 0000 0000 2020 51",
            sender: Some("Stadtwerke Musterstadt"),
            date: Some("2026-11-20"),
            amount: Some(8840),
            due: Some("2026-12-15"),
            iban: Some(true),
            doc_type: Some("Abrechnung"),
            ..Default::default()
        },
        Case {
            name: "Amazon Rechnung (digital, bezahlt)",
            text: "Rechnung\nBestellnummer 302-1234567-7654321\nRechnungsdatum / Lieferdatum 03 Dezember 2026\nRechnungsnummer DE6AB12345678\n\nVerkauft von Amazon EU S.à r.l.\n\nUSB-C Ladegerät 65 W      1   23,98 €\nZwischensumme (ohne USt.)     20,15 €\nUSt. 19 %                      3,83 €\nZahlbetrag                    23,98 €\n\nZahlungsart: Visa\nDieser Betrag wurde von Ihrer Kreditkarte abgebucht.\nAmazon EU S.à r.l., 38 avenue John F. Kennedy, L-1855 Luxemburg",
            sender: Some("Amazon"),
            date: Some("2026-12-03"),
            amount: Some(2398),
            doc_type: Some("Rechnung"),
            paid: Some(true),
            ..Default::default()
        },
        Case {
            name: "Zahnarztrechnung ohne Rechtsform",
            text: "Dr. med. dent. Sabine Huber\nZahnärztin\nLindenstraße 4 · 12345 Musterstadt\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nMusterstadt, den 18.11.2026\n\nRechnung Nr. 2026-1187\nBehandlungszeitraum 02.11.2026 bis 09.11.2026\n\nGOZ 2060  Füllung           112,30\nGOZ 0010  Untersuchung       75,10\nRechnungsbetrag             187,40 EUR\n\nBitte überweisen Sie den Betrag innerhalb von 30 Tagen auf das Konto\nIBAN DE12 5001 0517 0648 4898 90 bei der ING.",
            sender: Some("Sabine Huber"),
            date: Some("2026-11-18"),
            amount: Some(18740),
            due: Some("2026-12-18"),
            iban: Some(true),
            doc_type: Some("Rechnung"),
            paid: Some(false),
            ..Default::default()
        },
        Case {
            name: "Handwerker GmbH & Co. KG",
            text: "Elektro Maier GmbH & Co. KG\nMeisterbetrieb seit 1987\nIndustriestr. 12, 12345 Musterstadt\n\nPaul Muster, Musterweg 1, 12345 Musterstadt\n\nRechnung\nRechnungsdatum: 25.11.2026\nRechnungs-Nr.: R-26-0815\nLeistungsdatum: 19.11.2026\n\nAustausch Sicherungskasten, Material und Arbeitszeit\nNettobetrag       1.050,00 €\n19 % MwSt.          199,50 €\nGesamtbetrag      1.249,50 €\n\nZahlungsziel: 14 Tage ohne Abzug.\nVolksbank Musterstadt eG · IBAN DE44 5001 0517 5407 3249 31",
            sender: Some("Elektro Maier"),
            date: Some("2026-11-25"),
            amount: Some(124950),
            due: Some("2026-12-09"),
            iban: Some(true),
            doc_type: Some("Rechnung"),
            ..Default::default()
        },
        Case {
            name: "Einkommensteuerbescheid Finanzamt",
            text: "Finanzamt Musterstadt\nSteuerstraße 1, 12345 Musterstadt\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nSteuernummer 123/456/78901\nDatum 14.11.2026\n\nBescheid für 2025\nüber Einkommensteuer, Solidaritätszuschlag und Kirchensteuer\n\nFestgesetzt werden       Einkommensteuer 8.412,00 €\nabzüglich Steuerabzug vom Lohn  8.000,00 €\nverbleibende Beträge        412,00 €\n\nBitte zahlen Sie den Betrag von 412,00 € spätestens am 17.12.2026.\n\nRechtsbehelfsbelehrung\nDer Bescheid kann mit dem Einspruch angefochten werden. Der Einspruch ist innerhalb eines Monats nach Bekanntgabe einzulegen.",
            sender: Some("Finanzamt Musterstadt"),
            date: Some("2026-11-14"),
            amount: Some(41200),
            due: Some("2026-12-17"),
            doc_type: Some("Bescheid"),
            ..Default::default()
        },
        Case {
            name: "Rundfunkbeitrag Zahlungsaufforderung",
            text: "ARD ZDF Deutschlandradio\nBeitragsservice\n50656 Köln\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nBeitragsnummer 123 456 789\nKöln, 01.12.2026\n\nZahlungsaufforderung\nFür den Zeitraum 01.01.2027 bis 31.03.2027 sind 55,08 Euro zu zahlen.\nZu zahlen bis 15.01.2027: 55,08 €\nIBAN DE90 2004 1010 0123 4567 89",
            sender: Some("Beitragsservice"),
            date: Some("2026-12-01"),
            amount: Some(5508),
            due: Some("2027-01-15"),
            ..Default::default()
        },
        Case {
            name: "Bußgeldbescheid Stadt",
            text: "Stadt Musterstadt\nOrdnungsamt – Bußgeldstelle\nRathausplatz 1 · 12345 Musterstadt\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nAktenzeichen 51.2-123456/26\nDatum: 27.11.2026\n\nBußgeldbescheid\nTatzeit 03.10.2026, 14:32 Uhr\nGeldbuße                 70,00 €\nGebühren und Auslagen    28,50 €\nGesamtbetrag             98,50 €\n\nDer Bescheid wird rechtskräftig, wenn nicht innerhalb von zwei Wochen nach Zustellung Einspruch eingelegt wird.",
            sender: Some("Stadt Musterstadt"),
            date: Some("2026-11-27"),
            amount: Some(9850),
            doc_type: Some("Bescheid"),
            ..Default::default()
        },
        Case {
            name: "HUK Kfz-Beitragsrechnung",
            text: "HUK-COBURG\nHaftpflicht-Unterstützungs-Kasse kraftfahrender Beamter Deutschlands a. G. in Coburg\n96444 Coburg\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nCoburg, 24.11.2026\nVersicherungsschein-Nr. 123/456789-K\n\nBeitragsrechnung zur Kfz-Versicherung\nM-PM 123 · Kfz-Haftpflicht und Teilkasko\nHauptfälligkeit: 01.01.\nJahresbeitrag 2027        412,30 €\n\nWir buchen den Beitrag zum 02.01.2027 von Ihrem Konto ab.",
            sender: Some("HUK"),
            date: Some("2026-11-24"),
            amount: Some(41230),
            doc_type: Some("Versicherung"),
            kind: Some("contract"),
            category: Some("versicherung"),
            paid: Some(true),
            ..Default::default()
        },
        Case {
            name: "Kontoauszug Sparkasse",
            text: "Sparkasse Musterstadt\n\nKontoauszug 12/2026   Blatt 1\nPaul Muster\nIBAN DE02 1203 0000 0000 2020 51\nAlter Kontostand vom 30.11.2026      2.104,12 +\n01.12. Lastschrift Stadtwerke Musterstadt    84,00 -\n02.12. Gehalt Muster Logistik GmbH       2.345,67 +\nNeuer Kontostand vom 04.12.2026      4.365,79 +",
            sender: Some("Sparkasse Musterstadt"),
            date: Some("2026-12-04"),
            doc_type: Some("Kontoauszug"),
            ..Default::default()
        },
        Case {
            name: "Lohnabrechnung",
            text: "Muster Logistik GmbH · Hafenstr. 8 · 12345 Musterstadt\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nAbrechnung der Brutto/Netto-Bezüge für Dezember 2026\nErstellt am 28.11.2026\nPersonalnummer 00412\n\nGesamtbrutto        3.600,00\nSteuerrechtliche Abzüge   612,40\nSV-rechtliche Abzüge      641,93\nNettoverdienst          2.345,67\nAuszahlungsbetrag       2.345,67\nÜberweisung auf DE02 1203 0000 0000 2020 51",
            sender: Some("Muster Logistik"),
            date: Some("2026-11-28"),
            amount: Some(234567),
            doc_type: Some("Lohnabrechnung"),
            ..Default::default()
        },
        Case {
            name: "Nebenkostenabrechnung Hausverwaltung",
            text: "Hausverwaltung Schmidt\nInh. Peter Schmidt · Kirchgasse 3 · 12345 Musterstadt\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nMusterstadt, 30.11.2026\n\nBetriebskostenabrechnung 2025\nAbrechnungszeitraum 01.01.2025 – 31.12.2025\n\nIhr Anteil an den Betriebskosten  2.106,20 €\nGeleistete Vorauszahlungen        1.920,00 €\nNachzahlung                          186,20 €\n\nBitte überweisen Sie die Nachzahlung bis zum 31.01.2027.\nKonto: IBAN DE75 5121 0800 1245 1261 99",
            sender: Some("Hausverwaltung Schmidt"),
            date: Some("2026-11-30"),
            amount: Some(18620),
            due: Some("2027-01-31"),
            iban: Some(true),
            doc_type: Some("Abrechnung"),
            ..Default::default()
        },
        Case {
            name: "Fitnessstudio Mitgliedsvertrag",
            text: "FitX Deutschland GmbH · Kurfürstendamm 1 · 10719 Berlin\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nBerlin, 01.11.2026\n\nIhr Mitgliedsvertrag\nVertragsbeginn: 01.11.2026\nMindestlaufzeit 12 Monate, danach auf unbestimmte Zeit, monatlich kündbar.\nKündigungsfrist: 1 Monat\nMonatsbeitrag 24,99 €",
            sender: Some("FitX"),
            date: Some("2026-11-01"),
            amount: Some(2499),
            kind: Some("contract"),
            category: Some("fitness"),
            ..Default::default()
        },
        Case {
            name: "Kündigungsbestätigung Vodafone",
            text: "Vodafone GmbH · Ferdinand-Braun-Platz 1 · 40549 Düsseldorf\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nDüsseldorf, 21.11.2026\n\nKündigungsbestätigung\nKundennummer 998877665\n\nSehr geehrter Herr Muster,\nwir bestätigen Ihre Kündigung. Ihr Vertrag endet zum 31.03.2027.",
            sender: Some("Vodafone"),
            date: Some("2026-11-21"),
            doc_type: Some("Kündigung"),
            ..Default::default()
        },
        Case {
            name: "Inkasso-Mahnung im Auftrag",
            text: "Creditreform Musterstadt Inkasso GmbH\nPostfach 1234 · 12340 Musterstadt\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nMusterstadt, 26.11.2026\nUnser Zeichen IK-26-4455\n\nZahlungsaufforderung – Mahnung\nIn Sachen Telekom Deutschland GmbH ./. Paul Muster\nForderung aus Rechnung vom 05.08.2026\n\nHauptforderung         89,95 €\nMahnkosten              5,00 €\nInkassokosten          47,42 €\nGesamtforderung       142,37 €\n\nBitte zahlen Sie den Gesamtbetrag bis zum 10.12.2026.",
            sender: Some("Creditreform"),
            date: Some("2026-11-26"),
            amount: Some(14237),
            due: Some("2026-12-10"),
            doc_type: Some("Mahnung"),
            ..Default::default()
        },
        Case {
            name: "Privatärztliche Rechnung über PVS",
            text: "PVS bayern GmbH · Postfach 20 03 · 80000 München\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nRechnung im Auftrag von Dr. med. Thomas Berg, Facharzt für Orthopädie\nRechnungsdatum 16.11.2026\nRechnungsnummer 7712345\n\nGOÄ 1   Beratung        10,72\nGOÄ 5   Untersuchung    10,72\nGOÄ 5855 Röntgen        75,08\nRechnungsbetrag         96,52 EUR\nZahlbar bis 16.12.2026\nIBAN DE27 7002 0270 0015 1234 56",
            sender: Some("PVS"),
            date: Some("2026-11-16"),
            amount: Some(9652),
            due: Some("2026-12-16"),
            doc_type: Some("Rechnung"),
            ..Default::default()
        },
        Case {
            name: "Kfz-Steuerbescheid Hauptzollamt",
            text: "Hauptzollamt Musterstadt\nPostfach 10 10 · 12340 Musterstadt\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nDatum: 19.11.2026\n\nKraftfahrzeugsteuerbescheid\nKennzeichen M-PM 123\nDie Steuer wird festgesetzt auf jährlich 136,00 €.\nDer Betrag wird am 01.12.2026 per SEPA-Lastschrift eingezogen.",
            sender: Some("Hauptzollamt Musterstadt"),
            date: Some("2026-11-19"),
            amount: Some(13600),
            doc_type: Some("Bescheid"),
            paid: Some(true),
            ..Default::default()
        },
        Case {
            name: "Kita-Gebührenbescheid Gemeinde",
            text: "Gemeinde Musterdorf\nDer Bürgermeister · Hauptstr. 1 · 12346 Musterdorf\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nMusterdorf, 12.11.2026\n\nGebührenbescheid über Elternbeiträge für die Kindertagesstätte\nKind: Max Muster\nMonatliche Gebühr ab 01.01.2027: 210,00 €\nFällig jeweils zum 5. eines Monats.",
            sender: Some("Gemeinde Musterdorf"),
            date: Some("2026-11-12"),
            doc_type: Some("Bescheid"),
            ..Default::default()
        },
        Case {
            name: "ADAC Beitragsrechnung e.V.",
            text: "ADAC e.V. · Hansastraße 19 · 80686 München\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nMünchen, 15.11.2026\nMitgliedsnummer 123 456 789\n\nBeitragsrechnung ADAC Plus-Mitgliedschaft\nZeitraum 01.01.2027 – 31.12.2027\nJahresbeitrag    94,00 €\nDer Beitrag wird per Lastschrift eingezogen.",
            sender: Some("ADAC"),
            date: Some("2026-11-15"),
            amount: Some(9400),
            paid: Some(true),
            ..Default::default()
        },
        Case {
            name: "E.ON Vertragsbestätigung Strom",
            text: "E.ON Energie Deutschland GmbH · Postfach 1 · 30001 Hannover\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nHannover, 10.11.2026\n\nAuftragsbestätigung Ihr Stromvertrag E.ON Strom Öko\nLieferbeginn: 01.01.2027\nErstlaufzeit 12 Monate. Danach verlängert sich der Vertrag auf unbestimmte Zeit und ist mit einer Frist von einem Monat kündbar.\nIhr monatlicher Abschlag: 96,00 €",
            sender: Some("E.ON"),
            date: Some("2026-11-10"),
            amount: Some(9600),
            kind: Some("contract"),
            category: Some("strom-gas"),
            ..Default::default()
        },
        Case {
            name: "O2 Handyvertrag GmbH & Co. OHG",
            text: "Telefónica Germany GmbH & Co. OHG · Georg-Brauchle-Ring 50 · 80992 München\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nMünchen, 03.11.2026\n\nIhre Vertragsbestätigung O2 Mobile M\nVertragsnummer 4455667788\nMindestvertragslaufzeit: 24 Monate\nKündigungsfrist: 1 Monat zum Ende der Mindestlaufzeit, danach monatlich kündbar\nMonatlicher Grundpreis 29,99 €",
            sender: Some("Telefónica"),
            date: Some("2026-11-03"),
            amount: Some(2999),
            kind: Some("contract"),
            category: Some("mobilfunk"),
            ..Default::default()
        },
        Case {
            name: "Kreditkartenabrechnung PLC",
            text: "Barclays Bank Ireland PLC · Gasstraße 4c · 22761 Hamburg\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nKreditkartenabrechnung vom 28.11.2026\nKartennummer 4567 **** **** 1234\n\n03.11. Rewe Markt             54,12\n12.11. Deutsche Bahn          89,90\nNeuer Saldo                  144,02\nDer Betrag wird am 10.12.2026 von Ihrem Referenzkonto abgebucht.",
            sender: Some("Barclays"),
            date: Some("2026-11-28"),
            doc_type: Some("Kontoauszug"),
            paid: Some(true),
            ..Default::default()
        },
        Case {
            name: "Netflix Zahlungsbeleg per Mail",
            text: "Netflix\nIhre Zahlung ist eingegangen\n\nRechnungsdatum: 01.12.2026\nMitgliedschaft Standard   13,99 €\nZahlungsart: Kreditkarte\nGesamt: 13,99 €\nNetflix International B.V. · Karperstraat 8 · 1075 KZ Amsterdam",
            sender: Some("Netflix"),
            date: Some("2026-12-01"),
            amount: Some(1399),
            paid: Some(true),
            ..Default::default()
        },
        Case {
            name: "Schornsteinfeger",
            text: "Bezirksschornsteinfeger Klaus Weber\nAm Kamin 7 · 12345 Musterstadt\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nMusterstadt, 08.11.2026\n\nRechnung Nr. 26/1442\nFeuerstättenschau und Abgasmessung\nGesamtbetrag 78,64 €\nZahlbar innerhalb von 14 Tagen.",
            sender: Some("Klaus Weber"),
            date: Some("2026-11-08"),
            amount: Some(7864),
            due: Some("2026-11-22"),
            doc_type: Some("Rechnung"),
            ..Default::default()
        },
        Case {
            name: "Geburtsurkunde",
            text: "Standesamt Musterstadt\n\nGeburtsurkunde\n\nName: Max Muster\nGeboren am 03.05.2020 in Musterstadt\nMutter: Anna Muster\nVater: Paul Muster\n\nMusterstadt, 10.05.2020\nDer Standesbeamte",
            sender: Some("Standesamt Musterstadt"),
            date: Some("2020-05-10"),
            doc_type: Some("Bescheinigung"),
            keep: Some(true),
            ..Default::default()
        },
        Case {
            name: "Renteninformation",
            text: "Deutsche Rentenversicherung Bund\n10704 Berlin\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nVersicherungsnummer 12 030585 M 123\nBerlin, 05.10.2026\n\nRenteninformation 2026\nIhre bisher erreichte Rentenanwartschaft beträgt 1.024,55 Euro monatlich.",
            sender: Some("Deutsche Rentenversicherung"),
            date: Some("2026-10-05"),
            ..Default::default()
        },
        Case {
            name: "Mieterhöhung Wohnungsbau mbH",
            text: "Wohnungsbaugesellschaft Musterstadt mbH\nAm Markt 5 · 12345 Musterstadt\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nMusterstadt, 29.10.2026\n\nMieterhöhungsverlangen nach § 558 BGB\nIhre Nettokaltmiete erhöht sich ab 01.01.2027 von 650,00 € auf 715,00 €.\nWir bitten Sie, der Mieterhöhung bis zum 31.12.2026 zuzustimmen und uns eine unterschriebene Ausfertigung zurückzusenden.",
            sender: Some("Wohnungsbaugesellschaft Musterstadt"),
            date: Some("2026-10-29"),
            ..Default::default()
        },
        Case {
            name: "Brief von Oma",
            text: "Liebe Familie,\n\nvielen Dank für die schönen Fotos vom Sommer.\nWir freuen uns schon auf Weihnachten.\n\nEure Oma Erna",
            sender: Some("-"),
            amount: None,
            doc_type: Some("-"),
            ..Default::default()
        },
        // ---------------- typische Scanfehler (Texterkennung)
        Case {
            name: "Scan: € als E, Umlaute fehlen, Betrag in nächster Zeile",
            text: "Stadtwerke Musterstadt GmbH . Werkstr. 2 . 12345 Musterstadt\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nMusterstadt, 05.12.2026\n\nAbschlagsrechnung Gas\nKundennummer: 4711-0815\nRechnungsbetrag:\n72,00 E\nFallig am 15.12.2026\nIBAN DE02 1203 0000 0000 2020 51",
            sender: Some("Stadtwerke Musterstadt"),
            date: Some("2026-12-05"),
            amount: Some(7200),
            due: Some("2026-12-15"),
            iban: Some(true),
            doc_type: Some("Abrechnung"),
            ..Default::default()
        },
        Case {
            name: "Scan: Leerzeichen in Zahlen, O statt 0 in der IBAN",
            text: "Elektro Maier GmbH & Co. KG\nIndustriestr. 12, 12345 Musterstadt\n\nRechnung\nRechnungsdatum : 1 4.11.2026\nGesamtbetrag 1 249,50 €\nZahlbar bis 28.11.2026\nIBAN DE44 5OO1 0517 5407 3249 31",
            sender: Some("Elektro Maier"),
            amount: Some(124950),
            due: Some("2026-11-28"),
            iban: Some(true),
            doc_type: Some("Rechnung"),
            ..Default::default()
        },
        Case {
            name: "Scan: Datum mit Monatsnamen, Absender nur in der Fußzeile",
            text: "Ihre Rechnung\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nMünchen, 2. Dezember 2026\n\nRechnungsnummer 55-123\nLeistung November 2026\nRechnungsbetrag 59,00 EUR\nWird per Lastschrift eingezogen.\n\nMünchner Verkehrsgesellschaft mbH · Emmy-Noether-Str. 2 · 80992 München\nGeschäftsführung: ...",
            sender: Some("Münchner Verkehrsgesellschaft"),
            date: Some("2026-12-02"),
            amount: Some(5900),
            doc_type: Some("Rechnung"),
            paid: Some(true),
            ..Default::default()
        },
        Case {
            name: "Zahlungserinnerung mit Rechnung im Text",
            text: "Otto (GmbH & Co KG) · Werner-Otto-Str. 1-7 · 22179 Hamburg\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nHamburg, 30.11.2026\n\nZahlungserinnerung\nzu Ihrer Rechnung 123456789 vom 02.11.2026\nOffener Betrag 129,99 €\nBitte überweisen Sie den offenen Betrag bis zum 14.12.2026.",
            sender: Some("Otto"),
            date: Some("2026-11-30"),
            amount: Some(12999),
            due: Some("2026-12-14"),
            doc_type: Some("Mahnung"),
            ..Default::default()
        },
        // ---------------- Gegenprobe: nachträglich ergänzt, nicht auf die Regeln hin geschrieben
        Case {
            name: "1&1 Mobilfunk-Rechnung",
            text: "1&1 Telecom GmbH · Elgendorfer Str. 57 · 56410 Montabaur\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nMontabaur, 07.11.2026\n\nIhre Rechnung für Oktober 2026\nKundennummer K12345678\nRechnungsnummer 100123456789\n\nAll-Net-Flat L             29,99 €\nZusatzoptionen              5,00 €\nGesamtbetrag (brutto)      34,99 €\n\nDer Rechnungsbetrag wird am 14.11.2026 von Ihrem Konto DE02 1203 0000 0000 2020 51 abgebucht.",
            sender: Some("1&1"),
            date: Some("2026-11-07"),
            amount: Some(3499),
            due: Some("2026-11-14"),
            doc_type: Some("Rechnung"),
            paid: Some(true),
            ..Default::default()
        },
        Case {
            name: "Handwerker ohne Rechtsform, Skonto",
            text: "Malerbetrieb Jens Hoffmann\nMeisterbetrieb seit 1998\nGartenweg 3 · 12345 Musterstadt\n\nFamilie Muster\nMusterweg 1\n12345 Musterstadt\n\nDatum: 25.11.2026\n\nRechnung Nr. 2026-087\nMalerarbeiten Wohnzimmer und Flur\n\nNetto                     1.180,00 €\nzzgl. 19 % MwSt.            224,20 €\nRechnungsbetrag           1.404,20 €\n\nZahlbar bis 09.12.2026 ohne Abzug, bei Zahlung bis 02.12.2026 abzüglich 2 % Skonto.\nVolksbank Musterstadt · IBAN DE89 3704 0044 0532 0130 00",
            sender: Some("Hoffmann"),
            date: Some("2026-11-25"),
            amount: Some(140420),
            due: Some("2026-12-09"),
            iban: Some(true),
            doc_type: Some("Rechnung"),
            ..Default::default()
        },
        Case {
            name: "Techniker Krankenkasse Beitragsbescheinigung",
            text: "Techniker Krankenkasse\n22291 Hamburg\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nHamburg, 12. Januar 2026\n\nBescheinigung über gezahlte Beiträge 2025\nVersichertennummer A123456789\n\nKranken- und Pflegeversicherung     4.812,36 Euro\n\nDiese Bescheinigung können Sie für Ihre Steuererklärung verwenden.",
            sender: Some("Techniker Krankenkasse"),
            date: Some("2026-01-12"),
            doc_type: Some("Bescheinigung"),
            ..Default::default()
        },
        Case {
            name: "Strafzettel Verwarnungsgeld",
            text: "Stadt Musterstadt\nOrdnungsamt · Rathausplatz 1 · 12345 Musterstadt\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nMusterstadt, 19.11.2026\nAktenzeichen 51.2-2026-88812\n\nVerwarnung mit Verwarnungsgeld\nIhnen wird vorgeworfen, am 12.11.2026 um 10:42 Uhr in der Hauptstraße im Halteverbot geparkt zu haben.\nVerwarnungsgeld: 25,00 Euro\nBitte zahlen Sie das Verwarnungsgeld innerhalb einer Woche bis zum 26.11.2026.\nIBAN DE02 1203 0000 0000 2020 51",
            sender: Some("Stadt Musterstadt"),
            date: Some("2026-11-19"),
            amount: Some(2500),
            due: Some("2026-11-26"),
            iban: Some(true),
            ..Default::default()
        },
        Case {
            name: "Mietvertrag Wohnung",
            text: "Wohnungsmietvertrag\n\nzwischen\nImmobilien Schulz GmbH, Marktplatz 5, 12345 Musterstadt (Vermieter)\nund\nHerrn Paul Muster (Mieter)\n\n§ 1 Mietsache: 3-Zimmer-Wohnung, Musterweg 1, 1. OG links\n§ 2 Mietzeit: Das Mietverhältnis beginnt am 01.02.2027 und läuft auf unbestimmte Zeit.\n§ 3 Miete: Die monatliche Grundmiete beträgt 850,00 €, die Vorauszahlung auf Betriebskosten 210,00 €.\n§ 4 Kaution: drei Nettokaltmieten\n\nMusterstadt, den 15.12.2026",
            sender: Some("Immobilien Schulz"),
            date: Some("2026-12-15"),
            doc_type: Some("Vertrag"),
            kind: Some("contract"),
            category: Some("miete"),
            ..Default::default()
        },
        Case {
            name: "Allianz Hausrat Beitragsanpassung",
            text: "Allianz Versicherungs-AG · 10850 Berlin\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\n02.12.2026\nVersicherungsschein-Nr. AS-7788123\n\nIhre Hausratversicherung: neuer Beitrag ab 01.03.2027\nHauptfälligkeit: 01.03.\nJahresbeitrag bisher 118,40 €\nJahresbeitrag neu 126,90 €\nDen Beitrag buchen wir wie gewohnt von Ihrem Konto ab.",
            sender: Some("Allianz"),
            date: Some("2026-12-02"),
            amount: Some(12690),
            doc_type: Some("Versicherung"),
            kind: Some("contract"),
            category: Some("versicherung"),
            paid: Some(true),
            ..Default::default()
        },
        Case {
            name: "Tierarzt Rechnung bar bezahlt",
            text: "Tierarztpraxis am Park\nDr. Lena Vogt\nParkallee 9 · 12345 Musterstadt\n\nRechnung\nDatum 21.11.2026\nPatient: Bello (Hund)\n\nAllgemeine Untersuchung   23,62\nImpfung SHPPi+L           41,28\nSumme brutto              64,90 €\n\nBetrag bar erhalten. Vielen Dank!",
            sender: Some("Tierarztpraxis"),
            date: Some("2026-11-21"),
            amount: Some(6490),
            doc_type: Some("Rechnung"),
            paid: Some(true),
            ..Default::default()
        },
        Case {
            name: "Stromanbieter Willkommen mit Abschlag",
            text: "Lichtblick SE · Klostertor 1 · 20097 Hamburg\n\nHerrn Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nHamburg, 30.11.2026\n\nVertragsbestätigung Ökostrom\nLieferbeginn: 01.01.2027\nIhr monatlicher Abschlag: 67,00 €\nErstlaufzeit 12 Monate, danach monatlich kündbar.\nWir buchen den Abschlag monatlich zum 15. ab.",
            sender: Some("Lichtblick"),
            date: Some("2026-11-30"),
            amount: Some(6700),
            kind: Some("contract"),
            paid: Some(true),
            ..Default::default()
        },
        Case {
            name: "Rechnung auf Englisch",
            text: "Hetzner Online GmbH · Industriestr. 25 · 91710 Gunzenhausen\n\nInvoice no. 082000123456\nInvoice date: 01/12/2026\n\nCloud Server CX22       4,51 €\nVAT 19 %                0,86 €\nTotal                   5,37 €\n\nThe amount will be debited from your account.",
            sender: Some("Hetzner"),
            amount: Some(537),
            doc_type: Some("Rechnung"),
            ..Default::default()
        },
        Case {
            name: "Scan: zerrissene Zeilen, l statt 1",
            text: "Deutsche Telekom AG\nPostfach 1 00 03 · 48003 Münster\n\nHerrn Paul Muster\nMusterweg l\nl2345 Musterstadt\n\nDatum 0l.12.2026\n\nIhre Rechnung Dezember 2026\nBuchungskonto 4711 0815 12\nZu zahlender Betrag\n49,95 €\nDer Betrag wird am l0.12.2026 abgebucht.",
            sender: Some("Telekom"),
            amount: Some(4995),
            doc_type: Some("Rechnung"),
            paid: Some(true),
            ..Default::default()
        },
        Case {
            name: "Kündigung durch Kunde (eigener Brief)",
            text: "Paul Muster\nMusterweg 1\n12345 Musterstadt\n\nFitX Deutschland GmbH\nKundenservice\nPostfach 10 11 22\n45011 Essen\n\nMusterstadt, 01.12.2026\n\nKündigung meiner Mitgliedschaft Nr. 778812\n\nSehr geehrte Damen und Herren,\nhiermit kündige ich meine Mitgliedschaft fristgerecht zum nächstmöglichen Zeitpunkt.\n\nMit freundlichen Grüßen\nPaul Muster",
            sender: Some("FitX"),
            date: Some("2026-12-01"),
            doc_type: Some("Kündigung"),
            ..Default::default()
        },
        Case {
            name: "Zeugnis Arbeitgeber",
            text: "Muster Logistik GmbH · Hafenstr. 8 · 12345 Musterstadt\n\nArbeitszeugnis\n\nHerr Paul Muster, geboren am 03.04.1990, war vom 01.03.2020 bis zum 30.11.2026 in unserem Unternehmen als Disponent beschäftigt.\n\nMusterstadt, 30.11.2026",
            sender: Some("Muster Logistik"),
            date: Some("2026-11-30"),
            doc_type: Some("Bescheinigung"),
            keep: Some(true),
            ..Default::default()
        },
    ]
}

/// Wie beim Abgleich mit vorhandenen Absendern: Akzente zählen nicht („Telefönica“ = „Telefónica“)
fn norm(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .map(|c| match c {
            'ä' | 'á' | 'à' | 'â' => 'a',
            'ö' | 'ó' | 'ò' | 'ô' => 'o',
            'ü' | 'ú' | 'ù' | 'û' => 'u',
            'é' | 'è' | 'ê' => 'e',
            c => c,
        })
        .collect()
}

#[test]
fn eval() {
    let misses = score(cases());
    assert!(misses.is_empty(), "{} Abweichungen bei der Erkennung", misses.len());
}

/// Dieselben Briefe als Scan: `NV_EVAL_OCR=<ordner>` – erster Lauf legt `<n>.src` ab,
/// danach liest der Test `<n>.txt` (Text aus der Texterkennung) statt des Originals.
#[test]
#[ignore]
fn eval_ocr() {
    let Ok(dir) = std::env::var("NV_EVAL_OCR") else { return };
    let mut list = Vec::new();
    for (i, mut c) in cases().into_iter().enumerate() {
        let txt = format!("{dir}/{i}.txt");
        match std::fs::read_to_string(&txt) {
            Ok(t) => c.text = Box::leak(t.into_boxed_str()),
            Err(_) => std::fs::write(format!("{dir}/{i}.src"), c.text).expect("schreiben"),
        }
        list.push(c);
    }
    score(list);
}

fn score(list: Vec<Case>) -> Vec<String> {
    let own: Vec<String> = OWN.iter().map(|s| s.to_string()).collect();
    let mut stats: std::collections::BTreeMap<&str, (u32, u32)> = Default::default();
    let mut misses: Vec<String> = Vec::new();
    let mut check = |field: &'static str, case: &str, ok: bool, want: String, got: String| {
        let e = stats.entry(field).or_default();
        e.1 += 1;
        if ok {
            e.0 += 1;
        } else {
            misses.push(format!("{case:<52} {field:<9} erwartet {want:<28} erkannt {got}"));
        }
    };
    for c in list {
        let date = dates::issue_date(c.text, "");
        let ex = extract::extract(c.text, date.as_deref());
        let sender = detect::sender(c.text, &own);
        let doc_type = detect::doc_type("", c.text, &ex.kind);
        if let Some(want) = c.sender {
            let ok = if want == "-" { sender.is_none() } else { sender.as_deref().is_some_and(|s| norm(s).contains(&norm(want))) };
            check("absender", c.name, ok, want.into(), format!("{sender:?}"));
        }
        if let Some(want) = c.date {
            check("datum", c.name, date.as_deref() == Some(want), want.into(), format!("{date:?}"));
        }
        if let Some(want) = c.amount {
            check("betrag", c.name, ex.amount_cents == Some(want), format!("{want}"), format!("{:?}", ex.amount_cents));
        }
        if let Some(want) = c.due {
            check("frist", c.name, ex.due_date.as_deref() == Some(want), want.into(), format!("{:?}", ex.due_date));
        }
        if let Some(want) = c.iban {
            check("iban", c.name, !ex.iban.is_empty() == want, format!("{want}"), format!("{:?}", ex.iban));
        }
        if let Some(want) = c.doc_type {
            let ok = if want == "-" { doc_type.is_none() } else { doc_type == Some(want) };
            check("art", c.name, ok, want.into(), format!("{doc_type:?}"));
        }
        if let Some(want) = c.kind {
            check("typ", c.name, ex.kind == want, want.into(), format!("{:?}", ex.kind));
        }
        if let Some(want) = c.category {
            let head: String = c.text.chars().take(1500).collect();
            let got = if ex.category.is_empty() { contracts::guess_category(&head).to_string() } else { ex.category.clone() };
            check("kategorie", c.name, got == want, want.into(), got);
        }
        if let Some(want) = c.paid {
            check("bezahlt", c.name, ex.paid == want, format!("{want}"), format!("{}", ex.paid));
        }
        if let Some(want) = c.keep {
            let got = paper::keep_original("", c.text);
            check("original", c.name, got.is_some() == want, format!("{want}"), format!("{got:?}"));
        }
    }
    let (mut ok, mut all) = (0, 0);
    println!("\n--- Erkennung: Trefferquote je Angabe ---");
    for (f, (o, a)) in &stats {
        println!("{f:<10} {o:>3}/{a:<3} {:>5.1} %", *o as f64 * 100.0 / *a as f64);
        ok += o;
        all += a;
    }
    println!("GESAMT     {ok:>3}/{all:<3} {:>5.1} %", ok as f64 * 100.0 / all as f64);
    if !misses.is_empty() {
        println!("\n--- Abweichungen ---");
        for m in &misses {
            println!("{m}");
        }
    }
    misses
}
