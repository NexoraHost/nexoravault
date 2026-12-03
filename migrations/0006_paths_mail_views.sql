-- Speicherpfade, lesbarer Ablage-Ordner, E-Mail-Import mit Regeln, gespeicherte Ansichten.

-- Speicherpfade (wie in Paperless): Vorlage, nach der eine Datei im Ablage-Ordner liegt.
CREATE TABLE storage_paths (
    id                TEXT PRIMARY KEY,
    space_id          TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    name              TEXT NOT NULL,
    path              TEXT NOT NULL DEFAULT '{correspondent}/{created_year}/{title}',
    match_algo        TEXT NOT NULL DEFAULT 'none',
    match_text        TEXT NOT NULL DEFAULT '',
    match_insensitive INTEGER NOT NULL DEFAULT 1,
    UNIQUE (space_id, name)
);
ALTER TABLE documents ADD COLUMN storage_path_id TEXT REFERENCES storage_paths(id) ON DELETE SET NULL;

-- Ablage-Ordner pro Bereich: nur wenn der Besitzer ihn einschaltet (private Bereiche bleiben privat).
ALTER TABLE spaces ADD COLUMN mirror INTEGER NOT NULL DEFAULT 0;
ALTER TABLE spaces ADD COLUMN mirror_template TEXT NOT NULL DEFAULT '{correspondent}/{created_year}/{title}';
-- Welche Datei liegt wo im Ablage-Ordner (nur diese Dateien fasst NexoraVault dort an)
CREATE TABLE mirror_files (
    document_id TEXT PRIMARY KEY,
    path        TEXT NOT NULL UNIQUE,
    stamp       TEXT NOT NULL DEFAULT ''
);

-- E-Mail-Import: Postfächer gehören einem Nutzer, Regeln legen Dokumente in dessen Bereichen ab.
CREATE TABLE mail_accounts (
    id           TEXT PRIMARY KEY,
    user_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name         TEXT NOT NULL,
    host         TEXT NOT NULL,
    port         INTEGER NOT NULL DEFAULT 993,
    security     TEXT NOT NULL DEFAULT 'tls' CHECK (security IN ('tls', 'starttls')),
    username     TEXT NOT NULL,
    password     TEXT NOT NULL DEFAULT '',
    enabled      INTEGER NOT NULL DEFAULT 1,
    interval_min INTEGER NOT NULL DEFAULT 10,
    last_check   TEXT,
    last_error   TEXT NOT NULL DEFAULT '',
    created_at   TEXT NOT NULL
);
CREATE INDEX mail_accounts_user ON mail_accounts(user_id);

CREATE TABLE mail_rules (
    id                 TEXT PRIMARY KEY,
    account_id         TEXT NOT NULL REFERENCES mail_accounts(id) ON DELETE CASCADE,
    name               TEXT NOT NULL,
    position           INTEGER NOT NULL DEFAULT 0,
    enabled            INTEGER NOT NULL DEFAULT 1,
    folder             TEXT NOT NULL DEFAULT 'INBOX',
    max_age_days       INTEGER NOT NULL DEFAULT 30,
    only_unseen        INTEGER NOT NULL DEFAULT 1,
    filter_from        TEXT NOT NULL DEFAULT '',
    filter_to          TEXT NOT NULL DEFAULT '',
    filter_subject     TEXT NOT NULL DEFAULT '',
    filter_body        TEXT NOT NULL DEFAULT '',
    filter_filename    TEXT NOT NULL DEFAULT '',
    -- attachments: nur Anhänge · mail: die E-Mail selbst als PDF · both: beides
    consume            TEXT NOT NULL DEFAULT 'attachments' CHECK (consume IN ('attachments', 'mail', 'both')),
    space_id           TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    title_from         TEXT NOT NULL DEFAULT 'subject' CHECK (title_from IN ('subject', 'filename')),
    correspondent_mode TEXT NOT NULL DEFAULT 'none' CHECK (correspondent_mode IN ('none', 'sender', 'fixed')),
    correspondent_id   TEXT REFERENCES correspondents(id) ON DELETE SET NULL,
    doc_type_id        TEXT REFERENCES doc_types(id) ON DELETE SET NULL,
    storage_path_id    TEXT REFERENCES storage_paths(id) ON DELETE SET NULL,
    tag_ids            TEXT NOT NULL DEFAULT '',
    -- Was danach mit der E-Mail passiert
    action             TEXT NOT NULL DEFAULT 'seen' CHECK (action IN ('none', 'seen', 'flag', 'move', 'delete')),
    action_folder      TEXT NOT NULL DEFAULT '',
    created_at         TEXT NOT NULL
);
CREATE INDEX mail_rules_account ON mail_rules(account_id, position);

-- Schon bearbeitete E-Mails (je Regel), damit nichts doppelt importiert wird
CREATE TABLE mail_processed (
    account_id   TEXT NOT NULL REFERENCES mail_accounts(id) ON DELETE CASCADE,
    rule_id      TEXT NOT NULL,
    msg_key      TEXT NOT NULL,
    subject      TEXT NOT NULL DEFAULT '',
    sender       TEXT NOT NULL DEFAULT '',
    status       TEXT NOT NULL CHECK (status IN ('done', 'skipped', 'failed')),
    documents    INTEGER NOT NULL DEFAULT 0,
    attempts     INTEGER NOT NULL DEFAULT 1,
    error        TEXT NOT NULL DEFAULT '',
    processed_at TEXT NOT NULL,
    PRIMARY KEY (account_id, rule_id, msg_key)
);
CREATE INDEX mail_processed_time ON mail_processed(account_id, processed_at);

-- Gespeicherte Ansichten der Dokumentenliste (je Nutzer)
CREATE TABLE saved_views (
    id          TEXT PRIMARY KEY,
    user_id     TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    query       TEXT NOT NULL DEFAULT '',
    on_overview INTEGER NOT NULL DEFAULT 1,
    in_sidebar  INTEGER NOT NULL DEFAULT 1,
    position    INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL
);
CREATE INDEX saved_views_user ON saved_views(user_id, position);
