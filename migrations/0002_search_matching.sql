-- Bessere Suche (Wortteile) und automatische Zuordnung wie in Paperless-ngx.

-- Zuordnungsregeln: none | any | all | literal | regex | fuzzy | auto
ALTER TABLE tags ADD COLUMN match_algo TEXT NOT NULL DEFAULT 'auto';
ALTER TABLE tags ADD COLUMN match_text TEXT NOT NULL DEFAULT '';
ALTER TABLE tags ADD COLUMN match_insensitive INTEGER NOT NULL DEFAULT 1;
-- Posteingang: wird jedem neuen Dokument gegeben, bis man es prüft und entfernt
ALTER TABLE tags ADD COLUMN is_inbox INTEGER NOT NULL DEFAULT 0;

ALTER TABLE correspondents ADD COLUMN match_algo TEXT NOT NULL DEFAULT 'auto';
ALTER TABLE correspondents ADD COLUMN match_text TEXT NOT NULL DEFAULT '';
ALTER TABLE correspondents ADD COLUMN match_insensitive INTEGER NOT NULL DEFAULT 1;

ALTER TABLE doc_types ADD COLUMN match_algo TEXT NOT NULL DEFAULT 'auto';
ALTER TABLE doc_types ADD COLUMN match_text TEXT NOT NULL DEFAULT '';
ALTER TABLE doc_types ADD COLUMN match_insensitive INTEGER NOT NULL DEFAULT 1;

-- Bisher wurden Absender über den Namen erkannt – das bleibt als Regel „Exakt: Name“ erhalten.
UPDATE correspondents SET match_algo = 'literal', match_text = name;

-- Volltext neu: zusätzlich Spalte „meta“ (Schlagwörter, Absender, Art), damit auch danach gesucht wird.
DROP TABLE documents_fts;
CREATE VIRTUAL TABLE documents_fts USING fts5(
    doc_id UNINDEXED, title, content, notes, meta, tokenize = 'unicode61 remove_diacritics 2'
);
-- Trigramm-Index: findet beliebige Wortteile („versicherung“ in „Hausratversicherung“).
CREATE VIRTUAL TABLE documents_tri USING fts5(
    doc_id UNINDEXED, title, content, notes, meta, tokenize = 'trigram remove_diacritics 1'
);

-- Nur einmal automatisch zuordnen (beim ersten Verarbeiten)
ALTER TABLE documents ADD COLUMN matched INTEGER NOT NULL DEFAULT 1;
