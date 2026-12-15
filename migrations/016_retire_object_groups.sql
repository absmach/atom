-- Object groups go: grouping the app's records is the app's to model in its
-- Cedar schema. Principal groups stay; the `groups` and `group_hierarchy`
-- views keep their shape and now read principal groups only.

DROP VIEW group_entity_parents;

DROP VIEW groups;
CREATE VIEW groups AS
SELECT id, name, tenant_id, 'principal'::text AS group_type, description, status, attributes,
       deleted_at, deleted_by, created_at, updated_at, managed_by
FROM principal_groups;

DROP VIEW group_hierarchy;
CREATE VIEW group_hierarchy AS
SELECT parent_id, child_id, tenant_id, created_at, updated_at
FROM principal_group_hierarchy;

DROP TABLE object_group_entities;
DROP TABLE object_group_hierarchy;
DROP TABLE object_groups;
