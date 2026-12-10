-- SQLite counterpart of migrations/010_files_leave_resources.sql: files are
-- records of their own in `file_objects`. SQLite cannot drop a foreign key,
-- so the table is rebuilt; soft-deleted files are left out, their bytes
-- queued for deletion.

INSERT INTO blob_deletions (storage_key, tenant_id)
SELECT f.storage_key, f.tenant_id
FROM file_objects f JOIN resources r ON r.id = f.resource_id
WHERE r.deleted_at IS NOT NULL
ON CONFLICT (storage_key) DO NOTHING;

CREATE TABLE file_objects_new (
    id           BLOB PRIMARY KEY,
    tenant_id    BLOB REFERENCES tenants(id) ON DELETE CASCADE,
    owner_id     BLOB REFERENCES principals(id) ON DELETE SET NULL,
    name         TEXT,
    alias        TEXT,
    storage_key  TEXT NOT NULL UNIQUE,
    size_bytes   INTEGER NOT NULL CHECK (size_bytes >= 0),
    content_type TEXT NOT NULL,
    sha256       TEXT NOT NULL,
    public       INTEGER NOT NULL DEFAULT 0,
    created_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    updated_at   TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z')
);

INSERT INTO file_objects_new
    (id, tenant_id, owner_id, name, alias, storage_key, size_bytes, content_type, sha256, public, created_at, updated_at)
SELECT f.resource_id, f.tenant_id, r.owner_id, r.name, r.alias, f.storage_key, f.size_bytes,
       f.content_type, f.sha256, f.public, f.created_at, f.updated_at
FROM file_objects f JOIN resources r ON r.id = f.resource_id
WHERE r.deleted_at IS NULL;

DROP TABLE file_objects;
ALTER TABLE file_objects_new RENAME TO file_objects;

CREATE INDEX idx_file_objects_tenant ON file_objects(tenant_id);

-- As in 005: every path that removes a file row, or replaces its bytes,
-- queues the old key.
CREATE TRIGGER file_objects_queue_deleted_blob AFTER DELETE ON file_objects FOR EACH ROW
BEGIN
    INSERT INTO blob_deletions (storage_key, tenant_id)
    VALUES (OLD.storage_key, OLD.tenant_id)
    ON CONFLICT (storage_key) DO UPDATE SET queued_at = excluded.queued_at;
END;

CREATE TRIGGER file_objects_queue_replaced_blob AFTER UPDATE OF storage_key ON file_objects FOR EACH ROW
WHEN OLD.storage_key IS NOT NEW.storage_key
BEGIN
    INSERT INTO blob_deletions (storage_key, tenant_id)
    VALUES (OLD.storage_key, OLD.tenant_id)
    ON CONFLICT (storage_key) DO UPDATE SET queued_at = excluded.queued_at;
END;

DELETE FROM resources WHERE kind = 'file';
