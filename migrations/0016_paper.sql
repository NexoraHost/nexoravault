-- Papier sparen: Absender, bei denen man auf Online-Post umgestellt hat (oder es nicht geht)
CREATE TABLE paper_hints (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name    TEXT NOT NULL COLLATE NOCASE,
    state   TEXT NOT NULL CHECK (state IN ('switched', 'impossible')),
    at      TEXT NOT NULL,
    PRIMARY KEY (user_id, name)
);
