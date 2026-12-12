-- Warum ein Dokument im Papierkorb liegt (z. B. automatisch als Duplikat aussortiert)
ALTER TABLE documents ADD COLUMN trashed_reason TEXT NOT NULL DEFAULT '';
