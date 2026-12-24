-- Geräte, auf denen ein Konto schon einmal angemeldet war (langlebiges Cookie, hier nur der SHA-256).
-- Sie haben einen eigenen Zähler für Fehlversuche – Fremde können sie nicht aussperren.
CREATE TABLE login_devices (
    device     TEXT NOT NULL,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL,
    last_used  TEXT NOT NULL,
    PRIMARY KEY (device, user_id)
);
CREATE INDEX login_devices_user ON login_devices(user_id, last_used);

-- Teilen-Links: falsche Passwörter je Tag (überlebt einen Neustart) …
ALTER TABLE share_links ADD COLUMN fail_day TEXT NOT NULL DEFAULT '';
ALTER TABLE share_links ADD COLUMN fail_count INTEGER NOT NULL DEFAULT 0;
-- … und wie viele Abrufe heute schon im Protokoll stehen (je Link und je Dokument)
ALTER TABLE share_links ADD COLUMN log_day TEXT NOT NULL DEFAULT '';
ALTER TABLE share_links ADD COLUMN log_count INTEGER NOT NULL DEFAULT 0;
ALTER TABLE share_link_documents ADD COLUMN log_day TEXT NOT NULL DEFAULT '';
ALTER TABLE share_link_documents ADD COLUMN log_count INTEGER NOT NULL DEFAULT 0;
