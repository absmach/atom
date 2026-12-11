-- SQLite counterpart of migrations/016_retire_object_groups.sql: object
-- groups go; the `groups` and `group_hierarchy` views read principal groups
-- only.

DROP VIEW group_entity_parents;

DROP VIEW groups;
CREATE VIEW groups AS
SELECT id, name, tenant_id, 'principal' AS group_type, description, status, attributes,
       deleted_at, deleted_by, created_at, updated_at, managed_by
FROM principal_groups;

DROP VIEW group_hierarchy;
CREATE VIEW group_hierarchy AS
SELECT parent_id, child_id, tenant_id, created_at, updated_at
FROM principal_group_hierarchy;

DROP TABLE object_group_entities;
DROP TABLE object_group_hierarchy;
DROP TABLE object_groups;
