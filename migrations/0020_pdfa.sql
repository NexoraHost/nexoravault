-- PDF/A wie bei Paperless: Jedes PDF und jedes Bild bekommt eine durchsuchbare Archivfassung
-- im Langzeitformat PDF/A. 0 = noch nicht umgewandelt, 1 = PDF/A, 2 = nicht möglich
-- (z. B. passwortgeschützt, digital signiert oder beschädigt – das Original bleibt nutzbar).
ALTER TABLE documents ADD COLUMN pdfa INTEGER NOT NULL DEFAULT 0;
