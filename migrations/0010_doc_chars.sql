-- Anzahl erkannter Zeichen je Dokument (für Liste und Statistik), ohne jedes Mal den
-- ganzen Text zu laden. Trigger halten den Wert aktuell, egal wo der Text geschrieben wird.
ALTER TABLE documents ADD COLUMN chars INTEGER NOT NULL DEFAULT 0;
UPDATE documents SET chars = length(content);

CREATE TRIGGER documents_chars_insert AFTER INSERT ON documents BEGIN
    UPDATE documents SET chars = length(NEW.content) WHERE id = NEW.id;
END;

CREATE TRIGGER documents_chars_update AFTER UPDATE OF content ON documents BEGIN
    UPDATE documents SET chars = length(NEW.content) WHERE id = NEW.id;
END;

-- „Jetzt lesen“ / „Erneut verarbeiten“: Texterkennung sofort, auch außerhalb des
-- eingestellten Zeitraums oder unter Last
ALTER TABLE documents ADD COLUMN ocr_force INTEGER NOT NULL DEFAULT 0;

-- Pro Bereich: Schlagwörter, Absender, Arten und Speicherpfade automatisch zuordnen
-- (Regeln, Gelerntes, Erkennung) oder nur von Hand
ALTER TABLE spaces ADD COLUMN auto_tags INTEGER NOT NULL DEFAULT 1;
ALTER TABLE spaces ADD COLUMN auto_correspondents INTEGER NOT NULL DEFAULT 1;
ALTER TABLE spaces ADD COLUMN auto_types INTEGER NOT NULL DEFAULT 1;
ALTER TABLE spaces ADD COLUMN auto_paths INTEGER NOT NULL DEFAULT 1;
