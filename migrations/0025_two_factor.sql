-- Zwei-Faktor-Anmeldung (TOTP): Geheimnis verschlüsselt, Notfallcodes nur als Hash (JSON-Liste).
-- totp_step: zuletzt benutzter Zeitschritt – jeder Code gilt nur einmal.
ALTER TABLE users ADD COLUMN totp_secret TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN totp_enabled INTEGER NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN totp_step INTEGER NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN totp_recovery TEXT NOT NULL DEFAULT '[]';
