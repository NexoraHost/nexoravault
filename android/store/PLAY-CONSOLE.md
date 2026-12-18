# NexoraVault in Google Play veröffentlichen

Paketname: `com.nexorahost.nexoravault` · Ziel-API 36 (Android 16) · ab Android 10 (API 29)

## 1. Entwicklerkonto
- play.google.com/console → Konto anlegen (25 $ einmalig, Ausweis-/Firmenprüfung).
- **Organisationskonto (NexoraHost)** wählen: braucht eine D-U-N-S-Nummer (kostenlos über die Play Console beantragbar), dafür **entfällt der Pflichttest** mit 12 Testern über 14 Tage, den private Konten vor der Veröffentlichung machen müssen.

## 2. App anlegen
- Name „NexoraVault“, Standardsprache Deutsch, App (nicht Spiel), kostenlos.

## 3. App-Bundle hochladen
- Datei: `nexoravault-<version>.aab` – liegt nach jedem Release als Artefakt **play-bundle** am GitHub-Workflow-Lauf „Release“ (90 Tage).
- **Play App Signing**: „Google generiert den Signaturschlüssel“ übernehmen. Unser Schlüssel (`ANDROID_KEYSTORE`) ist dann nur der **Upload-Schlüssel**. Fingerabdruck SHA-256 des Upload-Zertifikats:
  `B8:B9:B4:1D:B5:B8:04:1E:F2:28:B1:58:9F:F2:D4:B9:2E:0B:24:65:89:5D:22:47:C3:58:92:9B:4C:C5:37:37`
- Folge: Die früher über GitHub verteilte APK (v0.3.6) lässt sich nicht per Play-Update ersetzen – einmal deinstallieren und aus dem Play Store installieren.

## 4. Store-Eintrag (Hauptinformationen)
- Texte: `de-DE/` und `en-US/` in diesem Ordner (Titel, Kurz- und Langbeschreibung).
- App-Symbol: `graphics/icon-512.png` · Vorstellungsgrafik: `graphics/feature-graphic-1024x500.png`
- Screenshots (mind. 2, besser 4–8, Hochformat): am Handy in der App aufnehmen – Übersicht, Dokument mit PDF-Vorschau, **Scanner mit erkanntem Blatt**, Verträge/Fristen.
- Kategorie: Produktivität · Kontakt-E-Mail und Website eintragen.

## 5. App-Inhalte (Richtlinien)
- **Datenschutzerklärung:** https://github.com/NexoraHost/nexoravault/blob/main/PRIVACY.md
- **App-Zugriff:** Die App braucht einen eigenen Server → Google-Prüfer brauchen einen **erreichbaren Demo-Server mit Testkonto** (HTTPS-Adresse, Benutzername, Passwort, kurze Anleitung „Adresse eingeben → anmelden“). Ohne den wird die App wegen „eingeschränkter Zugriff“ abgelehnt.
- **Werbung:** Nein.
- **Einstufung des Inhalts:** Fragebogen → Kategorie „Dienstprogramm/Produktivität“, keine kritischen Inhalte.
- **Zielgruppe:** 18 und älter (nicht für Kinder).
- **Datensicherheit** (Vorschlag):
  - Erhebt oder teilt die App Nutzerdaten? → **Nein.** Die App sendet Daten nur an den Server, den der Nutzer selbst betreibt und angibt; der Entwickler erhält nichts.
  - Werden alle Daten bei der Übertragung verschlüsselt? → **Nein** (bei `http://`-Adressen im Heimnetz unverschlüsselt; mit `https://` verschlüsselt).
  - Löschung beantragen: nicht zutreffend (keine Daten beim Entwickler).
- **Kamera-Berechtigung:** nur für den Dokumenten-Scanner.
- **Behördliche App / Finanzfunktionen / Gesundheit:** Nein.

## 6. Veröffentlichen
- Erst Track „Interner Test“ (eigene Google-Konten, sofort verfügbar) → prüfen → „Produktion“ → Überprüfung durch Google (meist 1–7 Tage).
- Updates: neue Version taggen → `.aab` aus dem Workflow-Lauf hochladen. (Automatisches Hochladen geht später mit einem Dienstkonto-Schlüssel als GitHub-Secret.)
