CREATE TABLE web_session (
    token_hash TEXT PRIMARY KEY NOT NULL,
    expires_at INTEGER NOT NULL,
    generation INTEGER NOT NULL
);
CREATE INDEX idx_web_session_expiry ON web_session (expires_at);
