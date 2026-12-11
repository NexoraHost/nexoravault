-- Automatische Titel: alter Titel zum Zurücksetzen, und ob der Titel von Hand stammt
-- (dann wird er nie automatisch ersetzt).
ALTER TABLE documents ADD COLUMN title_before TEXT;
ALTER TABLE documents ADD COLUMN title_locked INTEGER NOT NULL DEFAULT 0;
