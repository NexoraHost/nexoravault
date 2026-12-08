-- Papierkorb: Gelöschte Dokumente wandern in einen eigenen Bereich ohne Mitglieder.
-- Dadurch tauchen sie in keiner Liste, Suche, Statistik oder im Ablage-Ordner mehr auf, behalten
-- aber Tags, Felder und Verknüpfungen. Nach 30 Tagen (oder „endgültig löschen“) sind sie weg.
INSERT OR IGNORE INTO spaces (id, name, created_at) VALUES ('trash', 'Papierkorb', strftime('%Y-%m-%dT%H:%M:%SZ', 'now'));
ALTER TABLE documents ADD COLUMN trashed_from TEXT;
ALTER TABLE documents ADD COLUMN trashed_at TEXT;
ALTER TABLE documents ADD COLUMN trashed_by TEXT;
CREATE INDEX documents_trashed ON documents(trashed_from, trashed_at) WHERE trashed_from IS NOT NULL;
