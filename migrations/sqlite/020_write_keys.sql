-- SQLite counterpart of migrations/020_write_keys.sql.

CREATE TABLE write_keys (
    caller_id  BLOB NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    key        TEXT NOT NULL,
    request    TEXT NOT NULL,
    records    TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    PRIMARY KEY (caller_id, key)
);

CREATE INDEX idx_write_keys_time ON write_keys(created_at);
