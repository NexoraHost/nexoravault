-- Tags gelten ab jetzt in allen Bereichen, die einem gehören (Abgleich im Programm).
-- Einmalig: Tags, die es bisher nur in einem eigenen Bereich gab, in die anderen eigenen
-- Bereiche übernehmen (gleicher Name = gleiches Tag, Groß-/Kleinschreibung egal).
-- Bereiche anderer Leute, in denen man nur mitarbeitet, bleiben unberührt.
INSERT INTO tags (id, space_id, name, color, match_algo, match_text, match_insensitive, is_inbox)
SELECT
    lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-' || hex(randomblob(2)) || '-' || hex(randomblob(2)) || '-' || hex(randomblob(6))),
    target, name, color, match_algo, match_text, match_insensitive, is_inbox
FROM (
    SELECT m2.space_id AS target, t.name, t.color, t.match_algo, t.match_text, t.match_insensitive, t.is_inbox,
           row_number() OVER (PARTITION BY m2.space_id, lower(t.name) ORDER BY t.rowid) AS n
    FROM tags t
    JOIN space_members m1 ON m1.space_id = t.space_id AND m1.role = 'owner'
    JOIN space_members m2 ON m2.user_id = m1.user_id AND m2.role = 'owner' AND m2.space_id <> t.space_id
    WHERE NOT EXISTS (SELECT 1 FROM tags x WHERE x.space_id = m2.space_id AND x.name = t.name COLLATE NOCASE)
)
WHERE n = 1;
