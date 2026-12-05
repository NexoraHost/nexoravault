-- Scanner-Ordner: je Person ein Unterordner, Ziel-Bereich und Tags
CREATE TABLE scanner_users (
    user_id    TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    folder     TEXT NOT NULL UNIQUE COLLATE NOCASE,
    space_id   TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
    enabled    INTEGER NOT NULL DEFAULT 1,
    -- Dateien direkt im Hauptordner gehören dieser Person (höchstens eine)
    main       INTEGER NOT NULL DEFAULT 0,
    tag_ids    TEXT NOT NULL DEFAULT '',
    last_file  TEXT,
    last_at    TEXT,
    last_error TEXT NOT NULL DEFAULT '',
    imported   INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);
