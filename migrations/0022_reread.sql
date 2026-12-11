-- Vorhandene Dokumente neu lesen (Einstellung „Text beim Hochladen immer selbst neu lesen“)
ALTER TABLE documents ADD COLUMN reread INTEGER NOT NULL DEFAULT 0;
