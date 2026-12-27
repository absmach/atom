-- A caller names a write by a key of its own, to send it again when the answer
-- was lost: the write is made once, and its answer given again. `request` is
-- the digest of what was asked; `records` the ids of the records written, as
-- JSON. Kept for a day.

CREATE TABLE write_keys (
    caller_id   UUID        NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    key         TEXT        NOT NULL,
    request     TEXT        NOT NULL,
    records     TEXT        NOT NULL DEFAULT '[]',
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (caller_id, key)
);

CREATE INDEX idx_write_keys_time ON write_keys(created_at);
