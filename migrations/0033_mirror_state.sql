-- Ablage-Ordner: Buchführung, die Abbrüche, fehlende Laufwerke und geänderte Dateien übersteht.
-- root = Ablage-Ordner, in dem die Datei liegt (leer = Eintrag aus älteren Versionen, „.“ = <Daten>/ablage),
-- want = gewünschter Pfad (path kann davon abweichen, wenn dort eine fremde Datei liegt).
-- stamp (bisher ungenutzt) = Stand der Datei, siehe mirror.rs.
ALTER TABLE mirror_files ADD COLUMN root TEXT NOT NULL DEFAULT '';
ALTER TABLE mirror_files ADD COLUMN want TEXT NOT NULL DEFAULT '';

-- Dateien, die noch aus einem Ablage-Ordner entfernt werden müssen. Ein Eintrag verschwindet erst,
-- wenn die Datei wirklich weg ist (z. B. Laufwerk gerade nicht eingehängt).
CREATE TABLE mirror_leftovers (
    id          INTEGER PRIMARY KEY,
    root        TEXT NOT NULL,
    path        TEXT NOT NULL,
    document_id TEXT NOT NULL,
    stamp       TEXT NOT NULL DEFAULT '',
    UNIQUE (root, path)
);
