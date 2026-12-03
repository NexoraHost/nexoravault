-- Kalender-Abo: sichtbar machen, ob und von wem der Link abgerufen wird
ALTER TABLE users ADD COLUMN ics_created_at TEXT;
ALTER TABLE users ADD COLUMN ics_last_fetch TEXT;
ALTER TABLE users ADD COLUMN ics_client TEXT NOT NULL DEFAULT '';
-- Import: was wurde neu angelegt (Schlagwörter, Absender, Arten, Speicherpfade)
ALTER TABLE import_jobs ADD COLUMN summary TEXT NOT NULL DEFAULT '';
