-- Absender gelten ab jetzt wie Tags in allen Bereichen, die einem gehören.
-- Einmalig: Absender aus einem eigenen Bereich in die anderen eigenen Bereiche übernehmen
-- (gleicher Name = gleicher Absender). Bereiche anderer Leute bleiben unberührt.
INSERT INTO correspondents (id, space_id, name, match_algo, match_text, match_insensitive)
SELECT
    lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-' || hex(randomblob(2)) || '-' || hex(randomblob(2)) || '-' || hex(randomblob(6))),
    target, name, match_algo, match_text, match_insensitive
FROM (
    SELECT m2.space_id AS target, c.name, c.match_algo, c.match_text, c.match_insensitive,
           row_number() OVER (PARTITION BY m2.space_id, lower(c.name) ORDER BY c.rowid) AS n
    FROM correspondents c
    JOIN space_members m1 ON m1.space_id = c.space_id AND m1.role = 'owner'
    JOIN space_members m2 ON m2.user_id = m1.user_id AND m2.role = 'owner' AND m2.space_id <> c.space_id
    WHERE NOT EXISTS (SELECT 1 FROM correspondents x WHERE x.space_id = m2.space_id AND x.name = c.name COLLATE NOCASE)
)
WHERE n = 1;
