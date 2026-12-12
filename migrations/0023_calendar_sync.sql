-- Fristen direkt in den Kalender des Nutzers schreiben: Apple iCloud und andere CalDAV-Kalender,
-- Microsoft (Outlook.com/365), Google – oder als Einladung per E-Mail. NexoraVault verbindet sich
-- dafür selbst mit dem Anbieter; es muss nicht aus dem Internet erreichbar sein.
ALTER TABLE users ADD COLUMN cal_provider TEXT NOT NULL DEFAULT '';   -- '' | caldav | microsoft | google | mail
ALTER TABLE users ADD COLUMN cal_config TEXT;                         -- verschlüsselt: Zugangsdaten, Kalender-ID
ALTER TABLE users ADD COLUMN cal_pending TEXT;                        -- verschlüsselt: laufende Anmeldung
ALTER TABLE users ADD COLUMN cal_account TEXT NOT NULL DEFAULT '';    -- zur Anzeige: mit welchem Konto verbunden
ALTER TABLE users ADD COLUMN cal_error TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN cal_synced_at TEXT;

-- Was schon im Kalender steht: je Frist/Vertrag ein Termin
CREATE TABLE cal_events (
    user_id   TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    uid       TEXT NOT NULL,              -- deadline-<id> | contract-<id>
    target    TEXT NOT NULL,              -- Mail-Adresse bzw. Anbieter – wechselt sie, wird neu eingetragen
    remote_id TEXT NOT NULL DEFAULT '',   -- ID/Adresse des Termins beim Anbieter
    title     TEXT NOT NULL,
    date      TEXT NOT NULL,              -- YYYY-MM-DD
    hash      TEXT NOT NULL,              -- Inhalt, um Änderungen zu erkennen ('' = neu senden)
    sequence  INTEGER NOT NULL DEFAULT 0, -- steigt mit jeder Änderung (Einladungen)
    PRIMARY KEY (user_id, uid)
);
