CREATE TABLE terminal_signup_codes (
    email TEXT PRIMARY KEY,
    id UUID NOT NULL UNIQUE,
    original_owner UUID,
    secret_hash TEXT NOT NULL,
    sent_at BIGINT NOT NULL,
    expires_at BIGINT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    verified BOOLEAN NOT NULL DEFAULT FALSE
);

CREATE INDEX terminal_signup_codes_expiry ON terminal_signup_codes (expires_at);
