-- Sicherheits-Härtung

-- Verarbeitungsversuche zählen: Ein kaputtes Dokument darf den Dienst nicht in eine Absturzschleife bringen.
ALTER TABLE documents ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0;

-- Reste im Suchindex von Dokumenten, die beim Löschen eines Nutzers mitgelöscht wurden
DELETE FROM documents_fts WHERE doc_id NOT IN (SELECT id FROM documents);
DELETE FROM documents_tri WHERE doc_id NOT IN (SELECT id FROM documents);

-- E-Mail-Adressen eindeutig (sonst könnte jemand mit fremder Adresse die Anmeldung per E-Mail stören)
CREATE UNIQUE INDEX users_email_unique ON users (lower(email)) WHERE email <> '';
