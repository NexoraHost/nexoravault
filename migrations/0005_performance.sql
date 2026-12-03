-- Schnellerer Suchindex: Einträge über eine feste Nummer statt über die Dokument-ID finden.
-- Vorher musste SQLite beim Aktualisieren eines Dokuments den ganzen Index durchsuchen.
ALTER TABLE documents ADD COLUMN seq INTEGER;
UPDATE documents SET seq = r.n FROM (SELECT id, ROW_NUMBER() OVER (ORDER BY added_at, id) AS n FROM documents) AS r WHERE r.id = documents.id;
CREATE UNIQUE INDEX documents_seq ON documents(seq);

-- Suchindex mit den neuen Nummern neu anlegen (wird beim Start automatisch gefüllt)
DROP TABLE documents_fts;
DROP TABLE documents_tri;
CREATE VIRTUAL TABLE documents_fts USING fts5(
    doc_id UNINDEXED, title, content, notes, meta, tokenize = 'unicode61 remove_diacritics 2'
);
CREATE VIRTUAL TABLE documents_tri USING fts5(
    doc_id UNINDEXED, title, content, notes, meta, tokenize = 'trigram remove_diacritics 1'
);

-- Für „Doppelt?“: Kandidaten mit gleichem Datum direkt finden
CREATE INDEX documents_simhash ON documents(space_id, doc_date) WHERE simhash IS NOT NULL;
