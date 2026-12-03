-- Mitdenkende Funktionen (jede einzeln abschaltbar) und sparsame Hintergrundverarbeitung

-- Automatisch erkannte Angaben (Betrag, Fälligkeit, IBAN, Nummern, Laufzeit, Kündigungsfrist) als JSON
ALTER TABLE documents ADD COLUMN extracted TEXT NOT NULL DEFAULT '';
-- Erkannter Betrag in Cent (für Preisvergleiche), NULL = keiner erkannt
ALTER TABLE documents ADD COLUMN amount_cents INTEGER;
-- Fingerabdruck des Textes (SimHash) für „sieht aus wie ein Duplikat“
ALTER TABLE documents ADD COLUMN simhash INTEGER;
ALTER TABLE documents ADD COLUMN similar_to TEXT REFERENCES documents(id) ON DELETE SET NULL;
-- Sparmodus „Texterkennung nachts“: Dokument ist fertig, die Texterkennung folgt später
ALTER TABLE documents ADD COLUMN needs_ocr INTEGER NOT NULL DEFAULT 0;

CREATE INDEX documents_corr ON documents(space_id, correspondent_id, doc_date);

-- Weggeklickte Hinweise (fehlendes Dokument, Preiserhöhung, Duplikat) – gelten für den ganzen Bereich
CREATE TABLE notices_dismissed (
    key      TEXT PRIMARY KEY,
    space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    at       TEXT NOT NULL
);
