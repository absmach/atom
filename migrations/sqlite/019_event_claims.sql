-- SQLite counterpart of migrations/019_event_claims.sql.

ALTER TABLE event_outbox ADD COLUMN claim_id BLOB;
ALTER TABLE event_outbox ADD COLUMN available_at TEXT;
