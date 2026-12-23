-- Zusatzmodul „Verträge unterschreiben“: PDF an Empfänger senden, am Handy unterschreiben lassen,
-- versiegeltes PDF mit Nachweis erzeugen.
CREATE TABLE sign_requests (
    id                 TEXT PRIMARY KEY,
    space_id           TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    document_id        TEXT REFERENCES documents(id) ON DELETE SET NULL,
    title              TEXT NOT NULL,
    message            TEXT NOT NULL DEFAULT '',
    -- open | finishing | done | declined | cancelled
    status             TEXT NOT NULL DEFAULT 'open',
    created_by         TEXT REFERENCES users(id) ON DELETE SET NULL,
    sender_name        TEXT NOT NULL,
    created_at         TEXT NOT NULL,
    expires_at         TEXT NOT NULL,
    finished_at        TEXT,
    pages              INTEGER NOT NULL,
    sha256             TEXT NOT NULL,           -- Fingerabdruck des zu unterschreibenden PDFs
    signed_sha256      TEXT,                    -- … und des fertigen, versiegelten PDFs
    result_document_id TEXT REFERENCES documents(id) ON DELETE SET NULL
);
CREATE INDEX sign_requests_space ON sign_requests(space_id, created_at);

-- Eingefrorene Fassungen: unabhängig davon, was später mit dem Dokument passiert.
-- In der Datenbank, damit die Verschlüsselung (SQLCipher) und deren Umstellung mit gilt.
CREATE TABLE sign_files (
    request_id TEXT NOT NULL REFERENCES sign_requests(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL,                   -- original | signed
    data       BLOB NOT NULL,
    PRIMARY KEY (request_id, kind)
);

CREATE TABLE sign_signers (
    id             TEXT PRIMARY KEY,
    request_id     TEXT NOT NULL REFERENCES sign_requests(id) ON DELETE CASCADE,
    position       INTEGER NOT NULL,
    name           TEXT NOT NULL,
    email          TEXT NOT NULL DEFAULT '',
    verify         TEXT NOT NULL,               -- email | code
    access_code    TEXT NOT NULL DEFAULT '',    -- verschlüsselt, nur bei verify = code
    token_hash     TEXT NOT NULL UNIQUE,
    token_enc      TEXT NOT NULL,
    status         TEXT NOT NULL DEFAULT 'open', -- open | signed | declined
    code_hash      TEXT NOT NULL DEFAULT '',
    code_expires   TEXT NOT NULL DEFAULT '',
    code_sent_at   TEXT NOT NULL DEFAULT '',
    code_day       TEXT NOT NULL DEFAULT '',
    code_count     INTEGER NOT NULL DEFAULT 0,  -- verschickte Codes an diesem Tag
    fails          INTEGER NOT NULL DEFAULT 0,  -- Fehleingaben (je Code bzw. je Zugangscode)
    viewed_at      TEXT,
    signed_at      TEXT,
    signed_name    TEXT NOT NULL DEFAULT '',
    strokes        TEXT NOT NULL DEFAULT '',    -- gezeichnete Unterschrift als Linienzüge (JSON)
    ip             TEXT NOT NULL DEFAULT '',
    user_agent     TEXT NOT NULL DEFAULT '',
    decline_reason TEXT NOT NULL DEFAULT ''
);
CREATE INDEX sign_signers_request ON sign_signers(request_id, position);

CREATE TABLE sign_sessions (
    id         TEXT PRIMARY KEY,                -- SHA-256 des Cookie-Werts
    signer_id  TEXT NOT NULL REFERENCES sign_signers(id) ON DELETE CASCADE,
    expires_at TEXT NOT NULL
);

-- Ablaufprotokoll (Nachweis): wird mit dem fertigen PDF versiegelt
CREATE TABLE sign_events (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    request_id TEXT NOT NULL REFERENCES sign_requests(id) ON DELETE CASCADE,
    signer_id  TEXT,
    at         TEXT NOT NULL,
    kind       TEXT NOT NULL,
    ip         TEXT NOT NULL DEFAULT '',
    detail     TEXT NOT NULL DEFAULT ''
);
CREATE INDEX sign_events_request ON sign_events(request_id, id);
