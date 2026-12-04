-- Fristen einzeln für das Kalender-Abo an- und abschalten
ALTER TABLE deadlines ADD COLUMN in_calendar INTEGER NOT NULL DEFAULT 1;
