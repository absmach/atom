-- SQLite counterpart of migrations/028_key_owners.sql. SQLite drops a foreign
-- key only with its table.

CREATE TABLE write_keys_new (
    owner_id   BLOB NOT NULL,
    key        TEXT NOT NULL,
    request    TEXT NOT NULL,
    records    TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    PRIMARY KEY (owner_id, key)
);

INSERT INTO write_keys_new (owner_id, key, request, records, created_at)
SELECT caller_id, key, request, records, created_at FROM write_keys;

DROP INDEX idx_write_keys_time;
DROP TABLE write_keys;
ALTER TABLE write_keys_new RENAME TO write_keys;
CREATE INDEX idx_write_keys_time ON write_keys(created_at);
