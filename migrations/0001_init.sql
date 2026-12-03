-- NexoraVault: Grundschema. IDs sind UUIDv7 als Text, Datumswerte ISO-Text.

CREATE TABLE users (
    id            TEXT PRIMARY KEY,
    username      TEXT NOT NULL UNIQUE COLLATE NOCASE,
    email         TEXT NOT NULL DEFAULT '',
    display_name  TEXT NOT NULL DEFAULT '',
    -- Absender für Kündigungsschreiben
    full_name     TEXT NOT NULL DEFAULT '',
    address       TEXT NOT NULL DEFAULT '',
    password_hash TEXT NOT NULL,
    is_admin      INTEGER NOT NULL DEFAULT 0,
    disabled      INTEGER NOT NULL DEFAULT 0,
    notify_email  INTEGER NOT NULL DEFAULT 1,
    -- Kalender-Abo (ICS); nur der SHA-256 des Tokens wird gespeichert
    ics_token_hash TEXT UNIQUE,
    created_at    TEXT NOT NULL
);

CREATE TABLE sessions (
    id           TEXT PRIMARY KEY,           -- SHA-256 des Cookie-Werts
    user_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at   TEXT NOT NULL,
    expires_at   TEXT NOT NULL,
    last_seen_at TEXT NOT NULL,
    user_agent   TEXT NOT NULL DEFAULT '',
    ip           TEXT NOT NULL DEFAULT ''
);
CREATE INDEX sessions_user ON sessions(user_id);

-- Bereiche: Privat, Familie, Firma … Jedes Dokument, jeder Vertrag gehört genau einem Bereich.
CREATE TABLE spaces (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE space_members (
    space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    user_id  TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role     TEXT NOT NULL CHECK (role IN ('owner', 'editor', 'viewer')),
    PRIMARY KEY (space_id, user_id)
);
CREATE INDEX space_members_user ON space_members(user_id);

CREATE TABLE correspondents (
    id       TEXT PRIMARY KEY,
    space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    name     TEXT NOT NULL,
    UNIQUE (space_id, name)
);

CREATE TABLE doc_types (
    id       TEXT PRIMARY KEY,
    space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    name     TEXT NOT NULL,
    UNIQUE (space_id, name)
);

CREATE TABLE tags (
    id       TEXT PRIMARY KEY,
    space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    name     TEXT NOT NULL,
    color    TEXT NOT NULL DEFAULT '#8b5cf6',
    UNIQUE (space_id, name)
);

CREATE TABLE documents (
    id                TEXT PRIMARY KEY,
    space_id          TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    title             TEXT NOT NULL,
    correspondent_id  TEXT REFERENCES correspondents(id) ON DELETE SET NULL,
    doc_type_id       TEXT REFERENCES doc_types(id) ON DELETE SET NULL,
    doc_date          TEXT,
    added_at          TEXT NOT NULL,
    updated_at        TEXT NOT NULL,
    original_name     TEXT NOT NULL,
    mime              TEXT NOT NULL,
    size              INTEGER NOT NULL,
    sha256            TEXT NOT NULL,
    has_archive       INTEGER NOT NULL DEFAULT 0,
    has_thumb         INTEGER NOT NULL DEFAULT 0,
    content           TEXT NOT NULL DEFAULT '',
    status            TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'processing', 'done', 'failed')),
    error             TEXT NOT NULL DEFAULT '',
    notes             TEXT NOT NULL DEFAULT '',
    source            TEXT NOT NULL DEFAULT 'upload',
    paperless_id      INTEGER,
    created_by        TEXT REFERENCES users(id) ON DELETE SET NULL,
    UNIQUE (space_id, sha256)
);
CREATE INDEX documents_space ON documents(space_id, added_at);
CREATE INDEX documents_status ON documents(status);
CREATE UNIQUE INDEX documents_paperless ON documents(space_id, paperless_id) WHERE paperless_id IS NOT NULL;

CREATE TABLE document_tags (
    document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    tag_id      TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (document_id, tag_id)
);

