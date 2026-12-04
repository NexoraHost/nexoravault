-- Benutzerdefinierte Felder (wie in Paperless): je Bereich festgelegt, je Dokument ein Wert
CREATE TABLE custom_fields (
    id         TEXT PRIMARY KEY,
    space_id   TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    -- text | number | money | date | boolean | url | select
    data_type  TEXT NOT NULL CHECK (data_type IN ('text', 'number', 'money', 'date', 'boolean', 'url', 'select')),
    -- Auswahlmöglichkeiten bei "select" (JSON-Liste)
    options    TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL,
    UNIQUE (space_id, name)
);

CREATE TABLE document_fields (
    document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    field_id    TEXT NOT NULL REFERENCES custom_fields(id) ON DELETE CASCADE,
    value       TEXT NOT NULL,
    PRIMARY KEY (document_id, field_id)
);
CREATE INDEX document_fields_field ON document_fields(field_id);

-- Verlauf je Dokument schnell finden
CREATE INDEX IF NOT EXISTS audit_target ON audit_log(target, at);
