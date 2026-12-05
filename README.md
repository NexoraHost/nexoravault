# NexoraVault

**Dokumente, Verträge und Fristen an einem Ort – auf deinem eigenen Server.**

NexoraVault macht aus Papierstapeln und PDF-Ordnern ein durchsuchbares Archiv und behält dabei im Blick, was wann fällig ist: Kündigungsfristen, Vertragsenden, Garantien, Rechnungen. Kostenlos, quelloffen (AGPL-3.0) und am PC wie am Handy nutzbar.

Ein Projekt von [NexoraHost](https://nexorahost.com).

> **English:** NexoraVault is a self-hosted document archive (like Paperless-ngx) combined with contract and deadline tracking. It OCRs scans and phone photos, calculates notice periods, shows your fixed costs, reminds you by e-mail and calendar feed, and imports everything from Paperless-ngx. Single binary (Rust + React), encrypted storage, PWA for phones. The interface is German for now – English is planned.

---

## Was es kann

**Dokumente**
- Hochladen per Drag & drop, Handy-Kamera („Scannen“) oder „Teilen → NexoraVault“ auf Android
- Texterkennung (OCR) für Scans und Fotos – jedes Dokument wird durchsuchbar, auf Wunsch als durchsuchbares PDF
- **Suchleiste immer oben** (Strg+K): Treffer mit Vorschau schon beim Tippen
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
- **Scanner-Ordner:** Scanner speichert in einen Netzwerkordner, NexoraVault holt die Dateien ab – jede Person mit eigenem Unterordner und eigenem Ziel-Bereich; in den Einstellungen ein- und ausschaltbar
- **E-Mail-Import mit Regeln:** Postfach per IMAP verbinden (Gmail, GMX, Web.de, T-Online, iCloud, IONOS …); Regeln nach Absender, Empfänger, Betreff, Text und Dateiname; Anhänge und/oder die Mail selbst als PDF übernehmen; Bereich, Absender, Art, Tags festlegen; danach als gelesen markieren, markieren, verschieben oder löschen
- Vorschau direkt im Browser, auch am Handy

**Verträge & Kosten**
- Laufzeit, Verlängerung und Kündigungsfrist eintragen – NexoraVault rechnet aus, **bis wann du kündigen musst**
- Fixkosten pro Monat und Jahr, aufgeteilt nach Kategorie
- **Kündigungsschreiben** auf Knopfdruck, fertig zum Drucken oder Mailen
- Vertrag, AGB und Rechnungen mit dem Vertrag verknüpfen

**Fristen & Erinnerungen**
- Eigene Fristen: Garantie, TÜV, Ausweis, Rechnungen, Steuer …
- Erinnerung per E-Mail und als **Kalender-Abo** (Handy, Google, Outlook, Apple) – kommende Fristen erscheinen automatisch, je Frist abschaltbar; einzelne Fristen auch als .ics-Datei
- Die Einstellungen zeigen, ob der Kalender verbunden ist und wann ihn welche App zuletzt abgerufen hat

**Für Familie und Team**
- Bereiche wie „Privat“, „Familie“ oder „Firma“ – jeder sieht nur, wozu er eingeladen ist. Ein privater Bereich ist nur für dich, ein geteilter Bereich ist der gemeinsame Ordner für alle, die du einlädst
- Rollen: Besitzer, Bearbeiten, Nur ansehen
- Protokoll, wer wann welches Dokument geöffnet hat

**Umzug aus Paperless-ngx**
- Adresse und API-Token eingeben – Dokumente, erkannter Text, Tags (mit Farben), Absender, Dokumentarten, **Zuordnungsregeln**, Posteingang und Notizen werden übernommen
- Wiederholbar: schon übernommene Dokumente werden übersprungen, Paperless wird nicht verändert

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

**Update:** in der Weboberfläche unter *Einstellungen → Über → Update* per Knopfdruck (NexoraVault sieht zweimal am Tag auf GitHub nach einer neuen Version, abschaltbar unter *Funktionen*). Oder denselben Befehl erneut ausführen. Daten und Einstellungen bleiben erhalten.

### Mit Docker

```bash
docker run -d --name nexoravault -p 8090:8090 \
  -v nexoravault-data:/data -v nexoravault-key:/key \
  ghcr.io/nexorahost/nexoravault:latest
```

Update: per Knopfdruck in der Weboberfläche (Einstellungen → Über & Update). Das erledigt der Dienst `updater` aus der [`docker-compose.yml`](docker-compose.yml) (Watchtower, nur für NexoraVault und nur auf Klick); den geheimen Token legt NexoraVault selbst an. Ohne ihn: `docker compose pull && docker compose up -d`.

Oder mit [`docker-compose.yml`](docker-compose.yml). Für den Zugriff aus dem Internet einen Reverse-Proxy mit HTTPS davorsetzen und `NV_PUBLIC_URL` setzen.

## Scanner-Ordner

Einschalten unter *Einstellungen → Funktionen*, dann wählt jede Person unter *Einstellungen → Scanner-Ordner* ihren Bereich. Jede Person bekommt einen eigenen Unterordner (`scanner/<Benutzername>`); Dateien direkt im Hauptordner gehören der Person, die das als Administrator für sich eingestellt hat. Abgeholt wird, sobald eine Datei fertig geschrieben ist; danach ist sie aus dem Ordner weg. Was nicht übernommen werden kann, landet in `fehler/` mit einer Erklärung.

**Als Windows-Netzwerkordner freigeben (Server im Heimnetz):**

```bash
curl -fsSL https://github.com/nexorahost/nexoravault/releases/latest/download/install.sh | sudo bash -s -- --scanner-share
```

Richtet Samba ein (nur aus privaten Netzen erreichbar), zeigt Benutzer und Passwort und speichert beides in `/etc/nexoravault/scanner-share.txt`. Im Scanner als Ziel: `\\<Server>\scanner\<Unterordner>`. Entfernen: `--scanner-share-off`.

**Docker:** Der Ordner liegt unter `./data/scanner`. Freigeben z. B. über die Freigabe des NAS/Hosts; Dateien müssen für den Benutzer mit der ID 10001 les- und löschbar sein.

**Server im Internet:** Netzwerkordner gehören nicht ins Internet – dort lieber „Scan an E-Mail“ und den E-Mail-Import nutzen.

## Verschlüsselung

Bei der Installation fragt der Installer, wie gespeichert werden soll – **verschlüsselt (empfohlen)** oder unverschlüsselt. Ohne Rückfrage: `--encrypt` bzw. `--no-encrypt`; Docker: `NV_ENCRYPTION=true|false` (gilt beim ersten Start).

Nachträglich umstellen (dauert je nach Datenmenge einige Minuten):

```bash
systemctl stop nexoravault
sudo -u nexoravault nexoravault encryption on     # oder: off
systemctl start nexoravault
```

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
| `NV_PUBLIC_URL` | `http://127.0.0.1:8090` | Adresse für Links in E-Mails und im Kalender |
| `NV_LISTEN` | `127.0.0.1:8090` | Adresse und Port des Dienstes |
| `NV_DATA_DIR` | `/var/lib/nexoravault` | Datenverzeichnis |
| `NV_KEY_FILE` | `/etc/nexoravault/key` | Schlüsseldatei (legt der Installer bzw. der erste Start an) |
| `NV_MAX_UPLOAD_MB` | `100` | Maximale Dateigröße |
| `NV_OCR_LANGUAGES` | `deu+eng` | Sprachen der Texterkennung |
| `NV_TRUST_PROXY` | automatisch | Client-IP aus `X-Real-IP`/`X-Forwarded-For` übernehmen (automatisch: nur von Proxys auf demselben Server) |
| `NV_ENCRYPTION` | `true` | Speicherart bei der Einrichtung; danach gilt `nexoravault encryption on/off` |
| `NV_ABLAGE_DIR` | `<Datenverzeichnis>/ablage` | Lesbarer Ablage-Ordner (nur bei unverschlüsselter Speicherung; pro Bereich einschalten) |
| `NV_WATCHTOWER_URL` | – | Docker: Update-Knopf über den Dienst `updater` (siehe docker-compose.yml). Token automatisch in `data/update-token`, oder selbst per `NV_WATCHTOWER_TOKEN` |
| `TZ` | Docker: `Europe/Berlin` | Zeitzone für Uhrzeiten, Fristen und den Nachtmodus (nativ gilt die des Systems) |
| `NV_SCANNER_DIR` | `<Datenverzeichnis>/scanner` | Scanner-Ordner (Docker: `./data/scanner`) |
| `NV_MAIL_CA_FILE` | – | Zusätzliche CA (PEM) für eigene Mailserver mit selbst signiertem Zertifikat |

E-Mail-Versand für Erinnerungen richtest du in der Oberfläche ein: *Einstellungen → E-Mail-Versand*, Postfächer für den Import unter *Einstellungen → E-Mail-Import*. Bei Gmail, GMX, iCloud & Co. brauchst du dafür ein **App-Passwort**.

**Ablage-Ordner:** Bereich öffnen (*Einstellungen → Bereiche*) und „Ablage-Ordner“ einschalten. Die Dateien liegen dann unter `ablage/<Bereich>/…` im Datenverzeichnis (Docker: `/data/ablage`) als Hardlinks – sie belegen keinen zusätzlichen Platz. NexoraVault hält den Ordner aktuell; dort nichts selbst ablegen, Änderungen gehören in die Oberfläche.

Passwort vergessen? Auf dem Server: `sudo -u nexoravault nexoravault reset-password <benutzername>` (Docker: `docker exec nexoravault nexoravault reset-password <benutzername>`)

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

Aufbau: Rust (axum, SQLite mit FTS5) und React (Vite, Tailwind). Texterkennung über [OCRmyPDF](https://github.com/ocrmypdf/OCRmyPDF)/Tesseract, Vorschaubilder über Poppler, PDF-Anzeige mit pdf.js.

Beiträge sind willkommen – siehe [CONTRIBUTING.md](CONTRIBUTING.md). Sicherheitslücken bitte vertraulich melden: [SECURITY.md](SECURITY.md).

## Lizenz

[AGPL-3.0](LICENSE). Frei nutzbar, veränderbar und weitergebbar. Wer eine veränderte Version für andere betreibt, muss deren Quellcode ebenfalls unter der AGPL veröffentlichen.
