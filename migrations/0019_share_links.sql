-- Teilen-Links: einzelne Dokumente ohne Konto weitergeben (Steuerberater, Vermieter …),
-- mit Ablaufdatum und optionalem Passwort. Gespeichert wird nur der Hash des Links; die
-- verschlüsselte Fassung erlaubt es, den Link später noch einmal zu kopieren.
CREATE TABLE share_links (
    id            TEXT PRIMARY KEY,
    space_id      TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    token_hash    TEXT NOT NULL UNIQUE,
    token_enc     TEXT NOT NULL,
    title         TEXT NOT NULL DEFAULT '',
    created_by    TEXT REFERENCES users(id) ON DELETE SET NULL,
    created_at    TEXT NOT NULL,
    expires_at    TEXT NOT NULL,
    password_hash TEXT,
    views         INTEGER NOT NULL DEFAULT 0,
    downloads     INTEGER NOT NULL DEFAULT 0,
    last_access   TEXT
);
CREATE INDEX share_links_space ON share_links(space_id, created_at);

CREATE TABLE share_link_documents (
    link_id     TEXT NOT NULL REFERENCES share_links(id) ON DELETE CASCADE,
    document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    position    INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (link_id, document_id)
);
CREATE INDEX share_link_documents_doc ON share_link_documents(document_id);