-- Volltextsuche. doc_id verweist auf documents.id; Pflege im Code (delete + insert).
CREATE VIRTUAL TABLE documents_fts USING fts5(
    doc_id UNINDEXED, title, content, notes, tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TABLE contracts (
    id                  TEXT PRIMARY KEY,
    space_id            TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    title               TEXT NOT NULL,
    provider            TEXT NOT NULL DEFAULT '',
    provider_address    TEXT NOT NULL DEFAULT '',
    category            TEXT NOT NULL DEFAULT 'sonstiges',
    contract_number     TEXT NOT NULL DEFAULT '',
    customer_number     TEXT NOT NULL DEFAULT '',
    amount_cents        INTEGER NOT NULL DEFAULT 0,
    billing_interval    TEXT NOT NULL DEFAULT 'monthly'
                        CHECK (billing_interval IN ('monthly', 'quarterly', 'halfyearly', 'yearly', 'once', 'none')),
    start_date          TEXT,
    initial_term_months INTEGER NOT NULL DEFAULT 0,
    -- none: endet nach der Laufzeit · renew: verlängert sich um renewal_months · open: danach jederzeit mit Frist kündbar
    renewal_mode        TEXT NOT NULL DEFAULT 'open' CHECK (renewal_mode IN ('none', 'renew', 'open')),
    renewal_months      INTEGER NOT NULL DEFAULT 12,
    notice_value        INTEGER NOT NULL DEFAULT 1,
    notice_unit         TEXT NOT NULL DEFAULT 'months' CHECK (notice_unit IN ('days', 'weeks', 'months')),
    cancelled_on        TEXT,
    ends_on             TEXT,
    remind_days         INTEGER NOT NULL DEFAULT 14,
    notes               TEXT NOT NULL DEFAULT '',
    created_at          TEXT NOT NULL,
    updated_at          TEXT NOT NULL
);
CREATE INDEX contracts_space ON contracts(space_id);

CREATE TABLE contract_documents (
    contract_id TEXT NOT NULL REFERENCES contracts(id) ON DELETE CASCADE,
    document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    PRIMARY KEY (contract_id, document_id)
);

-- Eigene Fristen: Rechnung zahlen, Garantie, TÜV, Ausweis …
CREATE TABLE deadlines (
    id          TEXT PRIMARY KEY,
    space_id    TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    title       TEXT NOT NULL,
    kind        TEXT NOT NULL DEFAULT 'other' CHECK (kind IN ('payment', 'warranty', 'renewal', 'tax', 'other')),
    due_date    TEXT NOT NULL,
    remind_days INTEGER NOT NULL DEFAULT 7,
    done_at     TEXT,
    document_id TEXT REFERENCES documents(id) ON DELETE SET NULL,
    contract_id TEXT REFERENCES contracts(id) ON DELETE CASCADE,
    notes       TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL
);
CREATE INDEX deadlines_space ON deadlines(space_id, due_date);

-- Bereits verschickte Erinnerungen (Schlüssel: Art:ID:Datum:Nutzer)
CREATE TABLE reminders_sent (
    key     TEXT PRIMARY KEY,
    sent_at TEXT NOT NULL
);

CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE import_jobs (
    id          TEXT PRIMARY KEY,
    space_id    TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL,
    source      TEXT NOT NULL DEFAULT '',
    status      TEXT NOT NULL DEFAULT 'running' CHECK (status IN ('running', 'done', 'failed')),
    total       INTEGER NOT NULL DEFAULT 0,
    imported    INTEGER NOT NULL DEFAULT 0,
    skipped     INTEGER NOT NULL DEFAULT 0,
    failed      INTEGER NOT NULL DEFAULT 0,
    message     TEXT NOT NULL DEFAULT '',
    created_by  TEXT REFERENCES users(id) ON DELETE SET NULL,
    created_at  TEXT NOT NULL,
    finished_at TEXT
);

-- Wer hat wann was geöffnet, heruntergeladen, gelöscht (DSGVO-Nachweis)
CREATE TABLE audit_log (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    at       TEXT NOT NULL,
    user_id  TEXT,
    space_id TEXT,
    action   TEXT NOT NULL,
    target   TEXT NOT NULL DEFAULT '',
    detail   TEXT NOT NULL DEFAULT ''
);
CREATE INDEX audit_space ON audit_log(space_id, at);
