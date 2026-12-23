-- Modul „Verträge unterschreiben“: feste Verträge (Vorlagen), die man immer wieder verschickt,
-- und ein eigener Suchindex für verschickte Verträge.
CREATE TABLE sign_templates (
    id         TEXT PRIMARY KEY,
    space_id   TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    title      TEXT NOT NULL,
    kind       TEXT NOT NULL,                   -- text | pdf
    body       TEXT NOT NULL DEFAULT '',        -- text: Vertragstext mit {{Feldern}}; pdf: ausgelesener Text (Suche)
    file       BLOB,                            -- nur pdf
    message    TEXT NOT NULL DEFAULT '',        -- Vorschlag beim Verschicken
    days       INTEGER NOT NULL DEFAULT 14,
    created_by TEXT REFERENCES users(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX sign_templates_space ON sign_templates(space_id, title);

ALTER TABLE sign_requests ADD COLUMN template_id TEXT REFERENCES sign_templates(id) ON DELETE SET NULL;
-- Text des verschickten Vertrags (Suche; bei Vorlagen auch Text des fertigen Dokuments)
ALTER TABLE sign_requests ADD COLUMN content TEXT NOT NULL DEFAULT '';
CREATE INDEX sign_requests_template ON sign_requests(template_id);

-- Gleiche Zerlegung wie documents_fts/documents_tri: gleiche Suche, gleiche Treffer
CREATE VIRTUAL TABLE sign_fts USING fts5(request_id UNINDEXED, title, people, message, content, tokenize = 'unicode61 remove_diacritics 2');
CREATE VIRTUAL TABLE sign_tri USING fts5(request_id UNINDEXED, title, people, message, content, tokenize = 'trigram remove_diacritics 1');
INSERT INTO sign_fts SELECT r.id, r.title, (SELECT group_concat(s.name || ' ' || s.email, ' ') FROM sign_signers s WHERE s.request_id = r.id), r.message, '' FROM sign_requests r;
INSERT INTO sign_tri SELECT r.id, r.title, (SELECT group_concat(s.name || ' ' || s.email, ' ') FROM sign_signers s WHERE s.request_id = r.id), r.message, '' FROM sign_requests r;
-- Gelöscht wird an vielen Stellen (Bereich, Aufräumen …) – der Index räumt sich selbst auf
CREATE TRIGGER sign_requests_unindex AFTER DELETE ON sign_requests BEGIN
    DELETE FROM sign_fts WHERE request_id = old.id;
    DELETE FROM sign_tri WHERE request_id = old.id;
END;
