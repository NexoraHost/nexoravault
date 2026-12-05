-- E-Mail-Import: genauer festlegen, was übernommen wird
-- Ausschlüsse: Absender/Betreff enthält NICHT (Komma = oder)
ALTER TABLE mail_rules ADD COLUMN exclude_from TEXT NOT NULL DEFAULT '';
ALTER TABLE mail_rules ADD COLUMN exclude_subject TEXT NOT NULL DEFAULT '';
-- Welche Anhänge: pdf, image, office (Komma-getrennt)
ALTER TABLE mail_rules ADD COLUMN file_types TEXT NOT NULL DEFAULT 'pdf,image,office';
