-- Mitgliedschaft: von jemand anderem hinzugefügt? Solche Bereiche werden nie von selbst als Ziel
-- für Uploads, Verträge und Fristen vorgeschlagen. Bisherige Einträge: Wer nicht der erste im
-- Bereich war oder laut Protokoll von jemand anderem eingetragen wurde, gilt als hinzugefügt.
ALTER TABLE space_members ADD COLUMN invited INTEGER NOT NULL DEFAULT 0;
UPDATE space_members SET invited = 1
WHERE rowid > (SELECT MIN(x.rowid) FROM space_members x WHERE x.space_id = space_members.space_id)
   OR EXISTS (SELECT 1 FROM audit_log a WHERE a.action = 'member.set' AND a.space_id = space_members.space_id AND a.target = space_members.user_id AND a.user_id <> space_members.user_id
              AND NOT EXISTS (SELECT 1 FROM audit_log b WHERE b.action = 'member.set' AND b.space_id = a.space_id AND b.target = a.user_id AND b.user_id = a.target AND b.id < a.id));

-- Weggeklickte Hinweise gelten je Bereich: Ein gleicher Schlüssel in einem anderen Bereich zählt nicht
CREATE TABLE notices_dismissed_new (
    key      TEXT NOT NULL,
    space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    at       TEXT NOT NULL,
    PRIMARY KEY (key, space_id)
);
INSERT INTO notices_dismissed_new (key, space_id, at) SELECT key, space_id, at FROM notices_dismissed;
DROP TABLE notices_dismissed;
ALTER TABLE notices_dismissed_new RENAME TO notices_dismissed;

-- Teilen-Links von Mitgliedern, die den Bereich schon verlassen haben
DELETE FROM share_links
WHERE created_by IS NOT NULL
  AND NOT EXISTS (SELECT 1 FROM space_members m WHERE m.space_id = share_links.space_id AND m.user_id = share_links.created_by);

-- Datumsfelder sind genau 10 Zeichen lang; überlange Werte (Leerraum davor) kürzen
UPDATE deadlines SET due_date = substr(trim(due_date, char(32, 9, 10, 13)), 1, 10) WHERE length(due_date) > 10;
UPDATE contracts SET start_date = substr(trim(start_date, char(32, 9, 10, 13)), 1, 10) WHERE length(start_date) > 10;
UPDATE contracts SET cancelled_on = substr(trim(cancelled_on, char(32, 9, 10, 13)), 1, 10) WHERE length(cancelled_on) > 10;
UPDATE contracts SET ends_on = substr(trim(ends_on, char(32, 9, 10, 13)), 1, 10) WHERE length(ends_on) > 10;
UPDATE documents SET doc_date = substr(trim(doc_date, char(32, 9, 10, 13)), 1, 10) WHERE length(doc_date) > 10;
UPDATE document_fields SET value = substr(trim(value, char(32, 9, 10, 13)), 1, 10)
WHERE length(value) > 10 AND field_id IN (SELECT id FROM custom_fields WHERE data_type = 'date');
