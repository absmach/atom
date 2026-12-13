CREATE TABLE terminal_signup_codes (
    email TEXT NOT NULL PRIMARY KEY,
    id BLOB NOT NULL UNIQUE,
    original_owner BLOB,
    secret_hash TEXT NOT NULL,
    sent_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    verified INTEGER NOT NULL DEFAULT FALSE
);

CREATE INDEX terminal_signup_codes_expiry ON terminal_signup_codes (expires_at);
