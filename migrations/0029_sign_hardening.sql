-- Verträge unterschreiben: Absicherung

-- Verlorener Zugriff: Der Zugangscode wird geleert (= „neu vergeben“, siehe sign.rs::renew_codes).
-- code_renewed: Der Empfänger kennt den neuen Code noch nicht – Bearbeiter sehen ihn deshalb auch
-- dann, wenn er schon unterschrieben hat.
ALTER TABLE sign_signers ADD COLUMN code_renewed INTEGER NOT NULL DEFAULT 0;
-- Exemplar per E-Mail: wann der nächste Versuch fällig ist (leer = nichts zu tun)
ALTER TABLE sign_signers ADD COLUMN copy_due TEXT NOT NULL DEFAULT '';
ALTER TABLE sign_signers ADD COLUMN copy_tries INTEGER NOT NULL DEFAULT 0;
CREATE INDEX sign_signers_renew ON sign_signers(id) WHERE verify = 'code' AND access_code = '';
CREATE INDEX sign_signers_copy ON sign_signers(copy_due) WHERE copy_due <> '';

-- Zähler für verschickte E-Mails (Platz wird vor dem Versand belegt); nach 2 Tagen gelöscht
CREATE TABLE sign_mails (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    at      TEXT NOT NULL,
    who     TEXT NOT NULL,                      -- Nutzer (oder Bereich), auf dessen Rechnung verschickt wird
    kind    TEXT NOT NULL,                      -- invite | code | notice
    address TEXT NOT NULL                       -- SHA-256 der Adresse
);
CREATE INDEX sign_mails_who ON sign_mails(who, kind, at);
CREATE INDEX sign_mails_address ON sign_mails(address, kind, at);

-- Wer nicht mehr bearbeiten darf, kennt vielleicht noch Links und Zugangscodes der Empfänger.
-- Als Trigger, damit kein Weg vergessen wird (entfernen, herabstufen, sperren, Konto löschen).
CREATE TRIGGER sign_member_removed AFTER DELETE ON space_members WHEN old.role IN ('owner', 'editor') BEGIN
    DELETE FROM sign_sessions WHERE signer_id IN (SELECT s.id FROM sign_signers s JOIN sign_requests r ON r.id = s.request_id WHERE r.space_id = old.space_id AND s.verify = 'code');
    UPDATE sign_signers SET access_code = '', code_renewed = 1, fails = 0 WHERE verify = 'code' AND status <> 'declined' AND request_id IN (
        SELECT id FROM sign_requests WHERE space_id = old.space_id AND (status IN ('open', 'finishing') OR (status = 'done' AND finished_at > strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-30 days'))));
END;
CREATE TRIGGER sign_member_demoted AFTER UPDATE OF role ON space_members WHEN old.role IN ('owner', 'editor') AND new.role NOT IN ('owner', 'editor') BEGIN
    DELETE FROM sign_sessions WHERE signer_id IN (SELECT s.id FROM sign_signers s JOIN sign_requests r ON r.id = s.request_id WHERE r.space_id = old.space_id AND s.verify = 'code');
    UPDATE sign_signers SET access_code = '', code_renewed = 1, fails = 0 WHERE verify = 'code' AND status <> 'declined' AND request_id IN (
        SELECT id FROM sign_requests WHERE space_id = old.space_id AND (status IN ('open', 'finishing') OR (status = 'done' AND finished_at > strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-30 days'))));
END;
CREATE TRIGGER sign_user_disabled AFTER UPDATE OF disabled ON users WHEN new.disabled <> 0 AND old.disabled = 0 BEGIN
    DELETE FROM sign_sessions WHERE signer_id IN (SELECT s.id FROM sign_signers s JOIN sign_requests r ON r.id = s.request_id WHERE s.verify = 'code'
        AND r.space_id IN (SELECT space_id FROM space_members WHERE user_id = new.id AND role IN ('owner', 'editor')));
    UPDATE sign_signers SET access_code = '', code_renewed = 1, fails = 0 WHERE verify = 'code' AND status <> 'declined' AND request_id IN (
        SELECT id FROM sign_requests WHERE space_id IN (SELECT space_id FROM space_members WHERE user_id = new.id AND role IN ('owner', 'editor'))
        AND (status IN ('open', 'finishing') OR (status = 'done' AND finished_at > strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-30 days'))));
END;
-- Vorgang zieht in einen anderen Bereich um, und nicht alle bisherigen Bearbeiter kommen mit
CREATE TRIGGER sign_request_moved AFTER UPDATE OF space_id ON sign_requests WHEN old.space_id <> new.space_id
    AND (new.status IN ('open', 'finishing') OR (new.status = 'done' AND new.finished_at > strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '-30 days')))
    AND EXISTS (SELECT 1 FROM space_members m WHERE m.space_id = old.space_id AND m.role IN ('owner', 'editor')
        AND NOT EXISTS (SELECT 1 FROM space_members n WHERE n.space_id = new.space_id AND n.user_id = m.user_id AND n.role IN ('owner', 'editor')))
BEGIN
    DELETE FROM sign_sessions WHERE signer_id IN (SELECT id FROM sign_signers WHERE request_id = new.id AND verify = 'code');
    UPDATE sign_signers SET access_code = '', code_renewed = 1, fails = 0 WHERE verify = 'code' AND status <> 'declined' AND request_id = new.id;
END;
