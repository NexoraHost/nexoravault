-- Papierkorb: Dokumente verschiedener Bereiche dürfen dort nebeneinander liegen, auch mit gleicher
-- Paperless-Nummer oder gleicher Datei. Bisher verdrängte das eine das andere – über Nutzer hinweg.
DROP INDEX documents_paperless;
CREATE UNIQUE INDEX documents_paperless ON documents(space_id, paperless_id) WHERE paperless_id IS NOT NULL AND space_id <> 'trash';
-- UNIQUE (space_id, sha256) gehört fest zur Tabelle: Im Papierkorb hängt deshalb die Dokument-ID an
-- der Prüfsumme (trash::move_in), beim Wiederherstellen kommt sie wieder weg.
UPDATE documents SET sha256 = substr(sha256, 1, 64) || '@' || id WHERE space_id = 'trash';

-- Warteschlange reihum je Person, ohne die Dokumente selbst zu lesen
CREATE INDEX documents_queue ON documents(created_by, space_id, added_at) WHERE status = 'pending';
CREATE INDEX documents_queue_ocr ON documents(created_by, space_id, added_at, ocr_force) WHERE needs_ocr = 1 AND status = 'done';

-- Unterschriften-Vorgänge gehören dorthin, wo ihr Dokument jetzt liegt (fertige: die unterschriebene
-- Fassung). Bisher blieben sie beim Verschieben im alten Bereich lesbar.
UPDATE sign_requests SET space_id = (SELECT d.space_id FROM documents d WHERE d.id = COALESCE(CASE WHEN sign_requests.status = 'done' THEN result_document_id END, document_id))
 WHERE EXISTS (SELECT 1 FROM documents d WHERE d.id = COALESCE(CASE WHEN sign_requests.status = 'done' THEN result_document_id END, document_id)
               AND d.space_id <> 'trash' AND d.space_id <> sign_requests.space_id);
