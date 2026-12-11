// Blind test set 3 for the automatic document-title generator.
// Written independently of the implementation and of earlier test sets.
// Tuple: (case name, document text, required/forbidden title parts, own names)
// Required parts: every entry must match (alternatives separated by '|'),
// entries starting with '!' must NOT appear in the title.

pub fn cases() -> Vec<(&'static str, &'static str, &'static [&'static str], &'static [&'static str])> {
    vec![
        (
            "Nebenkostenabrechnung Privatvermieter",
            "Hans-Jürgen Kleber\n\
             Lindenweg 4, 94032 Passau\n\
             \n\
             Herrn\n\
             Paul Muster\n\
             Lindenweg 4, Whg. 2 OG links\n\
             94032 Passau\n\
             \n\
             Passau, 28.04.2026\n\
             \n\
             Nebenkostenabrechnung für den Zeitraum 01.01.2025 bis 31.12.2025\n\
             \n\
             Lieber Herr Muster,\n\
             anbei erhalten Sie die Betriebskostenabrechnung für das Jahr 2025.\n\
             \n\
             Kostenart            Gesamt      Ihr Anteil (68/240 m²)\n\
             Grundsteuer          612,00 €    173,40 €\n\
             Müllabfuhr           498,20 €    141,16 €\n\
             Wasser/Abwasser     1.204,50 €   341,28 €\n\
             Gebäudeversicherung  744,00 €    210,80 €\n\
             Treppenhausreinigung 960,00 €    272,00 €\n\
             Summe                            1.138,64 €\n\
             Ihre Vorauszahlungen 12 x 85,00 € 1.020,00 €\n\
             Nachzahlung                       118,64 €\n\
             \n\
             Bitte überweisen Sie den Betrag bis 31.05.2026 auf mein Konto\n\
             IBAN DE12 7405 0000 0012 3456 78.\n\
             \n\
             Mit freundlichen Grüßen\n\
             H.-J. Kleber",
            &["Nebenkostenabrechnung|Betriebskostenabrechnung", "2025", "!Paul Muster", "!Lieber"],
            &["Paul Muster"],
        ),
        (
            "Wohngeldbescheid Landratsamt",
            "Landratsamt Rottal-Inn · Wohngeldstelle · Ringstraße 4 · 84347 Pfarrkirchen\n\
             \n\
             Frau\n\
             Anna Muster\n\
             Bahnhofstr. 12\n\
             84347 Pfarrkirchen\n\
             \n\
             Ihr Zeichen         Unser Zeichen          Datum\n\
             -                   WG-22-0457/26          14.07.2026\n\
             \n\
             Bescheid über Wohngeld (Mietzuschuss)\n\
             \n\
             Sehr geehrte Frau Muster,\n\
             auf Ihren Antrag vom 02.05.2026 wird Ihnen für den Bewilligungszeitraum\n\
             01.05.2026 bis 30.04.2027 Wohngeld in Höhe von monatlich 214,00 EUR bewilligt.\n\
             Berücksichtigte Haushaltsmitglieder: 2\n\
             Zu berücksichtigende Miete: 640,00 EUR\n\
             Gesamteinkommen: 1.512,37 EUR\n\
             \n\
             Rechtsbehelfsbelehrung\n\
             Gegen diesen Bescheid kann innerhalb eines Monats nach seiner Bekanntgabe\n\
             Klage beim Bayerischen Verwaltungsgericht Regensburg erhoben werden.\n\
             \n\
             Mit freundlichen Grüßen\n\
             i.A. Huber",
            &["Wohngeld", "Bescheid|bescheid|Bewilligung", "Landratsamt|Rottal-Inn", "!Anna Muster", "!WG-22-0457/26"],
            &["Anna Muster"],
        ),
        (
            "BAföG Bescheid Studierendenwerk",
            "Studierendenwerk München Oberbayern\n\
             Amt für Ausbildungsförderung\n\
             Leopoldstraße 15, 80802 München\n\
             \n\
             Lena Muster\n\
             Schellingstr. 40\n\
             80799 München\n\
             \n\
             Förderungsnummer: 162 34 567 89 0 1\n\
             Datum: 03.11.2026\n\
             \n\
             Bescheid über Ausbildungsförderung nach dem Bundesausbildungsförderungsgesetz (BAföG)\n\
             für den Bewilligungszeitraum 10/2026 bis 09/2027\n\
             \n\
             Ausbildungsstätte: Ludwig-Maximilians-Universität München\n\
             Fachrichtung: Psychologie (B.Sc.), Fachsemester 3\n\
             \n\
             Monatlicher Förderungsbetrag: 812,00 EUR\n\
             davon Zuschuss 50 %, Staatsdarlehen 50 %\n\
             \n\
             Seite 1 von 4",
            &["BAföG|Ausbildungsförderung", "Bescheid|bescheid", "Studierendenwerk|Amt für Ausbildungsförderung", "!Lena Muster", "!162 34 567 89 0 1"],
            &["Lena Muster"],
        ),
        (
            "Rundfunkbeitrag Anmeldebestätigung",
            "ARD ZDF Deutschlandradio\n\
             Beitragsservice\n\
             50656 Köln\n\
             \n\
             Herrn Paul Muster\n\
             Am Anger 7\n\
             93047 Regensburg\n\
             \n\
             Beitragsnummer 487 512 963\n\
             Köln, 19.02.2026\n\
             \n\
             Bestätigung Ihrer Anmeldung\n\
             \n\
             Guten Tag Herr Muster,\n\
             vielen Dank für Ihre Anmeldung. Wir haben Ihre Wohnung ab 01.02.2026 unter der\n\
             oben genannten Beitragsnummer angemeldet.\n\
             Der Rundfunkbeitrag beträgt monatlich 18,36 Euro. Sie zahlen vierteljährlich\n\
             55,08 Euro, jeweils in der Mitte des Quartals.\n\
             \n\
             Ihr Beitragsservice",
            &["Rundfunkbeitrag|Beitragsservice|ARD ZDF", "Anmeldung|Anmeldebestätigung", "!487 512 963", "!Paul Muster"],
            &["Paul Muster"],
        ),
        (
            "Schornsteinfeger Feuerstättenschau",
            "Bezirksschornsteinfegermeister Thomas Rußwurm\n\
             Kehrbezirk Straubing 3 · Am Hagen 9 · 94315 Straubing · Tel. 09421 123456\n\
             \n\
             Eigentümer: Paul und Anna Muster\n\
             Objekt: Gartenstraße 21, 94315 Straubing\n\
             \n\
             Feuerstättenbescheid nach § 14a SchfHwG\n\
             (Ergebnis der Feuerstättenschau vom 12.09.2026)\n\
             \n\
             Feuerstätte              Brennstoff   Arbeit                 Häufigkeit\n\
             Gas-Brennwerttherme      Erdgas       Abgaswegüberprüfung    1 x jährl.\n\
             Kaminofen Wohnzimmer     Holz         Kehren Schornstein     2 x jährl.\n\
             \n\
             Die nächste Feuerstättenschau ist frühestens 2033 durchzuführen.\n\
             Gebühr: 72,40 EUR\n\
             \n\
             Straubing, 15.09.2026        T. Rußwurm",
            &["Schornsteinfeger|Rußwurm", "Feuerstätten", "2026", "!Paul", "!Anna Muster"],
            &["Paul Muster", "Anna Muster"],
        ),
        (
            "Strom Jahresabrechnung Stadtwerke",
            "Stadtwerke Landshut · Christoph-Dorner-Str. 9 · 84028 Landshut\n\
             \n\
             Paul Muster\n\
             Seligenthaler Str. 33\n\
             84034 Landshut\n\
             \n\
             Kundennummer 2004718832     Vertragskonto 300512498771\n\
             Rechnungsdatum 09.01.2026\n\
             \n\
             Jahresabrechnung Strom 2025\n\
             Abrechnungszeitraum 01.01.2025 - 31.12.2025\n\
             Zählernummer 1ESY1160712345\n\
             Verbrauch 2.418 kWh\n\
             \n\
             Gesamtbetrag brutto              912,77 €\n\
             abzüglich Abschläge            - 984,00 €\n\
             Guthaben                         71,23 €\n\
             \n\
             Ihr neuer Abschlag ab Februar 2026: 76,00 € monatlich\n\
             \n\
             Stadtwerke Landshut · Vorstand: Dr. A. Bauer · Amtsgericht Landshut HRA 1234",
            &["Stadtwerke Landshut|Stadtwerke", "Strom", "Jahresabrechnung|Abrechnung", "2025", "!2004718832", "!300512498771"],
            &["Paul Muster"],
        ),
        (
            "Grundsteuerwert Bescheid Finanzamt",
            "Finanzamt Deggendorf\n\
             Pfleggasse 18\n\
             94469 Deggendorf\n\
             \n\
             Eheleute\n\
             Paul und Anna Muster\n\
             Waldweg 2\n\
             94469 Deggendorf\n\
             \n\
             Aktenzeichen 161/123/45678/0001  Datum 22.03.2026\n\
             \n\
             Bescheid über den Grundsteuerwert auf den 01.01.2025 (Hauptfeststellung)\n\
             und\n\
             Bescheid über den Grundsteuermessbetrag auf den 01.01.2025\n\
             \n\
             Lage: Waldweg 2, Gemarkung Fischerdorf, Flurstück 412/3\n\
             Grundsteuerwert: 184.300 EUR\n\
             Steuermesszahl: 0,31 ‰\n\
             Grundsteuermessbetrag: 57,13 EUR\n\
             \n\
             Rechtsbehelfsbelehrung: Der Bescheid kann mit dem Einspruch angefochten werden.",
            &["Finanzamt Deggendorf|Finanzamt", "Grundsteuer", "2025", "!161/123/45678/0001", "!Paul"],
            &["Paul Muster", "Anna Muster"],
        ),
        (
            "Kfz-Steuerbescheid Hauptzollamt",
            "Hauptzollamt Landshut · Postfach 10 12 34 · 84013 Landshut\n\
             \n\
             Herrn Paul Muster\n\
             Isarstr. 18\n\
             84030 Ergolding\n\
             \n\
             Steuernummer/Kassenzeichen: 0418.7712.3345\n\
             Datum: 05.06.2026\n\
             \n\
             Kraftfahrzeugsteuerbescheid\n\
             \n\
             Amtliches Kennzeichen: LA-PM 482\n\
             Fahrzeug-Ident.-Nr.: WVWZZZ1KZBW123456\n\
             Steuerpflicht ab: 28.05.2026\n\
             Hubraum 1.498 cm³, CO2 118 g/km\n\
             Jahressteuer: 46,00 EUR\n\
             \n\
             Die Steuer wird per SEPA-Lastschrift jährlich im Voraus eingezogen.",
            &["Hauptzollamt|Zoll", "Kfz-Steuer|Kraftfahrzeugsteuer", "!0418.7712.3345", "!WVWZZZ1KZBW123456", "!Paul Muster"],
            &["Paul Muster"],
        ),
        (
            "Kfz-Versicherung Beitragsrechnung HUK",
            "HUK-COBURG\n\
             Allgemeine Versicherung AG\n\
             96444 Coburg\n\
             \n\
             Anna Muster · Fliederweg 9 · 93053 Regensburg\n\
             \n\
             Versicherungsschein-Nr. 0911/534882-K-17\n\
             Coburg, 14.11.2026\n\
             \n\
             Beitragsrechnung Kraftfahrtversicherung 2027\n\
             \n\
             Fahrzeug: Skoda Octavia Combi, R-AM 2207\n\
             Kfz-Haftpflicht SF 14 (35 %)       298,40 EUR\n\
             Vollkasko SF 12 (32 %) SB 300 €      341,77 EUR\n\
             Jahresbeitrag ab 01.01.2027          640,17 EUR\n\
             \n\
             Der Beitrag wird am 01.01.2027 abgebucht.\n\
             Sonderkündigungsrecht bei Beitragserhöhung bis 31.12.2026.",
            &["HUK", "Beitragsrechnung|Kfz-Versicherung|Kraftfahrtversicherung", "2027", "!0911/534882-K-17", "!Anna Muster"],
            &["Anna Muster"],
        ),
        (
            "Werkstatt Kostenvoranschlag",
            "AUTOHAUS BRANDL GmbH   Freie Kfz-Meisterwerkstatt\n\
             Industriestr. 5 · 94405 Landau a.d. Isar · Tel 09951/7788\n\
             \n\
             KOSTENVORANSCHLAG Nr. KV-26-0388\n\
             Datum: 18.08.2026\n\
             \n\
             Kunde: Paul Muster, Kirchplatz 1, 94405 Landau\n\
             Fahrzeug: VW Golf VII 1.4 TSI   Kennz.: DGF-PM 77   km-Stand 148.220\n\
             \n\
             Pos  Bezeichnung                         Menge   Preis\n\
             1    Bremsscheiben VA erneuern            2       189,00\n\
             2    Bremsbeläge VA                       1 Satz   64,50\n\
             3    Arbeitslohn AW                        14      196,00\n\
             4    Bremsflüssigkeit wechseln             1        39,90\n\
             Summe netto                                       489,40\n\
             MwSt 19 %                                          92,99\n\
             Gesamt                                            582,39 EUR\n\
             \n\
             Der Kostenvoranschlag ist unverbindlich und 4 Wochen gültig.",
            &["Autohaus Brandl|Brandl", "Kostenvoranschlag", "!KV-26-0388", "!Paul Muster"],
            &["Paul Muster"],
        ),
        (
            "Handwerker Angebot Malerbetrieb",
            "Angebot\n\
             \n\
             Nr. 2026-117   vom 02.03.2026\n\
             \n\
             Bauvorhaben: Renovierung Wohnung Muster, Kantstr. 8, 90429 Nürnberg\n\
             \n\
             Sehr geehrter Herr Muster,\n\
             wir bedanken uns für Ihre Anfrage und bieten Ihnen folgende Leistungen an:\n\
             \n\
             01  Wände und Decken Wohnzimmer spachteln und streichen, weiß   54 m²  à 14,50   783,00\n\
             02  Raufaser tapezieren Schlafzimmer                            38 m²  à 11,80   448,40\n\
             03  Heizkörper lackieren                                          3 St  à 85,00   255,00\n\
             Nettosumme                                                                  1.486,40\n\
             zzgl. 19 % USt.                                                               282,42\n\
             Angebotssumme                                                               1.768,82 €\n\
             \n\
             Mit freundlichen Grüßen\n\
             \n\
             Malerbetrieb Gerstl GmbH · Fürther Str. 220 · 90429 Nürnberg\n\
             Geschäftsführer: Markus Gerstl · Amtsgericht Nürnberg HRB 33412 · Sparkasse Nürnberg",
            &["Gerstl|Malerbetrieb", "Angebot", "!2026-117", "!Sehr geehrte", "!Paul Muster"],
            &["Paul Muster"],
        ),
        (
            "Abnahmeprotokoll Badsanierung",
            "Abnahmeprotokoll\n\
             gemäß § 640 BGB\n\
             \n\
             Auftragnehmer: Sanitär Wimmer GmbH & Co. KG, Gewerbepark 12, 94036 Passau\n\
             Auftraggeber: Anna Muster, Innstr. 44, 94032 Passau\n\
             Bauvorhaben: Sanierung Badezimmer EG\n\
             Auftrag vom: 14.04.2026\n\
             \n\
             Abnahme am: 26.06.2026, 10:30 Uhr\n\
             \n\
             [x] Die Leistung wird abgenommen.\n\
             [ ] Die Abnahme wird verweigert.\n\
             \n\
             Festgestellte Mängel:\n\
             1. Silikonfuge Duschtasse links unsauber - Nachbesserung bis 10.07.2026\n\
             2. Abdeckung Spiegelschrank fehlt\n\
             \n\
             Gewährleistungsfrist: 5 Jahre ab Abnahme\n\
             \n\
             ______________________          ______________________\n\
             Auftraggeber                    Auftragnehmer",
            &["Abnahmeprotokoll|Abnahme", "Wimmer|Sanitär|Bad", "!Anna Muster"],
            &["Anna Muster"],
        ),
        (
            "Arbeitsvertrag unbefristet",
            "ARBEITSVERTRAG\n\
             \n\
             zwischen\n\
             der Firma Brunner Logistik GmbH, Hafenstr. 3, 94469 Deggendorf\n\
             - nachfolgend „Arbeitgeber“ -\n\
             und\n\
             Frau Lena Muster, geb. 14.02.1998, wohnhaft Ulrichsberger Str. 5, 94469 Deggendorf\n\
             - nachfolgend „Arbeitnehmerin“ -\n\
             \n\
             § 1 Beginn des Arbeitsverhältnisses\n\
             Das Arbeitsverhältnis beginnt am 01.09.2026 und wird auf unbestimmte Zeit geschlossen.\n\
             Die ersten sechs Monate gelten als Probezeit.\n\
             \n\
             § 2 Tätigkeit\n\
             Die Arbeitnehmerin wird als Disponentin eingestellt.\n\
             \n\
             § 3 Vergütung\n\
             Das monatliche Bruttogehalt beträgt 3.450,00 EUR.\n\
             \n\
             § 4 Arbeitszeit\n\
             Die regelmäßige wöchentliche Arbeitszeit beträgt 40 Stunden.\n\
             \n\
             Seite 1 von 5",
            &["Arbeitsvertrag", "Brunner", "!Lena Muster"],
            &["Lena Muster"],
        ),
        (
            "Arbeitszeugnis qualifiziert",
            "Dachdeckerei Schöberl\n\
             \n\
             ARBEITSZEUGNIS\n\
             \n\
             Herr Paul Muster, geboren am 03.07.1991 in Vilshofen, war vom 01.04.2019 bis zum\n\
             30.09.2026 in unserem Unternehmen als Dachdeckergeselle beschäftigt.\n\
             \n\
             Zu seinen Aufgaben gehörten insbesondere die Eindeckung von Steil- und Flachdächern,\n\
             Klempnerarbeiten sowie die Anleitung von Auszubildenden.\n\
             \n\
             Herr Muster erledigte die ihm übertragenen Aufgaben stets zu unserer vollsten\n\
             Zufriedenheit. Sein Verhalten gegenüber Vorgesetzten, Kollegen und Kunden war stets\n\
             einwandfrei.\n\
             \n\
             Herr Muster verlässt uns auf eigenen Wunsch. Wir bedauern dies sehr und wünschen ihm\n\
             für seine berufliche und private Zukunft alles Gute.\n\
             \n\
             Vilshofen, 30.09.2026\n\
             \n\
             Dachdeckerei Schöberl e.K. · Inh. Georg Schöberl · Vilshofener Str. 77 · 94474 Vilshofen",
            &["Schöberl|Dachdeckerei", "Arbeitszeugnis|Zeugnis", "!Paul Muster"],
            &["Paul Muster"],
        ),
        (
            "Abmahnung durch Arbeitgeber",
            "Persönlich / Vertraulich\n\
             Per Boten\n\
             \n\
             Herrn\n\
             Paul Muster\n\
             Rosenau 4\n\
             84130 Dingolfing\n\
             \n\
             Dingolfing, 17.03.2026\n\
             \n\
             Abmahnung\n\
             \n\
             Sehr geehrter Herr Muster,\n\
             am 12.03.2026 sind Sie ohne vorherige Krankmeldung oder Urlaubsgenehmigung nicht zur\n\
             Arbeit erschienen. Damit haben Sie gegen Ihre arbeitsvertraglichen Pflichten verstoßen.\n\
             Wir mahnen Sie hiermit ausdrücklich ab. Im Wiederholungsfall müssen Sie mit einer\n\
             Kündigung des Arbeitsverhältnisses rechnen.\n\
             \n\
             Mit freundlichen Grüßen\n\
             Personalabteilung\n\
             \n\
             Kfz-Teile Pongratz GmbH · Gewerbering 8 · 84130 Dingolfing · AG Landshut HRB 9911 · GF Sabine Pongratz",
            &["Abmahnung", "Pongratz", "!Paul Muster", "!Sehr geehrte"],
            &["Paul Muster"],
        ),
        (
            "Elternzeit Bestätigung Arbeitgeber",
            "Personalabteilung\n\
             Krones AG · Böhmerwaldstraße 5 · 93073 Neutraubling\n\
             \n\
             Frau Anna Muster\n\
             Personalnummer 0047812\n\
             \n\
             Neutraubling, 08.05.2026\n\
             \n\
             Ihre Elternzeit\n\
             \n\
             Sehr geehrte Frau Muster,\n\
             hiermit bestätigen wir den Eingang Ihres Antrags auf Elternzeit vom 24.04.2026.\n\
             Ihre Elternzeit beginnt im Anschluss an den Mutterschutz am 19.07.2026 und endet am\n\
             18.07.2027. Während der Elternzeit ruht Ihr Arbeitsverhältnis.\n\
             Wir wünschen Ihnen und Ihrer Familie alles Gute.\n\
             \n\
             Freundliche Grüße\n\
             Krones AG",
            &["Krones", "Elternzeit", "!0047812", "!Anna Muster"],
            &["Anna Muster"],
        ),
        (
            "Arbeitsunfähigkeitsbescheinigung Papier",
            "Krankenkasse bzw. Kostenträger\n\
             AOK Bayern\n\
             Name, Vorname des Versicherten\n\
             Muster                     geb. am\n\
             Paul                       03.07.91\n\
             Kostenträgerkennung   Versicherten-Nr.   Status\n\
             108310400             A123456789         1000000\n\
             Betriebsstätten-Nr.   Arzt-Nr.           Datum\n\
             631234500             987654301          02.02.26\n\
             \n\
             Arbeitsunfähigkeitsbescheinigung\n\
             [x] Erstbescheinigung  [ ] Folgebescheinigung\n\
             arbeitsunfähig seit        02.02.26\n\
             voraussichtlich bis        06.02.26\n\
             festgestellt am            02.02.26\n\
             \n\
             Ausfertigung zur Vorlage beim Arbeitgeber\n\
             \n\
             Dr. med. Petra Hollerith, Fachärztin für Allgemeinmedizin, Marktplatz 2, 94424 Arnstorf",
            &["Arbeitsunfähigkeit|AU|Krankmeldung", "!A123456789", "!Paul"],
            &["Paul Muster"],
        ),
        (
            "Arztrechnung GOÄ privat",
            "Dr. med. Florian Achatz · Facharzt für Orthopädie · Bahnhofplatz 3 · 94315 Straubing\n\
             \n\
             Frau\n\
             Anna Muster\n\
             Stadtgraben 19\n\
             94315 Straubing\n\
             \n\
             Rechnung Nr. 26-04512                         Straubing, 21.10.2026\n\
             \n\
             Für die ärztliche Behandlung von: Anna Muster, geb. 09.11.1993\n\
             Diagnose: Lumbalgie (M54.5)\n\
             \n\
             Datum      GOÄ    Leistung                               Faktor   Betrag\n\
             07.10.26   1      Beratung                               2,3      10,72\n\
             07.10.26   7      Untersuchung Organsystem               2,3      21,45\n\
             07.10.26   5035   Röntgen LWS 2 Ebenen                   1,8      30,59\n\
             14.10.26   1      Beratung                               2,3      10,72\n\
             Rechnungsbetrag                                                 73,48 EUR\n\
             \n\
             Zahlbar innerhalb von 30 Tagen ohne Abzug.\n\
             Abrechnung über PVS Bayern GmbH",
            &["Achatz|Dr. Achatz|Orthopäd", "Rechnung|Arztrechnung", "!26-04512", "!Anna Muster"],
            &["Anna Muster"],
        ),
        (
            "Privatrezept Apotheke Scan",
            "Privatrezept\n\
             \n\
             Dr. med. Kerstin Wagenhuber\n\
             Kinder- und Jugendärztin\n\
             Ludwigstr. 6, 84478 Waldkraiburg\n\
             \n\
             für: Muster, Lena           geb. 22.06.2019\n\
             \n\
             Rp.\n\
             Ibuprofen Saft 4% 100 ml   N1\n\
             S: 3 x tgl. 5 ml bei Fieber\n\
             \n\
             Nasenspray E ratiopharm 0,05 %\n\
             \n\
             Waldkraiburg, 11.01.2026         Unterschrift Arzt",
            &["Rezept|Privatrezept", "Wagenhuber|Kinderärztin|Kinder- und Jugendärztin", "!22.06.2019"],
            &["Anna Muster", "Paul Muster"],
        ),
        (
            "Laborbefund Blutbild",
            "Labor Dr. Staber & Kollegen MVZ\n\
             Labordiagnostik · Mikrobiologie\n\
             \n\
             Einsender: Praxis Dr. Seidl, Regensburg        Auftrag: 2611-084532\n\
             Patient: Muster, Paul   geb. 03.07.1991   m\n\
             Eingang: 10.11.2026  Befund: 11.11.2026\n\
             \n\
             BEFUNDBERICHT - Endbefund\n\
             \n\
             Untersuchung          Ergebnis   Einheit    Referenz\n\
             Leukozyten            6,8        /nl        3,9 - 10,2\n\
             Hämoglobin            15,1       g/dl       13,5 - 17,2\n\
             HbA1c                 5,4        %          < 5,7\n\
             Cholesterin gesamt    231   H    mg/dl      < 200\n\
             LDL-Cholesterin       158   H    mg/dl      < 116\n\
             TSH                   1,92       mU/l       0,27 - 4,2\n\
             \n\
             Validiert: Dr. med. B. Staber, Facharzt für Laboratoriumsmedizin",
            &["Labor|Befund|Laborbefund|Blutbild", "!2611-084532", "!Paul"],
            &["Paul Muster"],
        ),
        (
            "Krankenhaus Entlassbrief",
            "Klinikum Passau · Klinik für Allgemein- und Viszeralchirurgie\n\
             Chefarzt Prof. Dr. med. R. Lindner\n\
             Innstraße 76 · 94032 Passau\n\
             \n\
             Herrn Dr. med. Seidl\n\
             Hausarztpraxis\n\
             Ludwigsplatz 4\n\
             94032 Passau\n\
             \n\
             Passau, 29.07.2026\n\
             \n\
             Entlassungsbericht\n\
             Patientin: Anna Muster, geb. 09.11.1993\n\
             stationärer Aufenthalt vom 24.07.2026 bis 29.07.2026\n\
             \n\
             Diagnosen:\n\
             Akute phlegmonöse Appendizitis (K35.8)\n\
             \n\
             Therapie:\n\
             Laparoskopische Appendektomie am 24.07.2026\n\
             \n\
             Verlauf: komplikationslos. Entlassung in gutem Allgemeinzustand.\n\
             Fäden-/Klammerentfernung am 10. postoperativen Tag beim Hausarzt.\n\
             \n\
             Mit freundlichen kollegialen Grüßen",
            &["Klinikum Passau|Klinikum", "Entlass", "!Anna Muster", "!Dr. med. Seidl"],
            &["Anna Muster"],
        ),
        (
            "Pflegegrad Bescheid Pflegekasse",
            "DAK-Gesundheit Pflegekasse · 20097 Hamburg\n\
             \n\
             Herrn\n\
             Josef Muster\n\
             c/o Paul Muster\n\
             Brunnenweg 3\n\
             94060 Pocking\n\
             \n\
             Versichertennummer: K412345678\n\
             Hamburg, 30.09.2026\n\
             \n\
             Ihr Antrag auf Leistungen der Pflegeversicherung\n\
             \n\
             Sehr geehrter Herr Muster,\n\
             nach dem Gutachten des Medizinischen Dienstes vom 18.09.2026 liegen bei Ihnen die\n\
             Voraussetzungen für den Pflegegrad 3 vor. Wir bewilligen Ihnen ab 01.08.2026 Pflegegeld\n\
             in Höhe von 599,00 Euro monatlich.\n\
             \n\
             Rechtsbehelfsbelehrung: Gegen diesen Bescheid können Sie innerhalb eines Monats\n\
             Widerspruch einlegen.",
            &["DAK", "Pflegegrad|Pflegekasse|Pflegeversicherung", "!K412345678", "!Sehr geehrte"],
            &["Paul Muster"],
        ),
        (
            "Rentenbescheid DRV",
            "Deutsche Rentenversicherung\n\
             Bayern Süd\n\
             \n\
             DRV Bayern Süd, 84024 Landshut\n\
             \n\
             Frau Maria Muster\n\
             Kreuzweg 1\n\
             94127 Neuburg am Inn\n\
             \n\
             Versicherungsnummer 12 090358 M 501\n\
             Landshut, 16.02.2026\n\
             \n\
             Rentenbescheid\n\
             Bescheid über die Regelaltersrente\n\
             \n\
             Sehr geehrte Frau Muster,\n\
             auf Ihren Antrag vom 12.11.2025 erhalten Sie von uns Regelaltersrente.\n\
             Die Rente beginnt am 01.04.2026.\n\
             Die laufende Zahlung beträgt ab 01.04.2026 monatlich 1.247,83 EUR.\n\
             \n\
             Seite 1 von 7",
            &["Rentenversicherung|DRV", "Rentenbescheid|Regelaltersrente|Rente", "!12 090358 M 501"],
            &["Maria Muster"],
        ),
        (
            "Riester Zulage Bescheinigung",
            "Union Investment Privatfonds GmbH · 60070 Frankfurt am Main\n\
             \n\
             Paul Muster\n\
             Bergstr. 9\n\
             94136 Thyrnau\n\
             \n\
             UniProfiRente   Vertragsnummer 7712 4459 01\n\
             Frankfurt, 12.02.2026\n\
             \n\
             Bescheinigung nach § 92 EStG für das Beitragsjahr 2025\n\
             \n\
             Eigenbeiträge 2025                          1.475,00 EUR\n\
             gutgeschriebene Zulagen für 2024            175,00 EUR\n\
             Stand des Altersvorsorgevermögens 31.12.2025  18.244,61 EUR\n\
             \n\
             Bitte bewahren Sie diese Bescheinigung für Ihre Steuererklärung auf.",
            &["Union Investment|UniProfiRente", "Riester|§ 92|Altersvorsorge|Bescheinigung", "2025", "!7712 4459 01"],
            &["Paul Muster"],
        ),
        (
            "Bausparvertrag Jahreskontoauszug",
            "Bausparkasse Schwäbisch Hall AG · 74520 Schwäbisch Hall\n\
             \n\
             Jahreskontoauszug 2025\n\
             Bausparvertrag Nr. 2.938.447.301 Tarif Fuchs 05\n\
             Bausparsumme 50.000,00 EUR\n\
             \n\
             Vertragsinhaber: Anna Muster\n\
             \n\
             Datum      Vorgang                      Betrag       Saldo\n\
             01.01.25   Vortrag                                  8.421,55\n\
             monatlich  Sparrate 12 x 100,00          1.200,00\n\
             31.12.25   Zinsen 0,10 %                      9,13\n\
             31.12.25   Kontogebühr                      -12,00\n\
             31.12.25   Saldo                                    9.618,68\n\
             \n\
             Bewertungszahl: 41,2 (Mindestbewertungszahl 60,0)",
            &["Schwäbisch Hall", "Bauspar|Kontoauszug|Jahreskontoauszug", "2025", "!2.938.447.301"],
            &["Anna Muster"],
        ),
        (
            "Kreditkartenabrechnung Barclays",
            "Barclays Visa\n\
             Monatsabrechnung vom 15.10.2026\n\
             Kartennummer 4567 XXXX XXXX 1209\n\
             Karteninhaber: PAUL MUSTER\n\
             \n\
             Buchungsdatum  Belegdatum  Beschreibung                      Betrag EUR\n\
             17.09.2026     16.09.2026  SHELL 2311 PASSAU                       68,12-\n\
             21.09.2026     20.09.2026  AMAZON.DE*AB12CD34                       24,99-\n\
             02.10.2026     01.10.2026  BOOKING.COM AMSTERDAM                   312,00-\n\
             08.10.2026     08.10.2026  ZAHLUNG DANKE                          500,00+\n\
             \n\
             Neuer Saldo                                                   1.104,87-\n\
             Mindestbetrag fällig am 08.11.2026                              110,49\n\
             \n\
             Barclays Bank Ireland PLC Hamburg Branch · Gasstraße 4c · 22761 Hamburg",
            &["Barclays", "Kreditkarte|Abrechnung|Monatsabrechnung", "Oktober 2026|10/2026", "!4567"],
            &["Paul Muster"],
        ),
        (
            "Depot Jahressteuerbescheinigung comdirect",
            "comdirect - eine Marke der Commerzbank AG\n\
             Pascalkehre 15 · 25451 Quickborn\n\
             \n\
             Frau Anna Muster · Moosweg 2 · 94036 Passau\n\
             \n\
             Jahressteuerbescheinigung 2025\n\
             Bescheinigung für alle privaten Konten und/oder Depots\n\
             Depotnummer 812 4477 01\n\
             \n\
             Höhe der Kapitalerträge                         1.342,18 EUR\n\
             Gewinn aus Aktienveräußerungen                    210,00 EUR\n\
             in Anspruch genommener Sparer-Pauschbetrag      1.000,00 EUR\n\
             Kapitalertragsteuer                                89,27 EUR\n\
             Solidaritätszuschlag                                4,90 EUR\n\
             \n\
             Diese Bescheinigung ist maschinell erstellt und wird nicht unterschrieben.",
            &["comdirect|Commerzbank", "Steuerbescheinigung|Jahressteuerbescheinigung", "2025", "!812 4477 01"],
            &["Anna Muster"],
        ),
        (
            "Kündigungsbestätigung Telekom",
            "Telekom Deutschland GmbH\n\
             Landgrabenweg 151 · 53227 Bonn\n\
             \n\
             Herrn Paul Muster\n\
             Weiherstraße 3\n\
             94491 Hengersberg\n\
             \n\
             Kundennummer 5550 4412 879    Datum 04.08.2026\n\
             \n\
             Bestätigung Ihrer Kündigung\n\
             \n\
             Guten Tag Herr Muster,\n\
             wir haben Ihre Kündigung erhalten. Ihr Vertrag MagentaZuhause L endet zum 31.10.2026.\n\
             Bitte senden Sie den gemieteten Router Speedport Smart 4 innerhalb von 14 Tagen nach\n\
             Vertragsende zurück.\n\
             Schade, dass Sie gehen. Wir würden uns freuen, Sie wieder als Kunden zu begrüßen.\n\
             \n\
             Freundliche Grüße\n\
             Ihre Telekom",
            &["Telekom", "Kündigungsbestätigung|Kündigung", "!5550 4412 879", "!Paul Muster"],
            &["Paul Muster"],
        ),
        (
            "Eigene Kündigung Fitnessstudio McFit",
            "Paul Muster\n\
             Gabelsbergerstr. 15\n\
             93047 Regensburg\n\
             \n\
             RSG Group GmbH / McFit\n\
             Tannenberg 4\n\
             96132 Schlüsselfeld\n\
             \n\
             Regensburg, 14.09.2026\n\
             \n\
             Kündigung meiner Mitgliedschaft\n\
             Mitgliedsnummer: 0815-332671\n\
             \n\
             Sehr geehrte Damen und Herren,\n\
             hiermit kündige ich meine Mitgliedschaft im Studio Regensburg fristgerecht zum\n\
             nächstmöglichen Zeitpunkt. Bitte bestätigen Sie mir die Kündigung und das\n\
             Vertragsende schriftlich.\n\
             \n\
             Mit freundlichen Grüßen\n\
             Paul Muster",
            &["Kündigung", "McFit|RSG", "!Paul Muster", "!0815-332671", "!Sehr geehrte"],
            &["Paul Muster"],
        ),
        (
            "Eigener Widerruf Onlinekauf",
            "Anna Muster · Lerchenfeld 7 · 84453 Mühldorf\n\
             \n\
             An\n\
             Otto GmbH & Co KG\n\
             Werner-Otto-Straße 1-7\n\
             22179 Hamburg\n\
             \n\
             Mühldorf, 06.03.2026\n\
             \n\
             Widerruf\n\
             \n\
             Hiermit widerrufe ich den von mir abgeschlossenen Vertrag über den Kauf der folgenden\n\
             Waren: Kaffeevollautomat DeLonghi Magnifica S, Bestellnummer 74.812.339.01,\n\
             bestellt am 24.02.2026, erhalten am 27.02.2026.\n\
             Bitte erstatten Sie den Kaufpreis von 349,99 EUR auf mein Konto.\n\
             \n\
             Anna Muster",
            &["Widerruf", "Otto", "!74.812.339.01", "!Anna Muster"],
            &["Anna Muster"],
        ),
        (
            "Eigene Reklamation Waschmaschine",
            "Paul Muster\n\
             Am Steinbruch 2\n\
             94551 Lalling\n\
             \n\
             MediaMarkt Deggendorf\n\
             Hans-Krämer-Str. 40\n\
             94469 Deggendorf\n\
             \n\
             12.06.2026\n\
             \n\
             Reklamation Waschmaschine Bosch WGG244A10 - Kaufbeleg vom 18.01.2026\n\
             \n\
             Sehr geehrte Damen und Herren,\n\
             die bei Ihnen gekaufte Waschmaschine zeigt seit dem 08.06.2026 die Fehlermeldung E18\n\
             und pumpt das Wasser nicht mehr ab. Ich mache hiermit meine Gewährleistungsrechte\n\
             geltend und bitte um Reparatur oder Ersatz innerhalb von 14 Tagen.\n\
             Eine Kopie des Kassenbons liegt bei.\n\
             \n\
             Mit freundlichen Grüßen\n\
             Paul Muster",
            &["Reklamation|Mängelrüge|Gewährleistung", "MediaMarkt|Media Markt", "!Paul Muster", "!Sehr geehrte"],
            &["Paul Muster"],
        ),
        (
            "Mahnung kleiner Laden",
            "Blumen Haslinger\n\
             Inh. Theresia Haslinger · Marktplatz 11 · 94505 Bernried\n\
             \n\
             Frau\n\
             Anna Muster\n\
             Sonnenhang 5\n\
             94505 Bernried\n\
             \n\
             Bernried, 19.11.2026\n\
             \n\
             2. Mahnung\n\
             \n\
             Liebe Frau Muster,\n\
             leider konnten wir zu unserer Rechnung Nr. 455 vom 30.09.2026 über den Hochzeitsschmuck\n\
             (Brautstrauß, Tischgestecke) noch keinen Zahlungseingang feststellen.\n\
             \n\
             offener Betrag            486,00 €\n\
             Mahngebühr                  5,00 €\n\
             zu zahlen                 491,00 €\n\
             \n\
             Bitte überweisen Sie den Betrag bis spätestens 03.12.2026.\n\
             Sollten Sie inzwischen bezahlt haben, betrachten Sie dieses Schreiben als gegenstandslos.\n\
             \n\
             Raiffeisenbank Deggendorf-Plattling-Sonnenwald · IBAN DE55 7416 0025 0000 4455 66",
            &["Haslinger|Blumen", "Mahnung", "!Anna Muster", "!Liebe"],
            &["Anna Muster"],
        ),
        (
            "Gerichtsvollzieher Zahlungsaufforderung",
            "Obergerichtsvollzieher Klaus Dengler\n\
             Amtsgericht Landshut - Gerichtsvollzieherverteilerstelle\n\
             Maximilianstr. 22, 84028 Landshut\n\
             \n\
             DR II 1847/26\n\
             \n\
             Herrn Paul Muster\n\
             Hagrainer Str. 1\n\
             84036 Landshut\n\
             \n\
             Landshut, 02.10.2026\n\
             \n\
             Zwangsvollstreckungssache\n\
             Gläubiger: Klarna Bank AB, vertreten durch EOS Deutscher Inkasso-Dienst GmbH\n\
             Schuldner: Paul Muster\n\
             \n\
             Zahlungsaufforderung mit Terminsbestimmung zur Abnahme der Vermögensauskunft\n\
             \n\
             Hauptforderung 612,40 EUR, Zinsen 38,12 EUR, Kosten 187,50 EUR\n\
             Gesamtforderung 838,02 EUR\n\
             \n\
             Termin zur Abgabe der Vermögensauskunft: 23.10.2026, 9:00 Uhr, in meinem Geschäftszimmer.",
            &["Gerichtsvollzieher|Dengler", "Vermögensauskunft|Zahlungsaufforderung|Zwangsvollstreckung", "!DR II 1847/26", "!Paul Muster"],
            &["Paul Muster"],
        ),
        (
            "Mietvertrag Wohnung",
            "Mietvertrag für Wohnraum\n\
             \n\
             Zwischen\n\
             Wohnbau Regensburg eG, Prüfeninger Str. 20, 93049 Regensburg (Vermieter)\n\
             und\n\
             Frau Lena Muster, bisher wohnhaft Am Gries 3, 94086 Bad Griesbach (Mieterin)\n\
             \n\
             wird folgender Mietvertrag geschlossen:\n\
             \n\
             § 1 Mieträume\n\
             Vermietet wird die Wohnung im Hause Kumpfmühler Str. 61, 93051 Regensburg,\n\
             2. Obergeschoss rechts, bestehend aus 2 Zimmern, Küche, Bad, Balkon, ca. 54 m².\n\
             \n\
             § 2 Mietzeit\n\
             Das Mietverhältnis beginnt am 01.10.2026 und läuft auf unbestimmte Zeit.\n\
             \n\
             § 3 Miete\n\
             Grundmiete 610,00 EUR, Betriebskostenvorauszahlung 140,00 EUR, Heizkosten 70,00 EUR.\n\
             Kaution: 1.830,00 EUR",
            &["Mietvertrag", "Wohnbau Regensburg|Kumpfmühler", "!Lena Muster"],
            &["Lena Muster"],
        ),
        (
            "Mieterhöhung Vonovia",
            "Vonovia SE · Universitätsstraße 133 · 44803 Bochum\n\
             \n\
             Herrn Paul Muster und Frau Anna Muster\n\
             Hirschbergstr. 12\n\
             81241 München\n\
             \n\
             Mietvertragsnummer 4711-0815-3\n\
             Bochum, 25.08.2026\n\
             \n\
             Mieterhöhungsverlangen gemäß § 558 BGB\n\
             \n\
             Sehr geehrte Mieter,\n\
             wir bitten Sie um Zustimmung zur Erhöhung der Nettokaltmiete von bisher 842,00 EUR\n\
             auf 925,00 EUR monatlich ab dem 01.11.2026. Zur Begründung verweisen wir auf den\n\
             Mietspiegel der Landeshauptstadt München 2025.\n\
             Bitte senden Sie die beigefügte Zustimmungserklärung bis 31.10.2026 unterschrieben zurück.\n\
             \n\
             Freundliche Grüße\n\
             Ihre Vonovia",
            &["Vonovia", "Mieterhöhung", "!4711-0815-3", "!Paul Muster"],
            &["Paul Muster", "Anna Muster"],
        ),
        (
            "Wohnungsübergabeprotokoll Auszug",
            "WOHNUNGSÜBERGABEPROTOKOLL\n\
             [ ] Einzug    [x] Auszug\n\
             \n\
             Objekt: Domplatz 3, 94032 Passau, 1. OG\n\
             Vermieter: Immobilien Feichtinger GmbH\n\
             Mieter: Paul Muster\n\
             Übergabe am: 30.09.2026\n\
             \n\
             Raum         Zustand              Mängel\n\
             Küche        gut                  -\n\
             Bad          gut                  Fliese hinter WC gesprungen\n\
             Wohnzimmer   renoviert            -\n\
             Flur         Gebrauchsspuren      Dübellöcher verschlossen\n\
             \n\
             Zählerstände:\n\
             Strom Nr. 99887766   34.118 kWh\n\
             Wasser kalt          412,8 m³\n\
             \n\
             Schlüssel übergeben: 3 x Wohnung, 2 x Haustür, 1 x Briefkasten\n\
             \n\
             Unterschrift Vermieter                Unterschrift Mieter",
            &["Übergabeprotokoll|Wohnungsübergabe", "!Paul Muster", "!99887766"],
            &["Paul Muster"],
        ),
        (
            "Vereinsbeitrag Rechnung Sportverein",
            "TSV 1880 Plattling e.V.\n\
             Abteilung Fußball und Turnen\n\
             \n\
             Familie Muster\n\
             Isarau 15\n\
             94447 Plattling\n\
             \n\
             Beitragsrechnung 2027\n\
             Mitgliedsnummer 1880-0442\n\
             \n\
             Liebe Mitglieder,\n\
             der Jahresbeitrag 2027 wird am 15.01.2027 per Lastschrift eingezogen.\n\
             \n\
             Familienbeitrag                       120,00 €\n\
             Spartenzuschlag Turnen (Lena)          24,00 €\n\
             Gesamt                                144,00 €\n\
             \n\
             Gläubiger-ID DE98ZZZ00000123456\n\
             Sportliche Grüße, eure Vorstandschaft\n\
             TSV 1880 Plattling e.V. · VR 401 Amtsgericht Deggendorf",
            &["TSV|Plattling", "Beitrag|Mitgliedsbeitrag|Vereinsbeitrag", "2027", "!1880-0442", "!DE98ZZZ00000123456"],
            &["Paul Muster", "Anna Muster"],
        ),
        (
            "Spendenquittung Zuwendungsbestätigung",
            "Bestätigung über Geldzuwendungen\n\
             im Sinne des § 10b des Einkommensteuergesetzes an eine der in § 5 Abs. 1 Nr. 9 des\n\
             Körperschaftsteuergesetzes bezeichneten Körperschaften\n\
             \n\
             Name und Anschrift des Zuwendenden:\n\
             Paul Muster, Mühlweg 8, 94099 Ruhstorf\n\
             \n\
             Betrag der Zuwendung - in Ziffern -   - in Buchstaben -       Tag der Zuwendung\n\
             250,00 €                               zweihundertfünfzig      Sammelbestätigung 2025\n\
             \n\
             Es handelt sich nicht um den Verzicht auf Erstattung von Aufwendungen.\n\
             Wir sind wegen Förderung mildtätiger Zwecke nach dem letzten uns zugegangenen\n\
             Freistellungsbescheid des Finanzamtes Bonn-Innenstadt vom 14.03.2024 von der\n\
             Körperschaftsteuer befreit.\n\
             \n\
             Bonn, 20.01.2026\n\
             Deutsches Komitee Katastrophenvorsorge e.V. / Aktion Deutschland Hilft e.V.",
            &["Aktion Deutschland Hilft|Deutschland Hilft", "Zuwendungsbestätigung|Spendenquittung|Spendenbescheinigung|Spende", "2025", "!Paul Muster"],
            &["Paul Muster"],
        ),
        (
            "Schulbescheinigung Gymnasium",
            "Comenius-Gymnasium Deggendorf\n\
             Jahnstraße 4 · 94469 Deggendorf · Tel. 0991 2970-0\n\
             \n\
             SCHULBESCHEINIGUNG\n\
             \n\
             Hiermit wird bestätigt, dass\n\
             Lena Muster, geboren am 22.06.2010,\n\
             im Schuljahr 2026/2027 die Jahrgangsstufe 11 unserer Schule besucht.\n\
             Der Schulbesuch endet voraussichtlich im Juli 2028 mit der Abiturprüfung.\n\
             \n\
             Diese Bescheinigung wird zur Vorlage bei der Familienkasse ausgestellt.\n\
             \n\
             Deggendorf, 21.09.2026\n\
             Sekretariat                          Siegel",
            &["Comenius|Gymnasium", "Schulbescheinigung", "2026/2027|2026/27|2026", "!22.06.2010"],
            &["Paul Muster", "Anna Muster"],
        ),
        (
            "Klassenfahrt Elternbrief Grundschule",
            "Grundschule St. Nikola Landshut\n\
             Klasse 4b · Klassenleitung Frau Eibl\n\
             \n\
             Landshut, im Oktober 2026\n\
             \n\
             Liebe Eltern der Klasse 4b,\n\
             \n\
             vom 04. bis 06. Mai 2027 fahren wir ins Schullandheim Habischried im Bayerischen Wald.\n\
             Die Kosten betragen voraussichtlich 165 € pro Kind (Übernachtung, Vollpension, Busfahrt,\n\
             Programm). Bitte überweisen Sie bis 30.11.2026 eine Anzahlung von 50 € auf das Klassenkonto.\n\
             \n\
             Am Elternabend am 12.11.2026 um 19 Uhr erhalten Sie alle weiteren Infos.\n\
             \n\
             Viele Grüße\n\
             Sabine Eibl\n\
             \n\
             - - - - - - - - - - - bitte abtrennen - - - - - - - - - - -\n\
             Unser Kind ______________ nimmt an der Klassenfahrt teil.  Unterschrift ____________",
            &["Klassenfahrt|Schullandheim", "Grundschule|St. Nikola|4b"],
            &["Paul Muster", "Anna Muster"],
        ),
        (
            "Hundehaftpflicht Versicherungsschein",
            "Uelzener Allgemeine Versicherungs-Gesellschaft a.G.\n\
             Veerßer Straße 65/67 · 29525 Uelzen\n\
             \n\
             VERSICHERUNGSSCHEIN\n\
             Tierhalter-Haftpflichtversicherung für Hunde\n\
             \n\
             Versicherungsnehmer: Anna Muster, Am Bach 6, 94574 Wallerfing\n\
             Versicherungsnummer: TH-44.812.773\n\
             Versicherter Hund: Bello, Labrador-Mischling, Chip-Nr. 276098106123456\n\
             \n\
             Versicherungsbeginn: 01.03.2026, 0 Uhr\n\
             Vertragsdauer: 1 Jahr, verlängert sich stillschweigend\n\
             Deckungssumme: 15 Mio. EUR pauschal\n\
             Selbstbeteiligung: 0 EUR\n\
             Jahresbeitrag inkl. 19 % Versicherungsteuer: 71,40 EUR\n\
             \n\
             Uelzen, 24.02.2026",
            &["Uelzener", "Hundehaftpflicht|Tierhalter-Haftpflicht|Versicherungsschein|Haftpflicht", "!TH-44.812.773", "!276098106123456"],
            &["Anna Muster"],
        ),
        (
            "Tierarzt Rechnung Katze",
            "Tierarztpraxis am Stadtpark\n\
             Dr. med. vet. Johanna Pichler · Stadtparkstr. 2 · 94032 Passau\n\
             \n\
             Rechnung 2026/1883                    Datum: 04.12.2026\n\
             \n\
             Tierhalter: Paul Muster, Neuburger Str. 51, 94036 Passau\n\
             Patient: Minka, Katze, EKH, weiblich, 7 Jahre\n\
             \n\
             Leistung (GOT)                             Anz.   Betrag\n\
             Allgemeine Untersuchung                     1      23,62\n\
             Impfung RCP + Tollwut                       1      31,10\n\
             Zahnsteinentfernung unter Narkose           1     148,40\n\
             Narkose Injektion                           1      52,98\n\
             Medikamente                                         18,40\n\
             Zwischensumme netto                                274,50\n\
             MwSt. 19 %                                          52,16\n\
             Gesamtbetrag                                       326,66 €\n\
             \n\
             Betrag dankend per EC-Karte erhalten.",
            &["Tierarzt|Tierarztpraxis|Pichler", "Rechnung", "!2026/1883", "!Paul Muster"],
            &["Paul Muster"],
        ),
        (
            "Fitnessstudio Vertrag Mitgliedschaft",
            "Mitgliedsvertrag\n\
             \n\
             FitX Deutschland GmbH · Studio Nürnberg Südstadt\n\
             \n\
             Mitglied: Lena Muster    geb. 22.06.2003\n\
             Anschrift: Wölckernstr. 15, 90459 Nürnberg\n\
             Mitgliedsnr.: 30018845221\n\
             \n\
             Tarif: FitX Flex   Vertragsbeginn: 01.02.2026   Laufzeit: monatlich kündbar\n\
             Monatsbeitrag: 24,99 €   Servicepauschale halbjährlich: 15,00 €\n\
             \n\
             Zahlungsweise: SEPA-Lastschrift\n\
             IBAN: DE45 7605 0101 0012 3456 78\n\
             \n\
             Mit meiner Unterschrift bestätige ich die AGB gelesen zu haben.\n\
             Nürnberg, 28.01.2026   Unterschrift Mitglied",
            &["FitX", "Mitgliedsvertrag|Vertrag|Mitgliedschaft", "!30018845221", "!Lena Muster"],
            &["Lena Muster"],
        ),
        (
            "Handyvertrag Vertragszusammenfassung o2",
            "Vertragszusammenfassung\n\
             \n\
             Die Vertragszusammenfassung enthält die Hauptelemente dieses Dienstangebots, wie es im\n\
             EU-Recht vorgeschrieben ist.\n\
             \n\
             Dienst/Tarif: O2 Mobile M (5G)\n\
             Anbieter: Telefónica Germany GmbH & Co. OHG, Georg-Brauchle-Ring 50, 80992 München\n\
             Kunde: Paul Muster   Kundennummer: 6012345678\n\
             Rufnummer: 0176 12345678\n\
             \n\
             Dienste und Geräte\n\
             Datenvolumen 50 GB, Allnet-Flat Telefonie und SMS, EU-Roaming\n\
             \n\
             Preis\n\
             monatlicher Grundpreis 29,99 €, einmaliger Anschlusspreis 39,99 €\n\
             \n\
             Laufzeit, Verlängerung und Kündigung\n\
             Mindestvertragslaufzeit 24 Monate ab 15.05.2026\n\
             \n\
             Datum: 15.05.2026",
            &["O2|o2|Telefónica|Telefonica", "Vertragszusammenfassung|Mobilfunkvertrag|Vertrag", "!6012345678", "!0176 12345678"],
            &["Paul Muster"],
        ),
        (
            "Amazon Rechnung deutsch",
            "Rechnung\n\
             Bestellnummer 302-4418823-1176345\n\
             Rechnungsdatum / Lieferdatum 17 März 2026\n\
             Rechnungsnummer DE6A2B3C4D5E\n\
             Zahlungsreferenznummer 3hZ8kQ2mXyz\n\
             \n\
             Verkauft von Amazon EU S.à r.l.\n\
             USt-ID DE814584193\n\
             \n\
             Rechnungsadresse            Lieferadresse\n\
             Anna Muster                 Anna Muster\n\
             Rotkreuzplatz 4             Rotkreuzplatz 4\n\
             80634 München               80634 München\n\
             \n\
             Beschreibung                                   Menge  Stückpreis   USt.   Preis\n\
             Philips Sonicare Ersatzbürsten 8er Pack        1      29,99 €      19%    29,99 €\n\
             Brita Marella Wasserfilter                     1      19,49 €      19%    19,49 €\n\
             Rechnungsbetrag                                                           49,48 €\n\
             \n\
             Amazon EU S.à r.l., 38 avenue John F. Kennedy, L-1855 Luxemburg",
            &["Amazon", "Rechnung", "!302-4418823-1176345", "!DE6A2B3C4D5E", "!Anna Muster"],
            &["Anna Muster"],
        ),
        (
            "Apple Invoice english",
            "Apple\n\
             \n\
             Invoice\n\
             \n\
             APPLE ACCOUNT          paul.muster@example.de\n\
             DATE                   Oct 3, 2026\n\
             ORDER ID               MT4Q9ZK2LP\n\
             DOCUMENT NO.           188274910233\n\
             \n\
             BILLED TO\n\
             Paul Muster\n\
             Bachgasse 2\n\
             94032 Passau\n\
             GERMANY\n\
             \n\
             iCloud+\n\
             iCloud+ with 200 GB (Monthly)            €2.99\n\
             Renews Nov 3, 2026\n\
             \n\
             Subtotal  €2.51\n\
             VAT 19%   €0.48\n\
             TOTAL     €2.99\n\
             \n\
             Apple Distribution International Ltd., Hollyhill Industrial Estate, Cork, Ireland",
            &["Apple|iCloud", "Invoice|Rechnung", "October 2026|Oktober 2026|10/2026", "!MT4Q9ZK2LP", "!188274910233"],
            &["Paul Muster"],
        ),
        (
            "Hetzner Rechnung Business",
            "Hetzner Online GmbH · Industriestr. 25 · 91710 Gunzenhausen\n\
             \n\
             NexoraHost\n\
             Paul Muster\n\
             Gewerbestr. 4\n\
             94032 Passau\n\
             \n\
             Rechnung\n\
             Rechnungsnr.: 084000417722\n\
             Kundennummer: K0812345678\n\
             Datum: 01.11.2026\n\
             \n\
             Pos. Produkt                         Zeitraum                   Betrag\n\
             1    Dedicated Server AX52 #2271044  01.11.2026 - 30.11.2026    59,00 €\n\
             2    Primäre IPv4                    01.11.2026 - 30.11.2026     1,70 €\n\
             3    Storage Box BX21 #448812        01.11.2026 - 30.11.2026    10,90 €\n\
             Summe netto                                                 71,60 €\n\
             USt. 19 %                                                   13,60 €\n\
             Gesamtbetrag                                                85,20 €\n\
             \n\
             Der Betrag wird per SEPA-Lastschrift eingezogen.\n\
             Hetzner Online GmbH · Geschäftsführer Martin Hetzner, Stephan Konvickova, Günther Müller · AG Ansbach HRB 6089",
            &["Hetzner", "Rechnung", "November 2026|11/2026", "!084000417722", "!K0812345678", "!NexoraHost"],
            &["NexoraHost", "Paul Muster"],
        ),
        (
            "IONOS Rechnung Domain",
            "IONOS SE · Elgendorfer Str. 57 · 56410 Montabaur\n\
             \n\
             Frau Anna Muster\n\
             Höhenweg 1\n\
             94571 Schaufling\n\
             \n\
             Rechnung DE 2026-7712-4498\n\
             Vertragsnummer 88123344\n\
             Kundennummer 41775322\n\
             Rechnungsdatum 12.06.2026\n\
             \n\
             Domain muster-familie.de, Abrechnungszeitraum 12.06.2026 - 11.06.2027   12,00 €\n\
             Mail Basic 1 Postfach, 12.06.2026 - 11.07.2026                           1,00 €\n\
             Netto 13,00 €   MwSt. 19 % 2,47 €   Brutto 15,47 €\n\
             \n\
             IONOS SE · Vorstand: Achim Weiß · Amtsgericht Montabaur HRB 24498",
            &["IONOS", "Rechnung", "Juni 2026|06/2026|2026", "!2026-7712-4498", "!41775322"],
            &["Anna Muster"],
        ),
        (
            "Netflix Zahlungsbestätigung Mail",
            "Von: Netflix <info@account.netflix.com>\n\
             Gesendet: Montag, 9. November 2026 07:14\n\
             An: lena.muster@example.de\n\
             Betreff: Deine Rechnung für Netflix\n\
             \n\
             Hallo Lena,\n\
             \n\
             vielen Dank für deine Zahlung.\n\
             \n\
             Abo: Standard\n\
             Betrag: 13,99 €\n\
             Abrechnungszeitraum: 09.11.2026 - 08.12.2026\n\
             Zahlungsmethode: PayPal\n\
             \n\
             Dein Netflix-Team\n\
             Netflix International B.V. · Karperstraat 8-10 · 1075 KZ Amsterdam",
            &["Netflix", "Rechnung|Zahlung|Zahlungsbestätigung", "November 2026|11/2026", "!Lena"],
            &["Lena Muster"],
        ),
        (
            "Lieferschein Baustoffhandel",
            "LIEFERSCHEIN   Nr. LS 2026-031887\n\
             \n\
             Baustoffe Hiendl GmbH · Ziegeleistr. 3 · 94327 Bogen\n\
             \n\
             Lieferanschrift: Baustelle Muster, Am Sonnenhang 9, 94336 Hunderdorf\n\
             Kunde: Paul Muster, Kd.-Nr. 22981\n\
             Lieferdatum: 23.04.2026    Fahrer: Kerscher    LKW: SR-HD 210\n\
             \n\
             Pos  Art.-Nr.   Bezeichnung                         Menge   Einheit\n\
             1    100452     Porenbeton Planstein 36,5 cm         18      Pal\n\
             2    201110     Dünnbettmörtel 25 kg                 40      Sack\n\
             3    300015     Kranentladung                         1      Pausch.\n\
             \n\
             Ware vollständig und unbeschädigt erhalten:\n\
             ____________________ Unterschrift Empfänger",
            &["Hiendl|Baustoffe", "Lieferschein", "!LS 2026-031887", "!Paul Muster"],
            &["Paul Muster"],
        ),
        (
            "Garantiekarte Kaffeemaschine",
            "GARANTIEKARTE / WARRANTY CARD\n\
             \n\
             JURA Elektroapparate AG · Kaffeeweltstrasse 10 · CH-4626 Niederbuchsiten\n\
             \n\
             Modell / Model: JURA E8 (EC) Piano Black\n\
             Seriennummer / Serial No.: 13.4421.776\n\
             Kaufdatum / Date of purchase: 02.12.2026\n\
             Händler / Dealer: Expert Kirchner, Vilshofen\n\
             \n\
             Garantiezeit: 24 Monate ab Kaufdatum.\n\
             Bitte bewahren Sie diese Karte zusammen mit dem Kaufbeleg auf.\n\
             Registrieren Sie Ihr Gerät unter jura.com/register und erhalten Sie 1 Jahr\n\
             Garantieverlängerung.",
            &["JURA|Jura", "Garantie|Warranty", "!13.4421.776"],
            &["Paul Muster"],
        ),
        (
            "Reisepass Antrag Bürgerbüro",
            "Stadt Straubing - Bürgerbüro\n\
             Theresienplatz 2, 94315 Straubing\n\
             \n\
             Antrag auf Ausstellung eines Reisepasses\n\
             (§ 6 PassG)\n\
             \n\
             Familienname: Muster\n\
             Vornamen: Anna Maria\n\
             Geburtsname: Huber\n\
             Tag und Ort der Geburt: 09.11.1993, Straubing\n\
             Größe: 168 cm    Augenfarbe: grün\n\
             Anschrift: Stadtgraben 19, 94315 Straubing\n\
             \n\
             [x] Reisepass 48 Seiten   [ ] Express\n\
             Gebühr: 70,00 EUR\n\
             \n\
             Abholung voraussichtlich ab: 18.03.2026\n\
             Antragsdatum: 19.02.2026        Sachbearbeiter: Gruber",
            &["Reisepass", "Antrag|Pass", "Straubing|Bürgerbüro", "!Anna", "!09.11.1993"],
            &["Anna Muster"],
        ),
        (
            "Hotelrechnung Wien",
            "HOTEL DANIEL VIENNA\n\
             Landstraßer Gürtel 5 · 1030 Wien · Österreich\n\
             UID ATU12345678\n\
             \n\
             Rechnung Nr. 118842                  Wien, 16.08.2026\n\
             Zimmer 412    Anreise 13.08.2026    Abreise 16.08.2026\n\
             Gast: Herr Paul Muster, 2 Personen\n\
             \n\
             Datum      Leistung                           Betrag EUR\n\
             13.08.26   Logis Doppelzimmer                  139,00\n\
             14.08.26   Logis Doppelzimmer                  139,00\n\
             15.08.26   Logis Doppelzimmer                  139,00\n\
             13.-15.08. Frühstück 2 Pers. x 3               84,00\n\
             16.08.26   Ortstaxe Wien 3,2 %                  13,34\n\
             Gesamt                                         514,34\n\
             darin enthalten 10 % USt                        39,74\n\
             darin enthalten 20 % USt                        14,00\n\
             \n\
             Bezahlt mit Mastercard **** 5521",
            &["Hotel Daniel|Hotel", "Rechnung|Hotelrechnung", "!118842", "!Paul Muster"],
            &["Paul Muster"],
        ),
        (
            "Mietwagen Sixt Rechnung",
            "SIXT\n\
             Sixt GmbH & Co. Autovermietung KG · Zugspitzstraße 1 · 82049 Pullach\n\
             \n\
             RECHNUNG / INVOICE\n\
             Rechnungs-Nr. 9471882301   Mietvertrag 7722841155\n\
             Datum 22.07.2026\n\
             \n\
             Mieter: Anna Muster\n\
             Fahrzeug: BMW 118i, M-SX 4410, Gruppe CDMR\n\
             Anmietung: 18.07.2026 09:00  Flughafen München T2\n\
             Rückgabe:  22.07.2026 17:30  Flughafen München T2\n\
             Gefahrene km: 1.204\n\
             \n\
             Zeitmiete 4 Tage                  196,00\n\
             Haftungsreduzierung               64,00\n\
             Flughafengebühr                   28,50\n\
             Nettobetrag                      288,50\n\
             MwSt 19 %                         54,82\n\
             Gesamtbetrag EUR                 343,32",
            &["Sixt", "Rechnung|Mietwagen|Invoice", "!9471882301", "!7722841155", "!Anna Muster"],
            &["Anna Muster"],
        ),
        (
            "Parkverstoss Verwarnung Stadt",
            "Stadt Regensburg\n\
             Amt für öffentliche Ordnung und Straßenverkehr\n\
             - Verkehrsüberwachung -\n\
             \n\
             Herrn Paul Muster\n\
             Prüfeninger Schloßstr. 11\n\
             93051 Regensburg\n\
             \n\
             Aktenzeichen: 702.3.118.774512.6\n\
             Datum: 12.05.2026\n\
             \n\
             Verwarnung mit Verwarnungsgeld\n\
             \n\
             Ihnen wird vorgeworfen, am 28.04.2026 um 14:22 Uhr in Regensburg, Bismarckplatz,\n\
             als Halter des Pkw R-PM 1207 im eingeschränkten Halteverbot geparkt zu haben.\n\
             § 41 Abs. 1 iVm Anlage 2, § 49 StVO; § 24 StVG; 52.1 BKat\n\
             \n\
             Verwarnungsgeld: 25,00 EUR\n\
             Bitte zahlen Sie innerhalb einer Woche unter Angabe des Aktenzeichens.",
            &["Stadt Regensburg|Regensburg", "Verwarnung|Verwarnungsgeld|Parkverstoß|Knöllchen|Strafzettel", "!702.3.118.774512.6", "!Paul Muster"],
            &["Paul Muster"],
        ),
        (
            "Steuer-ID Mitteilung BZSt",
            "Bundeszentralamt für Steuern · 53221 Bonn\n\
             \n\
             Lena Muster\n\
             Gartenstraße 21\n\
             94315 Straubing\n\
             \n\
             Bonn, 03.08.2026\n\
             \n\
             Mitteilung Ihrer Identifikationsnummer\n\
             gemäß § 139b der Abgabenordnung\n\
             \n\
             Ihre Identifikationsnummer lautet:\n\
             \n\
             48 115 702 339\n\
             \n\
             Diese Nummer ist Ihnen dauerhaft zugeordnet und ändert sich auch bei einem Umzug oder\n\
             einer Namensänderung nicht. Bitte bewahren Sie dieses Schreiben sorgfältig auf.",
            &["Bundeszentralamt|BZSt", "Identifikationsnummer|Steuer-ID|Steuer-Identifikationsnummer", "!48 115 702 339", "!Lena Muster"],
            &["Lena Muster"],
        ),
        (
            "Grundsteuer Bescheid Gemeinde",
            "Gemeinde Tittling\n\
             Kassen- und Steueramt · Marktplatz 10 · 94104 Tittling\n\
             \n\
             Paul Muster\n\
             Dreiburgenstr. 14\n\
             94104 Tittling\n\
             \n\
             Kassenzeichen 0.1100.004471.9\n\
             Tittling, 18.01.2026\n\
             \n\
             Bescheid über Grundbesitzabgaben für das Jahr 2026\n\
             \n\
             Abgabenart        Bemessung     Hebesatz   Jahresbetrag\n\
             Grundsteuer B      57,13 €       380 %       217,09 €\n\
             Fälligkeiten: 15.02. / 15.05. / 15.08. / 15.11.2026 je 54,27 €\n\
             \n\
             Der Bescheid gilt auch für die Folgejahre, solange kein neuer Bescheid ergeht.",
            &["Tittling|Gemeinde", "Grundsteuer|Grundbesitzabgaben", "2026", "!0.1100.004471.9"],
            &["Paul Muster"],
        ),
        (
            "Lohnsteuerbescheinigung",
            "Ausdruck der elektronischen Lohnsteuerbescheinigung für 2025\n\
             Nachfolgende Daten wurden maschinell an die Finanzverwaltung übertragen.\n\
             \n\
             Arbeitgeber: ZF Friedrichshafen AG, Werk Passau, Donaustr. 25-71, 94034 Passau\n\
             \n\
             Arbeitnehmer: Paul Muster        Identifikationsnummer: 57 230 118 664\n\
             Personalnummer: 77812             eTIN: MSTRPL91G03\n\
             Steuerklasse: 3                   Dauer des Dienstverhältnisses: 01.01. - 31.12.\n\
             \n\
             3.  Bruttoarbeitslohn                              58.412,33\n\
             4.  Einbehaltene Lohnsteuer                         6.102,00\n\
             5.  Einbehaltener Solidaritätszuschlag                  0,00\n\
             6.  Einbehaltene Kirchensteuer                        488,16\n\
             22a Arbeitgeberanteil Rentenversicherung            5.432,35\n\
             23a Arbeitnehmeranteil Rentenversicherung           5.432,35",
            &["Lohnsteuerbescheinigung", "2025", "ZF", "!57 230 118 664", "!Paul Muster"],
            &["Paul Muster"],
        ),
        (
            "Gehaltsabrechnung Oktober",
            "Brunner Logistik GmbH · Hafenstr. 3 · 94469 Deggendorf\n\
             \n\
             Abrechnung der Brutto/Netto-Bezüge für Oktober 2026\n\
             \n\
             Pers.-Nr. 00412    Lena Muster    StKl 1    Konf. rk    KV AOK Bayern\n\
             Eintritt 01.09.2026\n\
             \n\
             Lohnart                       Betrag\n\
             Gehalt                       3.450,00\n\
             VL Arbeitgeberzuschuss          26,59\n\
             Gesamtbrutto                 3.476,59\n\
             Lohnsteuer                     428,16\n\
             Kirchensteuer                   34,25\n\
             KV/PV/RV/AV AN-Anteil          722,61\n\
             Nettobetrag                  2.291,57\n\
             Überweisung an DE12 7415 0000 0000 0000 00   2.291,57",
            &["Brunner", "Gehaltsabrechnung|Lohnabrechnung|Entgeltabrechnung|Abrechnung", "Oktober 2026|10/2026", "!00412", "!Lena Muster"],
            &["Lena Muster"],
        ),
        (
            "Bewerbungsabsage Mail",
            "Von: Recruiting Team <jobs@infineon.com>\n\
             Datum: 21. Oktober 2026 um 10:02\n\
             Betreff: Ihre Bewerbung als Werkstudent IT Security (Job-ID 2026-34518)\n\
             An: Lena Muster <lena.muster@example.de>\n\
             \n\
             Sehr geehrte Frau Muster,\n\
             \n\
             vielen Dank für Ihr Interesse an Infineon und die Zeit, die Sie in Ihre Bewerbung\n\
             investiert haben. Nach sorgfältiger Prüfung müssen wir Ihnen leider mitteilen, dass wir\n\
             uns für andere Kandidat*innen entschieden haben.\n\
             \n\
             Wir wünschen Ihnen für Ihren weiteren Weg alles Gute.\n\
             \n\
             Mit freundlichen Grüßen\n\
             Ihr Infineon Talent Acquisition Team\n\
             Infineon Technologies AG · Am Campeon 1-15 · 85579 Neubiberg",
            &["Infineon", "Absage|Bewerbung", "!2026-34518", "!Lena Muster", "!Sehr geehrte"],
            &["Lena Muster"],
        ),
        (
            "Privatbrief von Oma handschriftlich",
            "Freyung, den 3. Dez. 2026\n\
             \n\
             Liebe Lena,\n\
             \n\
             vielen Dank für deinen lieben Brief und die Fotos vom Urlaub. Opa hat sich so gefreut,\n\
             er hat sie gleich an den Kühlschrank gehängt. Bei uns liegt schon der erste Schnee und\n\
             ich backe gerade Vanillekipferl, die bringe ich euch an Weihnachten mit.\n\
             Pass gut auf dich auf im Studium und iss genug!\n\
             \n\
             Ganz viele Bussis\n\
             deine Oma Resi\n\
             \n\
             P.S. Ich hab dir 50 € beigelegt, kauf dir was Schönes.",
            &["Brief|Privatbrief", "Oma|Resi", "!Lena"],
            &["Lena Muster"],
        ),
        (
            "Glückwunschkarte Hochzeit",
            "Zur Hochzeit\n\
             die herzlichsten Glückwünsche!\n\
             \n\
             Liebe Anna, lieber Paul,\n\
             \n\
             wir wünschen euch alles Liebe für euren gemeinsamen Weg,\n\
             viel Glück, Gesundheit und immer ein Lachen im Herzen.\n\
             \n\
             Eure Kollegen vom Team Einkauf\n\
             Michi, Steffi, Bernd & Conny\n\
             \n\
             12. Juni 2026",
            &["Hochzeit|Glückwunsch|Glückwunschkarte", "!Liebe Anna", "!Paul"],
            &["Anna Muster", "Paul Muster"],
        ),
        (
            "Zeugnis Grundschule Halbjahr",
            "Grundschule Hutthurm\n\
             \n\
             ZWISCHENZEUGNIS\n\
             Schuljahr 2025/2026\n\
             \n\
             für Lena Muster\n\
             Jahrgangsstufe 3\n\
             \n\
             Lena arbeitet im Unterricht aufmerksam und mit großem Eifer mit. Sie bringt sich mit\n\
             eigenen Ideen ein und hilft Mitschülern gern. Im Fach Deutsch liest sie flüssig und\n\
             sinnbetont. In Mathematik löst sie Sachaufgaben sicher.\n\
             \n\
             Deutsch 2   Mathematik 1   Heimat- und Sachunterricht 2   Englisch 2\n\
             Religionslehre 1   Musik 2   Kunst 1   Sport 2\n\
             \n\
             Hutthurm, 13. Februar 2026\n\
             Klassenleiterin                Schulleiter              Erziehungsberechtigte/r",
            &["Grundschule Hutthurm|Grundschule", "Zwischenzeugnis|Zeugnis", "2025/2026|2025/26|2026"],
            &["Paul Muster", "Anna Muster"],
        ),
        (
            "Kita Betreuungsvertrag",
            "Betreuungsvertrag\n\
             für die Kindertageseinrichtung Kinderhaus Sonnenschein\n\
             Träger: Katholische Kirchenstiftung St. Peter, Kirchgasse 1, 94209 Regen\n\
             \n\
             zwischen dem Träger\n\
             und den Personensorgeberechtigten\n\
             Paul Muster und Anna Muster, Zwieseler Str. 30, 94209 Regen\n\
             \n\
             für das Kind: Lena Muster, geb. 14.05.2023\n\
             \n\
             § 1 Aufnahme\n\
             Das Kind wird ab 01.09.2026 in die Krippengruppe „Marienkäfer“ aufgenommen.\n\
             \n\
             § 2 Buchungszeit\n\
             Buchungszeit täglich 7 bis 8 Stunden, Mo-Fr 7:30 - 15:00 Uhr\n\
             \n\
             § 3 Elternbeitrag\n\
             Monatlicher Beitrag 268,00 EUR zzgl. Spielgeld 5,00 EUR und Verpflegung 3,20 EUR/Tag.",
            &["Betreuungsvertrag|Kita-Vertrag|Kitavertrag|Vertrag", "Sonnenschein|Kinderhaus|Kita", "!14.05.2023", "!Paul"],
            &["Paul Muster", "Anna Muster"],
        ),
        (
            "Strafzettel aus Österreich",
            "Bezirkshauptmannschaft Schärding\n\
             Ludwig-Pfliegl-Gasse 11-13, 4780 Schärding, Österreich\n\
             \n\
             Herrn\n\
             Paul Muster\n\
             Innstraße 2\n\
             DE-94060 Pocking\n\
             Deutschland\n\
             \n\
             Zahl: VerkR96-4471-2026\n\
             Schärding, 14.09.2026\n\
             \n\
             Strafverfügung\n\
             \n\
             Sie haben am 30.08.2026 um 11:47 Uhr in der Gemeinde St. Florian am Inn, B 137 bei\n\
             Strkm 62,300 als Lenker des Kfz DE PA-PM 300 die im Ortsgebiet zulässige Höchstgeschwindigkeit\n\
             von 50 km/h um 18 km/h überschritten.\n\
             Verwaltungsübertretung gemäß § 20 Abs. 2 StVO\n\
             Geldstrafe: 70,00 Euro, Ersatzfreiheitsstrafe 14 Stunden\n\
             \n\
             Zahlungsfrist: 4 Wochen. IBAN AT12 2032 0000 0012 3456 lautend auf BH Schärding",
            &["Schärding|Bezirkshauptmannschaft|BH", "Strafverfügung|Geschwindigkeit|Strafzettel|Bußgeld", "!VerkR96-4471-2026", "!Paul Muster"],
            &["Paul Muster"],
        ),
        (
            "Schweizer Rechnung CHF",
            "Bergbahnen Engelberg-Trübsee-Titlis AG\n\
             Poststrasse 3 · CH-6390 Engelberg · MWST-Nr. CHE-105.938.123 MWST\n\
             \n\
             Rechnung Nr. 2026-50431\n\
             Datum: 06.02.2026\n\
             \n\
             Rechnungsempfänger:\n\
             Familie Muster, Bachgasse 2, D-94032 Passau\n\
             \n\
             Bezeichnung                          Anzahl   Preis CHF   Total CHF\n\
             Skipass 3 Tage Erwachsene            2        219.00      438.00\n\
             Skipass 3 Tage Kind 6-15 J.          1        110.00      110.00\n\
             Skimiete Paket Kind                  3 Tage    28.00       84.00\n\
             Total inkl. 8.1 % MWST                                    632.00\n\
             \n\
             Zahlbar innert 30 Tagen. QR-Rechnung siehe Rückseite.\n\
             Konto / Zahlbar an: CH44 3199 9123 0008 8901 2",
            &["Engelberg|Titlis|Bergbahnen", "Rechnung", "!2026-50431", "!CHE-105.938.123"],
            &["Paul Muster", "Anna Muster"],
        ),
        (
            "Supermarkt Kassenbon EDEKA",
            "EDEKA Center Kaufmann\n\
             Passauer Str. 88  94086 Bad Griesbach\n\
             Tel.: 08532/92740\n\
             \n\
             EUR\n\
             VOLLMILCH 3,8% 1L        1,29 A\n\
             BREZEN 4ST               1,96 A\n\
             TOMATEN RISPE            2,49 A\n\
             KAFFEE CREMA 1KG        14,99 A\n\
             SPUELMITTEL               1,45 B\n\
             PFAND                     0,25 B\n\
             --------------------------------\n\
             SUMME               EUR  22,43\n\
             Geg. Girocard       EUR  22,43\n\
             \n\
             Steuer  %   Netto  Steuer  Brutto\n\
             A=   7,0%   19,85   1,39   21,24\n\
             B=  19,0%    1,47   0,28    1,75\n\
             \n\
             Bon 4471   Kasse 3   21.11.2026 17:48\n\
             Vielen Dank für Ihren Einkauf!",
            &["EDEKA|Edeka", "Kassenbon|Bon|Einkauf|Beleg|Quittung", "!4471"],
            &["Paul Muster"],
        ),
        (
            "Tankquittung Aral OCR Rauschen",
            "ARAL Tankstelle\n\
             Ralf Wirnshofer\n\
             Regensburger Str. 4O\n\
             94315 Straub1ng\n\
             \n\
             BELEG-NR. 0O8812\n\
             2l.10.2026   O7:52\n\
             \n\
             Zapfs. 4  Super E10\n\
             4l,23 l x 1,729 EUR/l\n\
             Betrag            7l,29 EUR\n\
             \n\
             M W S T  19%      ll,38\n\
             Netto             59,9l\n\
             \n\
             KARTENZAHLUNG\n\
             girocard  ****  ****  4471\n\
             Vielen Dank und gute Fahrt\n\
             Steuer-Nr. l62/2l4/45678",
            &["Aral|ARAL", "Tank|Quittung|Beleg|Kraftstoff|Super", "!0O8812"],
            &["Paul Muster"],
        ),
        (
            "Apotheke Quittung",
            "Sonnen-Apotheke\n\
             Apothekerin Dr. Ulrike Fenzl e.K.\n\
             Ludwigsplatz 1 · 94032 Passau\n\
             \n\
             Quittung / Beleg für die Steuererklärung\n\
             \n\
             PZN        Artikel                       Menge  Betrag\n\
             04114918   Ibuprofen AL 400 50 St          1     5,49\n\
             16867124   Bepanthen Wund- u. Heilsalbe    1     7,95\n\
             10203595   Zuzahlung Rezept Amoxicillin    1     5,00\n\
             \n\
             Gesamt EUR                                      18,44\n\
             bar                                             20,00\n\
             zurück                                           1,56\n\
             \n\
             28.03.2026 10:14   Kasse 2   Bon 77812\n\
             Gute Besserung!",
            &["Sonnen-Apotheke|Apotheke", "Quittung|Beleg|Kassenbon", "!04114918", "!77812"],
            &["Anna Muster"],
        ),
        (
            "Weitergeleitete Mail Handwerkertermin",
            "---------- Weitergeleitete Nachricht ----------\n\
             Von: Elektro Weinzierl <info@elektro-weinzierl.de>\n\
             Date: Di., 10. Nov. 2026 um 08:31 Uhr\n\
             Subject: Auftragsbestätigung Wallbox-Installation\n\
             To: <paul.muster@example.de>\n\
             \n\
             \n\
             Grüß Gott Herr Muster,\n\
             \n\
             hiermit bestätigen wir Ihren Auftrag zur Installation einer Wallbox (go-e Charger Gemini\n\
             11 kW) inkl. Zuleitung und Anmeldung beim Netzbetreiber gemäß unserem Angebot A-26-219.\n\
             Montagetermin: Donnerstag, 26.11.2026 ab 8:00 Uhr.\n\
             Pauschalpreis: 1.490,00 EUR inkl. MwSt.\n\
             \n\
             Viele Grüße\n\
             Martin Weinzierl\n\
             Elektro Weinzierl GmbH · Ortsstr. 4 · 94529 Aicha vorm Wald",
            &["Weinzierl|Elektro", "Auftragsbestätigung|Wallbox", "!A-26-219", "!Paul Muster", "!Weitergeleitete"],
            &["Paul Muster"],
        ),
        (
            "Mehrseitige Kfz Versicherung Schaden Seite 2 Footer",
            "Seite 1 von 2\n\
             \n\
             Ihr Schaden vom 03.09.2026\n\
             Schadennummer 26-KH-0884512-7\n\
             \n\
             Sehr geehrte Frau Muster,\n\
             wir haben den Schaden an Ihrem Fahrzeug R-AM 2207 (Parkrempler) geprüft. Nach dem\n\
             Gutachten des Sachverständigen betragen die Reparaturkosten 2.184,40 EUR.\n\
             Wir regulieren den Schaden aus Ihrer Vollkaskoversicherung abzüglich der vereinbarten\n\
             Selbstbeteiligung von 300,00 EUR und überweisen 1.884,40 EUR an die Werkstatt.\n\
             Ihr Schadenfreiheitsrabatt in der Vollkasko wird zum 01.01.2027 von SF 12 auf SF 4\n\
             zurückgestuft.\n\
             \n\
             Seite 2 von 2\n\
             Bitte beachten Sie: Sie können die Rückstufung vermeiden, wenn Sie uns den Betrag\n\
             innerhalb von 6 Monaten erstatten.\n\
             \n\
             Freundliche Grüße\n\
             Ihre Allianz\n\
             Allianz Versicherungs-AG · Königinstraße 28 · 80802 München · Vorstand: Dr. J. Mohr · AG München HRB 75727",
            &["Allianz", "Schaden|Schadenregulierung|Regulierung", "!26-KH-0884512-7", "!Sehr geehrte"],
            &["Anna Muster"],
        ),
        (
            "Betreff vor Adressblock Krankenkasse Beitrag",
            "Beitragsbescheid freiwillige Versicherung ab 01.01.2027\n\
             \n\
             Techniker Krankenkasse · 22291 Hamburg\n\
             \n\
             Paul Muster\n\
             NexoraHost\n\
             Gewerbestr. 4\n\
             94032 Passau\n\
             \n\
             Versichertennummer T551234567     Hamburg, 01.12.2026\n\
             \n\
             Guten Tag Herr Muster,\n\
             Sie sind als hauptberuflich Selbstständiger bei uns freiwillig versichert. Auf Grundlage\n\
             Ihres Einkommensteuerbescheids 2025 setzen wir Ihre Beiträge ab 01.01.2027 wie folgt fest:\n\
             Krankenversicherung    712,44 EUR\n\
             Pflegeversicherung     189,95 EUR\n\
             Gesamt monatlich       902,39 EUR\n\
             \n\
             Ihre Techniker Krankenkasse",
            &["Techniker|TK", "Beitragsbescheid|Beitrag", "2027", "!T551234567", "!NexoraHost", "!Paul Muster"],
            &["NexoraHost", "Paul Muster"],
        ),
        (
            "Zweispaltig zusammengeführt Vodafone Kabel",
            "Vodafone West GmbH  Ihre Rechnung    Kundennummer 118847732   Rechnungsdatum 05.09.2026\n\
             Postfach 10 20 28 44020 Dortmund   Rechnungsnummer 2026091188477 Seite 1/2\n\
             Anna Muster Hofmark 3 84347 Pfarrkirchen       Ihr Ansprechpartner: vodafone.de/hilfe\n\
             \n\
             Rechnung September 2026\n\
             \n\
             GigaZuhause 250 Kabel   01.09. - 30.09.2026     39,99 €\n\
             GigaTV Net               01.09. - 30.09.2026     10,00 €\n\
             Rechnungsbetrag                                  49,99 €\n\
             \n\
             Der Betrag wird am 15.09.2026 von Ihrem Konto DE.. ..4478 abgebucht.",
            &["Vodafone", "Rechnung", "September 2026|09/2026", "!118847732", "!2026091188477", "!Anna Muster"],
            &["Anna Muster"],
        ),
        (
            "Absender nur im Footer Versicherung Hausrat",
            "Herrn Paul Muster\n\
             Waldweg 2\n\
             94469 Deggendorf\n\
             \n\
             12.10.2026\n\
             \n\
             Ihre Hausratversicherung Nr. HR-7718-2290 - Anpassung des Beitrags\n\
             \n\
             Guten Tag Herr Muster,\n\
             aufgrund der Entwicklung des Baupreisindex passen wir Ihren Beitrag zum 01.01.2027 an.\n\
             Neuer Jahresbeitrag: 118,60 EUR (bisher 109,20 EUR).\n\
             Ihre Versicherungssumme erhöht sich auf 78.000 EUR.\n\
             \n\
             Mit freundlichen Grüßen\n\
             \n\
             Versicherungskammer Bayern · Versicherungsanstalt des öffentlichen Rechts · Maximilianstr. 53 · 80530 München\n\
             Vorstand: Dr. Frank Walthes (Vors.) · Sitz München · Registergericht AG München HRA 1234",
            &["Versicherungskammer|VKB", "Hausrat", "Beitrag|Anpassung", "!HR-7718-2290", "!Paul Muster"],
            &["Paul Muster"],
        ),
        (
            "OCR noise Einkommensteuerbescheid",
            "Finanzarnt Passau\n\
             Innstraße 36, 94032 Passau\n\
             \n\
             Herrn und Frau\n\
             Paul u. Anna Muster\n\
             Bachgasse 2\n\
             94O32 Passau\n\
             \n\
             Steuernurnrner 153/2l4/56789   Datum 17.O9.2026\n\
             \n\
             Bescheid für 2025\n\
             über Einkornrnensteuer, Solidaritätszuschlag und Kirchensteuer\n\
             \n\
             Festsetzung              Einkommen-    Solidaritäts-   Kirchen-\n\
                                      steuer        zuschlag        steuer rk\n\
             festgesetzt werden       9.4l2         0,00            612,48\n\
             ab Steuerabzug vom Lohn  10.1O8        0,00            661,20\n\
             verbleibende Beträge     -696          0,00            -48,72\n\
             \n\
             Erstattung insgesarnt: 744,72 EUR\n\
             Der Erstattungsbetrag wird auf das Konto DE.. 4471 überwiesen.",
            &["Finanzamt Passau|Finanzamt|Finanzarnt", "Einkommensteuer|Steuerbescheid|Einkornrnensteuer", "2025", "!153/2l4/56789", "!Paul"],
            &["Paul Muster", "Anna Muster"],
        ),
        (
            "Notiz handschriftlich Zählerstaende",
            "Zählerstände Keller\n\
             notiert 31.12.25\n\
             \n\
             Strom HT   48 712\n\
             Strom NT   12 004\n\
             Gas        8 831,4 m3\n\
             Wasser     1 364\n\
             \n\
             -> an Stadtwerke gemeldet, Foto gemacht\n\
             nächstes Mal Heizöl-Tank auch prüfen (ca. 40 %)\n\
             P.",
            &["Zählerstände|Zählerstand|Notiz", "2025|31.12.25|Dezember 2025"],
            &["Paul Muster"],
        ),
        (
            "Eigene Kündigung Mietvertrag an Vermieter",
            "Lena Muster\n\
             Kumpfmühler Str. 61\n\
             93051 Regensburg\n\
             \n\
             Einschreiben mit Rückschein\n\
             Wohnbau Regensburg eG\n\
             Prüfeninger Str. 20\n\
             93049 Regensburg\n\
             \n\
             Regensburg, 29.11.2026\n\
             \n\
             Kündigung des Mietverhältnisses über die Wohnung Kumpfmühler Str. 61, 2. OG rechts\n\
             \n\
             Sehr geehrte Damen und Herren,\n\
             hiermit kündige ich das oben genannte Mietverhältnis fristgerecht zum 28.02.2027.\n\
             Ich bitte um einen Termin zur Wohnungsübergabe und um Rückzahlung der Kaution.\n\
             \n\
             Mit freundlichen Grüßen\n\
             Lena Muster",
            &["Kündigung", "Wohnbau Regensburg|Wohnbau|Mietverhältnis|Mietvertrag", "!Lena Muster", "!Sehr geehrte"],
            &["Lena Muster"],
        ),
        (
            "Business Angebot an Kunden selbst geschrieben",
            "NexoraHost · Inh. Paul Muster · Gewerbestr. 4 · 94032 Passau\n\
             \n\
             Gaming Clan Donaupower e.V.\n\
             z. Hd. Herrn Tobias Ebner\n\
             Hauptstr. 9\n\
             94474 Vilshofen\n\
             \n\
             Angebot Nr. NH-A-2026-041\n\
             Datum: 30.10.2026\n\
             \n\
             Gameserver-Hosting für Ihren Verein\n\
             \n\
             Pos  Leistung                                 Monatlich\n\
             1    Minecraft-Server 16 GB RAM, NVMe          24,00 €\n\
             2    Teamspeak 3 Server 50 Slots                 5,00 €\n\
             3    Tägliches Backup                            3,00 €\n\
             Summe monatlich                                 32,00 €\n\
             Gemäß § 19 UStG wird keine Umsatzsteuer berechnet.\n\
             \n\
             Das Angebot ist 30 Tage gültig.\n\
             NexoraHost · Sparkasse Passau · IBAN DE11 7405 0000 0099 8877 66",
            &["Angebot", "Donaupower", "!NexoraHost", "!NH-A-2026-041", "!Paul Muster"],
            &["NexoraHost", "Paul Muster"],
        ),
        (
            "Business Ausgangsrechnung eigene",
            "NexoraHost\n\
             Paul Muster · Gewerbestr. 4 · 94032 Passau · info@nexorahost.example\n\
             \n\
             Pixelcraft Studio UG (haftungsbeschränkt)\n\
             Frau Jana Koller\n\
             Lederergasse 7\n\
             94032 Passau\n\
             \n\
             Rechnung NH-R-2026-118\n\
             Rechnungsdatum 01.12.2026\n\
             Leistungszeitraum Dezember 2026\n\
             \n\
             Pos  Beschreibung                       Betrag\n\
             1    VPS Pro 8 vCPU / 32 GB             39,00 €\n\
             2    Managed Backup                      6,00 €\n\
             Rechnungsbetrag                         45,00 €\n\
             Gemäß § 19 UStG wird keine Umsatzsteuer berechnet.\n\
             \n\
             Zahlbar bis 15.12.2026.",
            &["Rechnung", "Pixelcraft", "Dezember 2026|12/2026", "!NH-R-2026-118", "!NexoraHost"],
            &["NexoraHost", "Paul Muster"],
        ),
        (
            "PayPal Kontoauszug Monatsuebersicht",
            "PayPal\n\
             Kontoauszug\n\
             01. Juli 2026 - 31. Juli 2026\n\
             \n\
             Kontoinhaber: Paul Muster  (paul.muster@example.de)\n\
             \n\
             Anfangssaldo EUR 12,40\n\
             \n\
             Datum      Beschreibung                    Betrag\n\
             03.07.26   Zahlung an Steam Games          -19,99\n\
             11.07.26   Zahlung von Lena Muster         +25,00\n\
             19.07.26   Zahlung an eBay Kleinanzeigen   -45,00\n\
             19.07.26   Bankeinzug Sparkasse            +45,00\n\
             \n\
             Endsaldo EUR 17,41\n\
             \n\
             PayPal (Europe) S.à r.l. et Cie, S.C.A., 22-24 Boulevard Royal, L-2449 Luxembourg",
            &["PayPal", "Kontoauszug|Auszug", "Juli 2026|07/2026", "!paul.muster@example.de"],
            &["Paul Muster"],
        ),
    ]
}
