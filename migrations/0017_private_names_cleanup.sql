-- Aufräumen nach 0012/0015: Diese haben Tags und Absender aus eigenen Bereichen auch in eigene
-- Bereiche kopiert, die mit anderen geteilt sind. So konnten private Namen (Arzt, Anwalt,
-- Inkasso …) samt Erkennungsregel für andere Mitglieder sichtbar werden.
--
-- Entfernt werden nur Kopien, die sicher von dort stammen und nirgends benutzt werden:
-- - der Bereich hat mehr als ein Mitglied,
-- - in einem anderen Bereich desselben Eigentümers gibt es ein älteres Original mit gleichem
--   Namen und gleicher Regel (die Kopie wurde später angelegt → höhere rowid),
-- - kein Dokument, keine E-Mail-Regel verwendet sie; Posteingang-Tags bleiben.

DELETE FROM correspondents WHERE id IN (
    SELECT c.id FROM correspondents c
    WHERE (SELECT COUNT(*) FROM space_members x WHERE x.space_id = c.space_id) > 1
      AND NOT EXISTS (SELECT 1 FROM documents d WHERE d.correspondent_id = c.id)
      AND NOT EXISTS (SELECT 1 FROM mail_rules r WHERE r.correspondent_id = c.id)
      AND EXISTS (
          SELECT 1 FROM space_members m1
          JOIN space_members m2 ON m2.user_id = m1.user_id AND m2.role = 'owner' AND m2.space_id <> c.space_id
          JOIN correspondents o ON o.space_id = m2.space_id
          WHERE m1.space_id = c.space_id AND m1.role = 'owner'
            AND o.name = c.name COLLATE NOCASE
            AND o.match_algo = c.match_algo AND o.match_text = c.match_text
            AND o.rowid < c.rowid
      )
);

DELETE FROM tags WHERE id IN (
    SELECT t.id FROM tags t
    WHERE t.is_inbox = 0
      AND (SELECT COUNT(*) FROM space_members x WHERE x.space_id = t.space_id) > 1
      AND NOT EXISTS (SELECT 1 FROM document_tags dt WHERE dt.tag_id = t.id)
      AND NOT EXISTS (SELECT 1 FROM mail_rules r WHERE (',' || r.tag_ids || ',') LIKE ('%,' || t.id || ',%'))
      AND EXISTS (
          SELECT 1 FROM space_members m1
          JOIN space_members m2 ON m2.user_id = m1.user_id AND m2.role = 'owner' AND m2.space_id <> t.space_id
          JOIN tags o ON o.space_id = m2.space_id
          WHERE m1.space_id = t.space_id AND m1.role = 'owner'
            AND o.name = t.name COLLATE NOCASE
            AND o.match_algo = t.match_algo AND o.match_text = t.match_text
            AND o.rowid < t.rowid
      )
);
