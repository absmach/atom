-- Files leave Atom's generic resources: a file is a record of its own in
-- `file_objects`, with its name, alias and owner, in a tenant or outside
-- any, and Atom's app decides who reads, replaces and removes it (its
-- `File` model). A file is removed outright; the trigger queues its bytes.
-- Soft-deleted files are removed now, their bytes queued the same way.

ALTER TABLE file_objects
    ADD COLUMN owner_id UUID REFERENCES principals(id) ON DELETE SET NULL,
    ADD COLUMN name     TEXT,
    ADD COLUMN alias    TEXT;

UPDATE file_objects f
SET owner_id = r.owner_id, name = r.name, alias = r.alias
FROM resources r
WHERE r.id = f.resource_id;

DELETE FROM file_objects f
USING resources r
WHERE r.id = f.resource_id AND r.deleted_at IS NOT NULL;

ALTER TABLE file_objects DROP CONSTRAINT file_objects_resource_id_fkey;
ALTER TABLE file_objects RENAME COLUMN resource_id TO id;
-- Purging a tenant takes its files, as it took their resources.
ALTER TABLE file_objects
    ADD CONSTRAINT file_objects_tenant_id_fkey
    FOREIGN KEY (tenant_id) REFERENCES tenants(id) ON DELETE CASCADE;

DELETE FROM resources WHERE kind = 'file';
