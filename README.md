# NexoraVault

**Dokumente, Verträge und Fristen an einem Ort – auf deinem eigenen Server.**

NexoraVault macht aus Papierstapeln und PDF-Ordnern ein durchsuchbares Archiv und behält dabei im Blick, was wann fällig ist: Kündigungsfristen, Vertragsenden, Garantien, Rechnungen. Kostenlos, quelloffen (AGPL-3.0) und am PC wie am Handy nutzbar.

Ein Projekt von [NexoraHost](https://nexorahost.com).

> **English:** NexoraVault is a self-hosted document archive (like Paperless-ngx) combined with contract and deadline tracking. It OCRs scans and phone photos, calculates notice periods, shows your fixed costs, reminds you by e-mail, and imports everything from Paperless-ngx. Single binary (Rust + React), encrypted storage, PWA for phones. The interface is German for now – English is planned.

---

## Was es kann

**Dokumente**
- Hochladen per Drag & drop, Handy-Kamera („Scannen“) oder „Teilen → NexoraVault“ auf Android
- Texterkennung (OCR) für Scans und Fotos – jedes Dokument wird durchsuchbar
- **PDF/A wie in Paperless:** Jedes PDF und jedes Bild bekommt eine durchsuchbare Archivfassung im Langzeitformat PDF/A, das Original bleibt immer erhalten. Vorhandene Dokumente lassen sich mit einem Klick nachträglich umwandeln (abschaltbar unter *Einstellungen → Texterkennung*)
- **Suchleiste immer oben** (Strg+K): Treffer mit Vorschau schon beim Tippen
- **Passende Titel von selbst:** Aus „Scan 2026-12-01“, „IMG_4711“ oder „Angebot 2026903854“ wird „Vodafone – Rechnung Dezember 2026“ oder „Finanzamt Passau – Einkommensteuerbescheid 2025“. Lernt deinen Stil je Absender mit (wer seine Rechnungen „Handy Rechnung 11/2026“ nennt, bekommt „Handy Rechnung 12/2026“). Selbst vergebene und sprechende Dateinamen bleiben unangetastet, der alte Titel lässt sich am Dokument zurückholen; vorhandene Dokumente bekommen auf Wunsch nachträglich passende Titel, mit Vorschau (abschaltbar unter *Einstellungen → Funktionen*)
- Volltextsuche, die auch **Wortteile** findet („versicherung“ → „Hausratversicherung“), mit „genauer Phrase“, `-ausschließen` und Treffer-Ausschnitten – durchsucht Text, Titel, Notizen, Tags, Absender und Art
- **Automatische Zuordnung wie in Paperless:** Tags, Absender und Dokumentart per Regel (eines der Wörter, alle Wörter, exakt, regulärer Ausdruck, ungefähr) oder **selbstlernend** aus deinen bereits geprüften Dokumenten; Regeln lassen sich direkt an Beispieltext testen
- Posteingang-Tag für alles, was noch geprüft werden muss; Dokumentdatum wird automatisch erkannt
- Dokumentenliste wie in Paperless: Liste oder Kacheln, Spalten wählbar, Sortieren per Klick, Mehrfach-Filter (Tags mit „und/oder/ohne“, Absender, Art, Speicherpfad, Datum, hinzugefügt)
- **Gespeicherte Ansichten** in der Seitenleiste und auf der Übersicht („Offene Rechnungen“, „Steuer 2026“ …)
- **Dokument-Ansicht wie in Paperless:** Reiter für Details, Inhalt, Metadaten, Notizen, Verlauf (wer hat wann was gemacht) und Berechtigungen; Herunterladen (Original oder durchsuchbares PDF), Drucken, Ähnliche Dokumente, **PDF bearbeiten** (Seiten drehen und löschen), **per E-Mail senden**
- **Benutzerdefinierte Felder** je Bereich: Text, Zahl, Geldbetrag, Datum, Ja/Nein, Link, Auswahl
- **Massenbearbeitung:** mehrere Dokumente auswählen und Tags, Absender, Art oder Speicherpfad setzen, neu verarbeiten oder löschen
- **Speicherpfade** (`{correspondent}/{created_year}/{title}`) und ein lesbarer **Ablage-Ordner**: bei unverschlüsselter Speicherung liegen die Dateien zusätzlich sortiert wie im Explorer – ideal für die NAS-Freigabe
- **Handy als Scanner:** Brief fotografieren – das Blatt wird erkannt, gerade gezogen und aufgehellt (Dokument, Farbe, Schwarz-weiß); mehrere Seiten werden ein PDF. Alles passiert auf dem Handy, hochgeladen wird nur das fertige PDF
- **Zu erledigen:** NexoraVault findet in Briefen, was zu tun ist – bezahlen (nicht bei Lastschrift), unterschreiben, Unterlagen einreichen, antworten, Termine – und erkennt Verträge, neue Briefe zu bestehenden Verträgen und Kündigungsbestätigungen. Auf der Übersicht mit einem Klick eintragen, vorher anpassen oder ausblenden
- **Weniger Papier:** Übersicht zeigt, was per Post kam und was digital (mit Verlauf), schlägt Absender vor, die dir regelmäßig Papier schicken, damit du im Kundenportal auf Online-Post umstellst, und sagt je gescanntem Dokument, ob das Papier weg kann oder das Original aufgehoben werden sollte (Urkunden, Zeugnisse, Fahrzeugbrief …). Auch im Wochenüberblick
- **Tags in allen eigenen Bereichen** – einmal anlegen reicht (nur in Bereichen, die du allein nutzt; geteilte Bereiche und Absender bleiben getrennt); Dokumentarten lassen sich unter *Funktionen* ganz abschalten
- **E-Mail-Import mit Regeln:** Postfach per IMAP verbinden (Gmail, GMX, Web.de, T-Online, iCloud, IONOS …); Regeln nach Absender, Empfänger, Betreff, Text und Dateiname; Anhänge und/oder die Mail selbst als PDF übernehmen; Bereich, Absender, Art, Tags festlegen; danach als gelesen markieren, markieren, verschieben oder löschen. Findet auch Verträge in weitergeleiteten E-Mails und ZIP-Anhängen und sagt, was nicht übernommen wurde
- Vorschau direkt im Browser, auch am Handy
- **Verträge unterschreiben (Zusatzmodul):** PDF an Kunden schicken, die es ohne Konto direkt am Handy unterschreiben. Feste Verträge legst du als Vorlage an (Text mit Feldern wie Name oder Preis, oder ein fertiges PDF) und verschickst sie immer wieder. Alles Verschickte ist im Volltext durchsuchbar. Mit Einmalcode per E-Mail, Ablaufprotokoll, Unterschriftenblatt und digitalem Siegel gegen nachträgliche Änderungen. Einschalten unter *Einstellungen → Funktionen*. Es ist eine **einfache elektronische Signatur** (Art. 3 Nr. 10 eIDAS-VO): geeignet für Verträge ohne vorgeschriebene Form, nicht dort, wo das Gesetz Schriftform oder eine qualifizierte Signatur verlangt
- **Teilen-Links:** einzelne Dokumente ohne Konto weitergeben (Steuerberater, Vermieter, Versicherung) – mit Ablaufdatum (1–90 Tage), optionalem Passwort und Zähler, wie oft geöffnet und heruntergeladen wurde. NexoraVault zeigt den Link fürs Internet und fürs Heimnetz und prüft, ob die Adressen erreichbar sind. Jederzeit beendbar
- **Papierkorb:** Gelöschtes bleibt 30 Tage und lässt sich mit einem Klick zurückholen

**Verträge & Kosten**
- Laufzeit, Verlängerung und Kündigungsfrist eintragen – NexoraVault rechnet aus, **bis wann du kündigen musst**
- Fixkosten pro Monat und Jahr, aufgeteilt nach Kategorie
- **Versicherungen erkannt:** Beitragsrechnung oder Versicherungsschein wird als Versicherung vorgeschlagen – verlängert sich jährlich zur Hauptfälligkeit, Kündigung 3 Monate vorher (gesetzliche Krankenkassen: unbefristet, 2 Monate). Eigener Filter „Versicherungen | Andere Verträge“
- **Kündigungsschreiben** auf Knopfdruck, fertig zum Drucken oder Mailen
- **Verträge legen sich selbst an:** Ist ein Dokument eindeutig ein Vertrag (Vertrag, Versicherungsschein, Vertragsbestätigung), wird er mit allen Angaben aus dem Brief angelegt – samt Anschrift des Anbieters fürs Kündigungsschreiben. Abschaltbar
- **Briefe landen beim richtigen Vertrag:** Rechnungen und Schreiben mit Vertrags- oder Kundennummer werden automatisch beim Vertrag abgelegt. Steht ein neuer Beitrag drin (Preisanpassung, Beitragsrechnung), wird der Vertrag angepasst und die Übersicht sagt Bescheid
- Vertrag, AGB und Rechnungen mit dem Vertrag verknüpfen

**Fristen & Erinnerungen**
- Eigene Fristen: Garantie, TÜV, Ausweis, Rechnungen, Steuer …
- **Ablaufdaten erkannt:** Personalausweis, Reisepass und TÜV-Bericht werden erkannt – NexoraVault schlägt rechtzeitig eine Erinnerung vor (Ausweis 3 Monate, Pass 4 Monate, TÜV 1 Monat vorher)
- Erinnerung per E-Mail an kommende Fristen

**Für Familie und Team**
- Bereiche wie „Privat“, „Familie“ oder „Firma“ – jeder sieht nur, wozu er eingeladen ist. Ein privater Bereich ist nur für dich, ein geteilter Bereich ist der gemeinsame Ordner für alle, die du einlädst
- Rollen: Besitzer, Bearbeiten, Nur ansehen
- Protokoll, wer wann welches Dokument geöffnet hat

**Umzug aus Paperless-ngx**
- Adresse und API-Token eingeben – Dokumente, erkannter Text, Tags (mit Farben), Absender, Dokumentarten, **Zuordnungsregeln**, Posteingang und Notizen werden übernommen
- Wiederholbar: schon übernommene Dokumente werden übersprungen, Paperless wird nicht verändert
- Keine Verbindung? Die Verbindung baut der Rechner mit NexoraVault auf, nicht dein Browser. Läuft NexoraVault in Docker auf einem NAS, muss die NAS-Firewall das Docker-Netz (meist 172.16.0.0/12) zu Paperless durchlassen. Test: `docker exec nexoravault bash -c 'exec 3<>/dev/tcp/<paperless-ip>/8000' && echo erreichbar`

**Sicherheit & Datenschutz**
- **Du entscheidest:** standardmäßig alles verschlüsselt – Dateien (XChaCha20-Poly1305) und die komplette Datenbank mit erkanntem Text, Suchindex, Notizen und Verträgen (SQLCipher, AES-256), Schlüssel getrennt von den Daten. Auf Wunsch unverschlüsselt wie Paperless. Jederzeit umstellbar.
- **Denkt mit – ohne KI, ohne Cloud** (jede Funktion einzeln abschaltbar unter *Einstellungen → Funktionen*):
  - erkennt Betrag, Fälligkeit, IBAN, Rechnungs-, Kunden- und Vertragsnummer, Laufzeit und Kündigungsfrist – Frist oder Vertrag per Klick
  - meldet fehlende Dokumente („Die Abschlagsrechnung für Oktober fehlt“) und Preiserhöhungen („Abschlag um 15 % gestiegen“)
  - erkennt doppelt eingescannte Briefe
  - Steuer-Export: alle Belege eines Jahres als ZIP mit Summen je Absender
  - Wochenüberblick per E-Mail, Kündigungsschreiben als fertiges PDF
- **Sparsam:** eine einzige Programmdatei, rund 25 MB Arbeitsspeicher im Leerlauf, kein Redis, kein Postgres, kein Python. Verarbeitung im Hintergrund mit niedriger Priorität; Sparmodus für NAS und Raspberry Pi (stellt sich automatisch ein), Texterkennung auf Wunsch nur nachts. PDFs mit Text brauchen gar keine Texterkennung.
- **Kein Einsperren:** Export aller Dokumente als ganz normaler Ordner (ZIP) – sortiert nach Bereich und Absender, mit Excel-Tabellen und allen Angaben. Funktioniert auch ohne NexoraVault.
- Notfall-Schlüssel zum Herunterladen oder Ausdrucken (QR-Code), mit Erinnerung, bis er gesichert ist
- Gehärtet: Einrichtungscode für das erste Konto, Login-Bremse je IP und je Konto, Schutz vor Zugriffen ins interne Netz beim Import, strenge systemd-Sandbox
- Keine Telemetrie, keine Cloud-KI – nur die Update-Prüfung fragt GitHub nach der neuesten Version (überträgt nichts, abschaltbar)
- Widerrufbare Sitzungen, Schutz gegen Passwort-Raten und CSRF, gehärteter Systemdienst

## Installation

Du brauchst einen Server mit Debian 12+ oder Ubuntu 22.04+ (amd64 oder arm64, auch Raspberry Pi) und eine Domain, die auf den Server zeigt.

```bash
curl -fsSL https://github.com/nexorahost/nexoravault/releases/latest/download/install.sh | sudo bash -s -- --domain vault.example.com
```

Der Installer richtet NexoraVault, die Texterkennung und HTTPS (Caddy + Let's Encrypt) ein. Danach die Adresse öffnen und das erste Konto anlegen – es wird Administrator.

**Domain später hinzufügen oder ändern:** Die Frage nach der Domain bei der Installation einfach leer lassen und später nachholen (ab 0.4.1):

```bash
sudo nexoravault-domain vault.example.com
```

Das richtet HTTPS ein und trägt die neue Adresse für Links in E-Mails, Verträgen und der App ein. Dokumente und Konten bleiben unverändert; eine vorher eingerichtete Domain wird ersetzt. Mit eigenem Reverse-Proxy `--no-caddy` anhängen.

**Update:** in der Weboberfläche unter *Einstellungen → Über → Update* per Knopfdruck (NexoraVault sieht zweimal am Tag auf GitHub nach einer neuen Version, abschaltbar unter *Funktionen*). Oder denselben Befehl erneut ausführen. Daten und Einstellungen bleiben erhalten.

### Mit Docker

```bash
docker run -d --name nexoravault -p 8090:8090 \
  -v nexoravault-data:/data -v nexoravault-key:/key \
  ghcr.io/nexorahost/nexoravault:latest
```

Eigene Ordner statt Docker-Volumes (`-v /pfad/data:/data`)? Der Container läuft als Nutzer 10001 – die Ordner vorher einmal übergeben: `sudo chown 10001:10001 /pfad/data /pfad/key`. Die [`docker-compose.yml`](docker-compose.yml) erledigt das selbst. Fehlen die Rechte, sagt NexoraVault beim Start genau, was zu tun ist (`docker logs nexoravault`).

Update: per Knopfdruck in der Weboberfläche (Einstellungen → Über & Update). Das erledigt der Dienst `updater` aus der [`docker-compose.yml`](docker-compose.yml) (Watchtower, nur für NexoraVault und nur auf Klick); den geheimen Token legt NexoraVault selbst an. Ohne ihn: `docker compose pull && docker compose up -d`.

Oder mit [`docker-compose.yml`](docker-compose.yml). Für den Zugriff aus dem Internet einen Reverse-Proxy mit HTTPS davorsetzen und `NV_PUBLIC_URL` setzen.

## Handy-App (Android)

[**NexoraVault bei Google Play**](https://play.google.com/store/apps/details?id=com.nexorahost.nexoravault) (ab Android 10, erscheint in Kürze). Beim ersten Start sucht die App den Server selbst im WLAN; alternativ den QR-Code unter *Einstellungen → Über & Update* mit der Handy-Kamera scannen oder die Adresse eintragen (z. B. `192.168.1.10:8090`). Ändert sich die IP-Adresse, findet die App den Server wieder; mit `NV_PUBLIC_URL` (HTTPS) wechselt sie unterwegs von selbst auf die Internet-Adresse.

Die App zeigt die gewohnte Oberfläche und ergänzt: **eigener Dokumenten-Scanner** (Livebild mit erkanntem Blatt, löst von selbst aus, sobald das Blatt ruhig liegt, beliebig viele Seiten; ohne Google-Dienste), „Teilen → In NexoraVault ablegen“ aus jeder App (PDFs, Fotos, Office-Dateien) und Downloads in den Ordner *Download/NexoraVault*. Auf Wunsch trägt sie **Fristen und Kündigungsfristen in den Handy-Kalender** ein (*Einstellungen → Fristen im Handy-Kalender*): eigener, nur lokaler Kalender „NexoraVault – Fristen“, filterbar nach Art und Bereich, mit Erinnerung; Ausschalten entfernt ihn wieder. Läuft der Server nur im Heimnetz, klappt die Verbindung nur im selben WLAN oder über VPN. Updates kommen über den Play Store.

## Scanner im Netzwerk

Einen Netzwerkordner für Scanner gibt es bewusst nicht (bis 0.2.5 gab es den Scanner-Ordner; er wurde aus Sicherheitsgründen entfernt). Stattdessen: im Scanner **„Scan an E-Mail“** einrichten und das Postfach unter *Einstellungen → E-Mail-Import* verbinden – oder mit dem Handy scannen.

Wer früher `--scanner-share` benutzt hat: Das Installationsskript entfernt die Samba-Freigabe beim nächsten Update automatisch. Übrige Dateien in `/var/lib/nexoravault/scanner` (Docker: `./data/scanner`) werden nicht mehr abgeholt und können gelöscht werden.

## Verschlüsselung

Bei der Installation fragt der Installer, wie gespeichert werden soll – **verschlüsselt (empfohlen)** oder unverschlüsselt. Ohne Rückfrage: `--encrypt` bzw. `--no-encrypt`; Docker: `NV_ENCRYPTION=true|false` (gilt beim ersten Start).

Nachträglich umstellen (dauert je nach Datenmenge einige Minuten):

```bash
systemctl stop nexoravault
sudo -u nexoravault nexoravault encryption on     # oder: off
systemctl start nexoravault
```

Mit Docker: `docker compose stop`, dann `docker compose run --rm nexoravault encryption on` (oder `off`), dann `docker compose up -d`. **Nach `off` unbedingt auch `NV_ENCRYPTION: "false"` in der `docker-compose.yml` eintragen, am besten vor dem Update auf 0.4.1.** Sonst startet NexoraVault danach womöglich nicht mehr: Eine unverschlüsselte Datenbank könnte untergeschoben sein. Startet es schon nicht mehr, hilft derselbe Eintrag und `docker compose up -d`; die Daten sind unversehrt.

Stand anzeigen: `sudo -u nexoravault nexoravault encryption status`. Wird die Umstellung unterbrochen, startet NexoraVault erst wieder, wenn man den Befehl erneut ausführt – es entsteht nie ein halber Zustand.

**Was beim Umstellen auf „verschlüsselt“ mit den alten Klartext-Daten passiert:** Die alten Dateien und die alte Datenbank werden an Ort und Stelle mit Nullen überschrieben, bevor sie ersetzt werden. Danach wird einmal der gesamte freie Platz des Laufwerks überschrieben – dort liegen sonst noch Reste, die das Dateisystem im unverschlüsselten Betrieb freigegeben hat. Das Laufwerk ist dabei kurz voll; überspringen mit `--no-wipe`. Den für root reservierten Platz (ext4: meist 5 %) erreicht nur root: `sudo nexoravault wipe-free-space`.

Ehrliche Grenzen:

- **Ältere Sicherungen, Snapshots (VM, LVM, btrfs/ZFS) und Exporte** enthalten die Daten weiterhin unverschlüsselt – diese selbst löschen.
- **SSDs** verteilen Schreibvorgänge intern; alte Kopien können im Speicherchip verbleiben, bis die SSD sie aufräumt (`fstrim` hilft). **Copy-on-Write-Dateisysteme** (btrfs, ZFS) überschreiben nie an Ort und Stelle.
- Wirklich vollständig ist nur: **von Anfang an verschlüsselt** – oder zusätzlich Festplattenverschlüsselung (LUKS).

**Notfall-Schlüssel:** Unter *Einstellungen → Sicherheit* kann der Administrator den Schlüssel nach Passwort-Eingabe anzeigen, als Datei speichern oder ausdrucken.

## Export

*Einstellungen → Import & Export → ZIP herunterladen* – für alle oder einen Bereich:

```
NexoraVault-Export-2026-12-03/
  Privat/Stadtwerke München/2026-11-05 Stromrechnung.pdf
  Privat/Stadtwerke München/Originale/2026-11-05 Stromrechnung.jpg
  dokumente.csv   vertraege.csv   fristen.csv   nexoravault.json   LIESMICH.txt
```

Das Änderungsdatum jeder Datei ist das Dokumentdatum. Der Export ist unverschlüsselt – sicher aufbewahren.

## Sicherung

Sichere zwei Dinge, am besten an verschiedenen Orten:

| Was | Wo (Installer) | Wo (Docker) |
|---|---|---|
| Daten (Datenbank + verschlüsselte Dateien) | `/var/lib/nexoravault` | Volume `/data` |
| Schlüssel | `/etc/nexoravault/key` | Volume `/key` |

**Ohne den Schlüssel sind die Dokumente nicht lesbar.** Umgekehrt nützt eine gestohlene Datensicherung ohne Schlüssel niemandem etwas – weder die Dateien noch die Datenbank enthalten lesbaren Text. Schlüssel und Daten deshalb **getrennt** sichern.

Was die Verschlüsselung nicht leisten kann: Wer den laufenden Server selbst übernimmt (root), kommt auch an den Schlüssel. Dagegen helfen Updates, ein gut abgesicherter Server und die Sandbox, in der NexoraVault läuft.

## Einstellungen

In `/etc/nexoravault/nexoravault.env` (Docker: Umgebungsvariablen):

| Variable | Standard | Bedeutung |
|---|---|---|
| `NV_PUBLIC_URL` | `http://127.0.0.1:8090` | Adresse für Links in E-Mails und für Teilen-Links aus dem Internet |
| `NV_LISTEN` | `127.0.0.1:8090` | Adresse und Port des Dienstes |
| `NV_DATA_DIR` | `/var/lib/nexoravault` | Datenverzeichnis |
| `NV_KEY_FILE` | `/etc/nexoravault/key` | Schlüsseldatei (legt der Installer bzw. der erste Start an) |
| `NV_MAX_UPLOAD_MB` | `100` | Maximale Dateigröße |
| `NV_OCR_LANGUAGES` | `deu+eng` | Sprachen der Texterkennung |
| `NV_TRUST_PROXY` | automatisch | Von wem die Client-IP aus `X-Forwarded-For`/`X-Real-IP` übernommen wird: Adressen oder Netze mit Komma (`172.18.0.0/16`), `true` = jeder, `false` = nie. Läuft der Proxy auf einem anderen Server, dessen Adresse hier eintragen. Automatisch: Proxy auf demselben Server; in Docker mit `https://`-Adresse auch aus privaten Netzen |
| `NV_PROXY_SECRET` | – | Nur wer dieses Geheimnis als Kopfzeile `X-NV-Proxy` mitschickt, gilt als Proxy (sinnvoll, wenn auf dem Server auch fremde Programme oder Nutzer laufen). `nexoravault-domain` richtet es mit Caddy selbst ein. Grenze: Caddys Verwaltungs-Schnittstelle (`localhost:2019`) ist ab Werk für jedes Programm auf dem Server offen – wer dort eigene Programme starten kann, kann das Geheimnis auslesen |
| `NV_ENCRYPTION` | `true` | Speicherart bei der Einrichtung; danach gilt `nexoravault encryption on/off`. Eine unverschlüsselte Datenbank unbekannter Herkunft startet nur mit `false` |
| `NV_ABLAGE_DIR` | `<Datenverzeichnis>/ablage` | Lesbarer Ablage-Ordner (nur bei unverschlüsselter Speicherung; pro Bereich einschalten) |
| `NV_WATCHTOWER_URL` | – | Docker: Update-Knopf über den Dienst `updater` (siehe docker-compose.yml). Token automatisch in `data/update-token`, oder selbst per `NV_WATCHTOWER_TOKEN` |
| `TZ` | Docker: `Europe/Berlin` | Zeitzone für Uhrzeiten, Fristen und den Nachtmodus (nativ gilt die des Systems) |
| `NV_MAIL_CA_FILE` | – | Zusätzliche CA (PEM) für eigene Mailserver mit selbst signiertem Zertifikat |

E-Mail-Versand für Erinnerungen richtest du in der Oberfläche ein: *Einstellungen → E-Mail-Versand*, Postfächer für den Import unter *Einstellungen → E-Mail-Import*. Bei Gmail, GMX, iCloud & Co. brauchst du dafür ein **App-Passwort**.

**Ablage-Ordner:** Bereich öffnen (*Einstellungen → Bereiche*) und „Ablage-Ordner“ einschalten. Die Dateien liegen dann unter `ablage/<Bereich>/…` im Datenverzeichnis (Docker: `/data/ablage`) als Hardlinks – sie belegen keinen zusätzlichen Platz. NexoraVault hält den Ordner aktuell; dort nichts selbst ablegen, Änderungen gehören in die Oberfläche. Heißen Bereiche verschiedener Benutzer gleich, bekommt der Ordner des neueren eine kurze Kennung, z. B. `Privat (3f9a2c)`. Die Datei `.nexoravault-ablage` bitte liegen lassen: Daran erkennt NexoraVault, dass ein externes Laufwerk eingehängt ist.

Passwort vergessen? Auf dem Server: `sudo -u nexoravault nexoravault reset-password <benutzername>` (Docker: `docker exec nexoravault nexoravault reset-password <benutzername>`)

Handy mit der Authenticator-App verloren und keine Notfallcodes? `sudo -u nexoravault nexoravault reset-2fa <benutzername>` (Docker: `docker exec nexoravault nexoravault reset-2fa <benutzername>`)

## Auf einem öffentlichen Server betreiben

1. **Nur über HTTPS:** Der Installer mit `--domain` richtet das ein. Bei Docker einen Reverse-Proxy davorsetzen und `NV_PUBLIC_URL=https://…` eintragen. Port 8090 darf von außen nicht erreichbar sein. Ein eigener Proxy muss die Client-IP melden, sonst zählen alle Besucher als eine Adresse und bremsen sich bei falschen Passwörtern gegenseitig aus. Caddy und Traefik tun das von selbst, bei nginx beide Zeilen eintragen: `proxy_set_header X-Forwarded-For $remote_addr;` und `proxy_set_header X-Real-IP $remote_addr;`. Fehlt eine, reicht nginx dort durch, was der Besucher erfunden hat.
2. **Zwei-Faktor-Anmeldung** für jedes Konto einschalten: *Einstellungen → Mein Konto*. Unter *Nutzer* sieht der Administrator, wer sie noch nicht hat.
3. **Notfall-Schlüssel** außerhalb des Servers aufbewahren: *Einstellungen → Sicherheit*.
4. **Sicherungen** täglich, verschlüsselt und auf einem anderen Server. Das Wiederherstellen einmal ausprobieren.
5. **Updates zeitnah einspielen** – NexoraVault und das Betriebssystem.
6. Docker: Der Dienst `updater` hat über den Docker-Socket volle Rechte auf dem Server. Wer das nicht möchte, löscht ihn und aktualisiert per Befehl.

Fehlgeschlagene Anmeldungen stehen mit IP-Adresse im Protokoll (`Anmeldung fehlgeschlagen von …`), z. B. für fail2ban. Das Muster muss am Zeilenanfang beginnen, sonst könnte jemand die Meldung über einen Dokumenttitel nachahmen und fremde Adressen sperren lassen:

```ini
failregex = ^\s*(?:\S+\s+nexoravault\[\d+\]:\s+)?(?:\S+Z)?\s*WARN nexoravault::auth: Anmeldung fehlgeschlagen von <HOST>:
```

## Datenschutz (DSGVO)

NexoraVault ist Software, die du selbst betreibst – NexoraHost sieht und verarbeitet keine deiner Daten. Für die rein private Nutzung gilt die DSGVO nicht. Nutzt eine Firma NexoraVault, ist sie selbst Verantwortliche; NexoraVault unterstützt sie dabei mit Rechten pro Bereich, verschlüsselter Speicherung, Zugriffsprotokoll und Löschung.

Die Fristberechnung ist eine Hilfe ohne Gewähr – maßgeblich ist immer der Vertrag.

## Entwickeln

```bash
cd web && pnpm install && pnpm build && cd ..   # Oberfläche (wird in die Binärdatei eingebettet)
cargo run                                        # http://127.0.0.1:8090
cd web && pnpm dev                               # Oberfläche mit Live-Reload (Proxy auf :8090)
cargo test
```

Android-App (`android/`, Kotlin, ohne Abhängigkeiten außer AndroidX Core): `gradle -p android assembleDebug` mit JDK 17 und Android-SDK 36. Der Release-Workflow baut das App-Bundle für Google Play (`.aab`, Artefakt `play-bundle` am Workflow-Lauf), signiert mit dem Upload-Schlüssel aus den Secrets `ANDROID_KEYSTORE` (PKCS#12, Base64) und `ANDROID_KEYSTORE_PASSWORD`. Store-Texte und Grafiken liegen in `android/store/`.

Aufbau: Rust (axum, SQLite mit FTS5) und React (Vite, Tailwind). Texterkennung über [OCRmyPDF](https://github.com/ocrmypdf/OCRmyPDF)/Tesseract, Vorschaubilder über Poppler, PDF-Anzeige mit pdf.js.

Beiträge sind willkommen – siehe [CONTRIBUTING.md](CONTRIBUTING.md). Sicherheitslücken bitte vertraulich melden: [SECURITY.md](SECURITY.md).

## Lizenz

[AGPL-3.0](LICENSE). Frei nutzbar, veränderbar und weitergebbar. Wer eine veränderte Version für andere betreibt, muss deren Quellcode ebenfalls unter der AGPL veröffentlichen.
