-- SQLite counterpart of migrations/009_appspec.sql.
-- AppSpec v1 persistence, idempotency receipts, default member roles,
-- `managed_by = 'appspec'` markers, and appspec.* action seeds (ATOM-E01).

PRAGMA defer_foreign_keys = ON;

-- 1. Add `managed_by` to AppSpec-managed schema and endpoint tables.

ALTER TABLE profiles ADD COLUMN managed_by TEXT CHECK (managed_by IS NULL OR managed_by IN ('config', 'appspec'));
ALTER TABLE profile_versions ADD COLUMN managed_by TEXT CHECK (managed_by IS NULL OR managed_by IN ('config', 'appspec'));
ALTER TABLE api_endpoints ADD COLUMN managed_by TEXT CHECK (managed_by IS NULL OR managed_by IN ('config', 'appspec'));

-- 2. Rebuild the 7 tables whose `managed_by` CHECK constraints widen to allow `'appspec'`.
--    Snapshot all 7 rebuilt tables plus all referencing/affected child tables and columns
--    into TEMP tables BEFORE any DELETE, so `protected_object_ids`, `tenant_invitations.role_id`,
--    and `permission_blocks` rows linked to `direct_policies`/`role_assignments` are preserved
--    losslessly.

CREATE TEMP TABLE _bak_actions AS
SELECT id, name, description, created_at, updated_at, managed_by
FROM actions;

CREATE TEMP TABLE _bak_aa AS
SELECT action_id, object_kind, object_type, created_at, managed_by
FROM action_applicability;

CREATE TEMP TABLE _bak_aar AS
SELECT id, tenant_id, entity_kind, action_name, object_kind, object_type, decision, is_absolute, created_at, managed_by
FROM action_assignment_rules;

CREATE TEMP TABLE _bak_og AS
SELECT id, name, tenant_id, description, status, attributes, deleted_at, deleted_by, created_at, updated_at, managed_by
FROM object_groups;

CREATE TEMP TABLE _bak_oge AS
SELECT group_id, entity_id, tenant_id, created_at, updated_at
FROM object_group_entities;

CREATE TEMP TABLE _bak_ogh AS
SELECT parent_id, child_id, tenant_id, created_at, updated_at
FROM object_group_hierarchy;

CREATE TEMP TABLE _bak_ogr AS
SELECT group_id, resource_id, tenant_id, created_at, updated_at
FROM object_group_resources;

CREATE TEMP TABLE _bak_pb AS
SELECT id, tenant_id, scope_mode, object_kind, object_type, object_id, group_id, effect, conditions, created_at, updated_at, managed_by
FROM permission_blocks;

CREATE TEMP TABLE _bak_pba AS
SELECT permission_block_id, action_id
FROM permission_block_actions;

CREATE TEMP TABLE _bak_rpb AS
SELECT role_id, permission_block_id, created_at
FROM role_permission_blocks;

CREATE TEMP TABLE _bak_dp AS
SELECT id, tenant_id, subject_kind, subject_id, permission_block_id, created_at, managed_by
FROM direct_policies;

CREATE TEMP TABLE _bak_roles AS
SELECT id, name, tenant_id, description, deleted_at, deleted_by, created_at, updated_at, managed_by
FROM roles;

CREATE TEMP TABLE _bak_ra AS
SELECT id, tenant_id, subject_kind, subject_id, role_id, created_at, managed_by
FROM role_assignments;

CREATE TEMP TABLE _bak_cpla AS
SELECT limit_id, action_id
FROM credential_permission_limit_actions;

CREATE TEMP TABLE _bak_tada AS
SELECT action_id
FROM tenant_admin_default_actions;

CREATE TEMP TABLE _bak_ti_roles AS
SELECT id, role_id
FROM tenant_invitations
WHERE role_id IS NOT NULL;

-- Delete in leaf-to-parent order so delete triggers (`unregister_protected_object_id_*`,
-- `trg_direct_policies_purge_object_blocks`, `trg_role_assignments_purge_object_blocks`)
-- clean up `protected_object_ids` cleanly before tables are dropped.
DELETE FROM tenant_admin_default_actions;
DELETE FROM credential_permission_limit_actions;
DELETE FROM action_applicability;
DELETE FROM permission_block_actions;
DELETE FROM role_permission_blocks;
DELETE FROM direct_policies;
DELETE FROM role_assignments;
DELETE FROM object_group_entities;
DELETE FROM object_group_resources;
DELETE FROM object_group_hierarchy;
DELETE FROM permission_blocks;
DELETE FROM roles;
DELETE FROM object_groups;
DELETE FROM actions;
DELETE FROM action_assignment_rules;

DROP VIEW groups;
DROP VIEW permission_block_scopes;
DROP VIEW effective_access_edges;

-- Rebuild each of the 7 tables one-by-one (DROP then immediately CREATE under its final name)
-- so sibling referencing tables like `role_permission_blocks` never see another referenced
-- parent table missing when SQLite checks FKs during `DROP TABLE`.

DROP TABLE role_assignments;
CREATE TABLE role_assignments (
    id BLOB PRIMARY KEY NOT NULL DEFAULT (unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6)))),
    tenant_id BLOB,
    subject_kind TEXT NOT NULL,
    subject_id BLOB NOT NULL,
    role_id BLOB NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    managed_by TEXT,
    CONSTRAINT role_assignments_role_id_fkey FOREIGN KEY (role_id) REFERENCES roles(id) ON DELETE CASCADE,
    CONSTRAINT role_assignments_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES tenants(id) ON DELETE CASCADE,
    CONSTRAINT role_assignments_managed_by_check CHECK (((managed_by IS NULL) OR (managed_by IN ('config', 'appspec')))),
    CONSTRAINT role_assignments_subject_kind_check CHECK ((subject_kind IN ('entity', 'group')))
);

CREATE INDEX idx_role_assignments_role ON role_assignments (role_id);
CREATE INDEX idx_role_assignments_subject ON role_assignments (subject_kind, subject_id);
CREATE INDEX idx_role_assignments_tenant ON role_assignments (tenant_id);

DROP TABLE permission_blocks;
CREATE TABLE permission_blocks (
    id BLOB PRIMARY KEY NOT NULL DEFAULT (unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6)))),
    tenant_id BLOB,
    scope_mode TEXT NOT NULL,
    object_kind TEXT,
    object_type TEXT,
    object_id BLOB,
    group_id BLOB,
    effect TEXT NOT NULL DEFAULT 'allow',
    conditions TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(conditions)),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    managed_by TEXT,
    CONSTRAINT permission_blocks_group_id_fkey FOREIGN KEY (group_id) REFERENCES object_groups(id) ON DELETE CASCADE,
    CONSTRAINT permission_blocks_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES tenants(id) ON DELETE CASCADE,
    CONSTRAINT permission_blocks_conditions_is_object CHECK ((json_type(conditions) = 'object')),
    CONSTRAINT permission_blocks_effect_check CHECK ((effect IN ('allow', 'deny'))),
    CONSTRAINT permission_blocks_managed_by_check CHECK (((managed_by IS NULL) OR (managed_by IN ('config', 'system:tenant-admin', 'appspec')))),
    CONSTRAINT permission_blocks_scope_mode_check CHECK ((scope_mode IN ('platform', 'tenant', 'object_kind', 'object_type', 'object', 'group', 'group_direct_objects', 'group_descendant_objects', 'group_child_groups', 'group_descendant_groups', 'owner'))),
    CONSTRAINT permission_blocks_scope_shape CHECK ((((scope_mode = 'platform') AND (tenant_id IS NULL) AND (object_id IS NULL) AND (object_kind IS NULL) AND (object_type IS NULL) AND (group_id IS NULL)) OR ((scope_mode = 'tenant') AND (tenant_id IS NOT NULL) AND (object_id IS NULL) AND (object_kind IS NULL) AND (object_type IS NULL) AND (group_id IS NULL)) OR ((scope_mode = 'object_kind') AND (object_kind IS NOT NULL) AND (object_id IS NULL) AND (object_type IS NULL) AND (group_id IS NULL)) OR ((scope_mode = 'object_type') AND (object_kind IS NOT NULL) AND (object_type IS NOT NULL) AND (object_id IS NULL) AND (group_id IS NULL)) OR ((scope_mode = 'object') AND (object_id IS NOT NULL) AND (group_id IS NULL)) OR ((scope_mode = 'group') AND (tenant_id IS NOT NULL) AND (group_id IS NOT NULL) AND (object_id IS NULL) AND (object_kind IS NULL) AND (object_type IS NULL)) OR ((scope_mode IN ('group_direct_objects', 'group_descendant_objects')) AND (tenant_id IS NOT NULL) AND (group_id IS NOT NULL) AND (object_kind IN ('entity', 'resource')) AND (object_id IS NULL)) OR ((scope_mode IN ('group_child_groups', 'group_descendant_groups')) AND (tenant_id IS NOT NULL) AND (group_id IS NOT NULL) AND (object_id IS NULL) AND (object_kind IS NULL) AND (object_type IS NULL)) OR ((scope_mode = 'owner') AND (object_id IS NULL) AND (group_id IS NULL) AND ((object_kind IS NULL) OR (object_kind = 'resource')) AND ((object_type IS NULL) OR (object_kind IS NOT NULL)))))
);

CREATE INDEX idx_permission_blocks_group ON permission_blocks (group_id);
CREATE INDEX idx_permission_blocks_object ON permission_blocks (object_id);
CREATE INDEX idx_permission_blocks_scope ON permission_blocks (scope_mode, object_kind, object_type);
CREATE INDEX idx_permission_blocks_tenant ON permission_blocks (tenant_id);

DROP TABLE roles;
CREATE TABLE roles (
    id BLOB PRIMARY KEY NOT NULL DEFAULT (unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6)))),
    name TEXT NOT NULL,
    tenant_id BLOB,
    description TEXT,
    deleted_at TEXT,
    deleted_by BLOB,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    updated_at TEXT,
    managed_by TEXT,
    CONSTRAINT roles_deleted_by_fkey FOREIGN KEY (deleted_by) REFERENCES entities(id) ON DELETE SET NULL,
    CONSTRAINT roles_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES tenants(id) ON DELETE CASCADE,
    CONSTRAINT roles_managed_by_check CHECK (((managed_by IS NULL) OR (managed_by IN ('config', 'system:tenant-admin', 'appspec'))))
);

CREATE INDEX idx_roles_deleted_at ON roles (deleted_at) WHERE (deleted_at IS NOT NULL);
CREATE UNIQUE INDEX idx_roles_name_tenant ON roles (name, COALESCE(tenant_id, x'00000000000000000000000000000000')) WHERE (deleted_at IS NULL);

DROP TABLE object_groups;
CREATE TABLE object_groups (
    id BLOB PRIMARY KEY NOT NULL DEFAULT (unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6)))),
    name TEXT NOT NULL,
    tenant_id BLOB,
    description TEXT,
    status TEXT NOT NULL DEFAULT 'active',
    attributes TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(attributes)),
    deleted_at TEXT,
    deleted_by BLOB,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    managed_by TEXT,
    CONSTRAINT object_groups_deleted_by_fkey FOREIGN KEY (deleted_by) REFERENCES entities(id) ON DELETE SET NULL,
    CONSTRAINT object_groups_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES tenants(id) ON DELETE CASCADE,
    CONSTRAINT object_groups_managed_by_check CHECK (((managed_by IS NULL) OR (managed_by IN ('config', 'appspec')))),
    CONSTRAINT object_groups_status_check CHECK ((status IN ('active', 'inactive', 'suspended')))
);

CREATE INDEX idx_object_groups_deleted_at ON object_groups (deleted_at) WHERE (deleted_at IS NOT NULL);
CREATE UNIQUE INDEX idx_object_groups_name_tenant ON object_groups (name, tenant_id) WHERE (deleted_at IS NULL);
CREATE INDEX idx_object_groups_status ON object_groups (status);
CREATE INDEX idx_object_groups_tenant ON object_groups (tenant_id);

DROP TABLE action_applicability;
CREATE TABLE action_applicability (
    action_id BLOB NOT NULL,
    object_kind TEXT NOT NULL,
    object_type TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    managed_by TEXT,
    CONSTRAINT action_applicability_action_id_fkey FOREIGN KEY (action_id) REFERENCES actions(id) ON DELETE CASCADE,
    CONSTRAINT action_applicability_managed_by_check CHECK (((managed_by IS NULL) OR (managed_by IN ('config', 'appspec')))),
    CONSTRAINT action_applicability_object_kind_check CHECK ((object_kind IN ('entity', 'resource', 'group', 'tenant', 'role', 'policy', 'credential', 'audit_log', 'signing_key', 'api_endpoint')))
);

CREATE INDEX idx_action_applicability_object ON action_applicability (object_kind, object_type);
CREATE UNIQUE INDEX idx_action_applicability_unique ON action_applicability (action_id, object_kind, COALESCE(object_type, ''));

DROP TABLE action_assignment_rules;
CREATE TABLE action_assignment_rules (
    id BLOB PRIMARY KEY NOT NULL DEFAULT (unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6)))),
    tenant_id BLOB,
    entity_kind TEXT NOT NULL,
    action_name TEXT NOT NULL,
    object_kind TEXT NOT NULL,
    object_type TEXT,
    decision TEXT NOT NULL,
    is_absolute INTEGER NOT NULL DEFAULT 0 CHECK (is_absolute IN (0, 1)),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    managed_by TEXT,
    CONSTRAINT action_assignment_rules_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES tenants(id) ON DELETE CASCADE,
    CONSTRAINT action_assignment_rules_decision_check CHECK ((decision IN ('allow', 'deny', 'require_override'))),
    CONSTRAINT action_assignment_rules_entity_kind_check CHECK ((entity_kind IN ('human', 'device', 'service', 'workload', 'application'))),
    CONSTRAINT action_assignment_rules_managed_by_check CHECK (((managed_by IS NULL) OR (managed_by IN ('config', 'appspec')))),
    CONSTRAINT action_assignment_rules_object_kind_check CHECK ((object_kind IN ('entity', 'resource', 'group', 'tenant', 'role', 'policy', 'credential', 'audit_log', 'signing_key', 'api_endpoint')))
);

CREATE INDEX idx_aar_lookup ON action_assignment_rules (entity_kind, action_name, object_kind);
CREATE INDEX idx_aar_tenant ON action_assignment_rules (tenant_id);
CREATE UNIQUE INDEX idx_aar_unique_rule ON action_assignment_rules (COALESCE(tenant_id, x'00000000000000000000000000000000'), entity_kind, action_name, object_kind, COALESCE(object_type, ''));

DROP TABLE actions;
CREATE TABLE actions (
    id BLOB PRIMARY KEY NOT NULL DEFAULT (unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6)))),
    name TEXT NOT NULL,
    description TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    managed_by TEXT,
    CONSTRAINT actions_name_key UNIQUE (name),
    CONSTRAINT actions_managed_by_check CHECK (((managed_by IS NULL) OR (managed_by IN ('config', 'appspec'))))
);

-- Recreate the 3 views dropped above.

CREATE VIEW groups AS
SELECT id, name, tenant_id, 'object' AS group_type, description, status, attributes, deleted_at, deleted_by, created_at, updated_at, managed_by
FROM object_groups
UNION ALL
SELECT id, name, tenant_id, 'principal' AS group_type, description, status, attributes, deleted_at, deleted_by, created_at, updated_at, managed_by
FROM principal_groups;

CREATE VIEW permission_block_scopes AS
SELECT id AS permission_block_id,
       CASE
        WHEN scope_mode = 'group_direct_objects' THEN 'group_object_type'
        WHEN scope_mode = 'group_descendant_objects' THEN 'group_tree_object_type'
        WHEN scope_mode = 'group_child_groups' THEN 'group_child_kind'
        WHEN scope_mode = 'group_descendant_groups' THEN 'group_descendant_kind'
        ELSE scope_mode
    END AS scope_kind,
       CASE
        WHEN scope_mode = 'platform' THEN NULL
        WHEN scope_mode = 'tenant' THEN CASE WHEN tenant_id IS NULL THEN NULL ELSE substr(lower(hex(tenant_id)), 1, 8) || '-' || substr(lower(hex(tenant_id)), 9, 4) || '-' || substr(lower(hex(tenant_id)), 13, 4) || '-' || substr(lower(hex(tenant_id)), 17, 4) || '-' || substr(lower(hex(tenant_id)), 21, 12) END
        WHEN scope_mode = 'object_kind' THEN object_kind
        WHEN scope_mode = 'object_type' THEN object_type
        WHEN scope_mode = 'object' THEN CASE WHEN object_id IS NULL THEN NULL ELSE substr(lower(hex(object_id)), 1, 8) || '-' || substr(lower(hex(object_id)), 9, 4) || '-' || substr(lower(hex(object_id)), 13, 4) || '-' || substr(lower(hex(object_id)), 17, 4) || '-' || substr(lower(hex(object_id)), 21, 12) END
        WHEN scope_mode = 'group' THEN CASE WHEN group_id IS NULL THEN NULL ELSE substr(lower(hex(group_id)), 1, 8) || '-' || substr(lower(hex(group_id)), 9, 4) || '-' || substr(lower(hex(group_id)), 13, 4) || '-' || substr(lower(hex(group_id)), 17, 4) || '-' || substr(lower(hex(group_id)), 21, 12) END || ':group'
        WHEN scope_mode IN ('group_direct_objects', 'group_descendant_objects') THEN CASE WHEN group_id IS NULL THEN NULL ELSE substr(lower(hex(group_id)), 1, 8) || '-' || substr(lower(hex(group_id)), 9, 4) || '-' || substr(lower(hex(group_id)), 13, 4) || '-' || substr(lower(hex(group_id)), 17, 4) || '-' || substr(lower(hex(group_id)), 21, 12) END || ':' || object_type
        WHEN scope_mode IN ('group_child_groups', 'group_descendant_groups') THEN CASE WHEN group_id IS NULL THEN NULL ELSE substr(lower(hex(group_id)), 1, 8) || '-' || substr(lower(hex(group_id)), 9, 4) || '-' || substr(lower(hex(group_id)), 13, 4) || '-' || substr(lower(hex(group_id)), 17, 4) || '-' || substr(lower(hex(group_id)), 21, 12) END || ':group'
        WHEN scope_mode = 'owner' THEN COALESCE(object_type, object_kind)
        ELSE NULL
    END AS scope_ref
FROM permission_blocks;

CREATE VIEW effective_access_edges AS
SELECT dp.id AS id,
       dp.tenant_id AS tenant_id,
       dp.subject_kind AS subject_kind,
       dp.subject_id AS subject_id,
       'capability' AS grant_kind,
       pba.action_id AS grant_id,
       CASE
        WHEN pb.scope_mode = 'group_direct_objects' THEN 'group_object_type'
        WHEN pb.scope_mode = 'group_descendant_objects' THEN 'group_tree_object_type'
        WHEN pb.scope_mode = 'group_child_groups' THEN 'group_child_kind'
        WHEN pb.scope_mode = 'group_descendant_groups' THEN 'group_descendant_kind'
        ELSE pb.scope_mode
    END AS scope_kind,
       CASE
        WHEN pb.scope_mode = 'platform' THEN NULL
        WHEN pb.scope_mode = 'tenant' THEN CASE WHEN pb.tenant_id IS NULL THEN NULL ELSE substr(lower(hex(pb.tenant_id)), 1, 8) || '-' || substr(lower(hex(pb.tenant_id)), 9, 4) || '-' || substr(lower(hex(pb.tenant_id)), 13, 4) || '-' || substr(lower(hex(pb.tenant_id)), 17, 4) || '-' || substr(lower(hex(pb.tenant_id)), 21, 12) END
        WHEN pb.scope_mode = 'object_kind' THEN pb.object_kind
        WHEN pb.scope_mode = 'object_type' THEN pb.object_type
        WHEN pb.scope_mode = 'object' THEN CASE WHEN pb.object_id IS NULL THEN NULL ELSE substr(lower(hex(pb.object_id)), 1, 8) || '-' || substr(lower(hex(pb.object_id)), 9, 4) || '-' || substr(lower(hex(pb.object_id)), 13, 4) || '-' || substr(lower(hex(pb.object_id)), 17, 4) || '-' || substr(lower(hex(pb.object_id)), 21, 12) END
        WHEN pb.scope_mode = 'group' THEN CASE WHEN pb.group_id IS NULL THEN NULL ELSE substr(lower(hex(pb.group_id)), 1, 8) || '-' || substr(lower(hex(pb.group_id)), 9, 4) || '-' || substr(lower(hex(pb.group_id)), 13, 4) || '-' || substr(lower(hex(pb.group_id)), 17, 4) || '-' || substr(lower(hex(pb.group_id)), 21, 12) END || ':group'
        WHEN pb.scope_mode IN ('group_direct_objects', 'group_descendant_objects') THEN CASE WHEN pb.group_id IS NULL THEN NULL ELSE substr(lower(hex(pb.group_id)), 1, 8) || '-' || substr(lower(hex(pb.group_id)), 9, 4) || '-' || substr(lower(hex(pb.group_id)), 13, 4) || '-' || substr(lower(hex(pb.group_id)), 17, 4) || '-' || substr(lower(hex(pb.group_id)), 21, 12) END || ':' || pb.object_type
        WHEN pb.scope_mode IN ('group_child_groups', 'group_descendant_groups') THEN CASE WHEN pb.group_id IS NULL THEN NULL ELSE substr(lower(hex(pb.group_id)), 1, 8) || '-' || substr(lower(hex(pb.group_id)), 9, 4) || '-' || substr(lower(hex(pb.group_id)), 13, 4) || '-' || substr(lower(hex(pb.group_id)), 17, 4) || '-' || substr(lower(hex(pb.group_id)), 21, 12) END || ':group'
        WHEN pb.scope_mode = 'owner' THEN COALESCE(pb.object_type, pb.object_kind)
        ELSE NULL
    END AS scope_ref,
       pb.effect AS effect,
       pb.conditions AS conditions,
       dp.created_at AS created_at
FROM direct_policies dp
JOIN permission_blocks pb ON pb.id = dp.permission_block_id
JOIN permission_block_actions pba ON pba.permission_block_id = pb.id
UNION ALL
SELECT ra.id,
       ra.tenant_id,
       ra.subject_kind,
       ra.subject_id,
       'role',
       ra.role_id,
       CASE WHEN ra.tenant_id IS NULL THEN 'platform' ELSE 'tenant' END,
       CASE WHEN ra.tenant_id IS NULL THEN NULL ELSE substr(lower(hex(ra.tenant_id)), 1, 8) || '-' || substr(lower(hex(ra.tenant_id)), 9, 4) || '-' || substr(lower(hex(ra.tenant_id)), 13, 4) || '-' || substr(lower(hex(ra.tenant_id)), 17, 4) || '-' || substr(lower(hex(ra.tenant_id)), 21, 12) END,
       'allow',
       '{}',
       ra.created_at
FROM role_assignments ra
JOIN roles r ON r.id = ra.role_id AND r.deleted_at IS NULL;

-- Recreate all 10 triggers on `object_groups`, `roles`, and `role_assignments` BEFORE restoring rows
-- so `register_protected_object_id_*` repopulates `protected_object_ids` on insert.

CREATE TRIGGER register_protected_object_id_object_groups AFTER INSERT ON object_groups FOR EACH ROW
BEGIN
    INSERT INTO protected_object_ids (id, object_kind, source_table)
    VALUES (NEW.id, 'group', 'object_groups');
END;

CREATE TRIGGER reject_protected_object_id_update_object_groups BEFORE UPDATE OF id ON object_groups FOR EACH ROW
WHEN OLD.id IS NOT NEW.id
BEGIN
    SELECT RAISE(ABORT, 'object_groups.id is immutable once registered');
END;

CREATE TRIGGER unregister_protected_object_id_object_groups AFTER DELETE ON object_groups FOR EACH ROW
BEGIN
    DELETE FROM protected_object_ids
    WHERE id = OLD.id AND source_table = 'object_groups';
END;

CREATE TRIGGER register_protected_object_id_role_assignments AFTER INSERT ON role_assignments FOR EACH ROW
BEGIN
    INSERT INTO protected_object_ids (id, object_kind, source_table)
    VALUES (NEW.id, 'policy', 'role_assignments');
END;

CREATE TRIGGER reject_protected_object_id_update_role_assignments BEFORE UPDATE OF id ON role_assignments FOR EACH ROW
WHEN OLD.id IS NOT NEW.id
BEGIN
    SELECT RAISE(ABORT, 'role_assignments.id is immutable once registered');
END;

CREATE TRIGGER unregister_protected_object_id_role_assignments AFTER DELETE ON role_assignments FOR EACH ROW
BEGIN
    DELETE FROM protected_object_ids
    WHERE id = OLD.id AND source_table = 'role_assignments';
END;

CREATE TRIGGER register_protected_object_id_roles AFTER INSERT ON roles FOR EACH ROW
BEGIN
    INSERT INTO protected_object_ids (id, object_kind, source_table)
    VALUES (NEW.id, 'role', 'roles');
END;

CREATE TRIGGER reject_protected_object_id_update_roles BEFORE UPDATE OF id ON roles FOR EACH ROW
WHEN OLD.id IS NOT NEW.id
BEGIN
    SELECT RAISE(ABORT, 'roles.id is immutable once registered');
END;

CREATE TRIGGER unregister_protected_object_id_roles AFTER DELETE ON roles FOR EACH ROW
BEGIN
    DELETE FROM protected_object_ids
    WHERE id = OLD.id AND source_table = 'roles';
END;

CREATE TRIGGER trg_role_assignments_purge_object_blocks AFTER DELETE ON role_assignments FOR EACH ROW
BEGIN
    DELETE FROM permission_blocks WHERE object_id = OLD.id;
END;

-- Restore rows in parent-first order.

INSERT INTO actions (id, name, description, created_at, updated_at, managed_by)
SELECT id, name, description, created_at, updated_at, managed_by
FROM _bak_actions;

INSERT INTO action_assignment_rules (
    id, tenant_id, entity_kind, action_name, object_kind, object_type, decision, is_absolute, created_at, managed_by
)
SELECT id, tenant_id, entity_kind, action_name, object_kind, object_type, decision, is_absolute, created_at, managed_by
FROM _bak_aar;

INSERT INTO action_applicability (action_id, object_kind, object_type, created_at, managed_by)
SELECT action_id, object_kind, object_type, created_at, managed_by
FROM _bak_aa;

INSERT INTO object_groups (
    id, name, tenant_id, description, status, attributes, deleted_at, deleted_by, created_at, updated_at, managed_by
)
SELECT id, name, tenant_id, description, status, attributes, deleted_at, deleted_by, created_at, updated_at, managed_by
FROM _bak_og;

INSERT INTO roles (id, name, tenant_id, description, deleted_at, deleted_by, created_at, updated_at, managed_by)
SELECT id, name, tenant_id, description, deleted_at, deleted_by, created_at, updated_at, managed_by
FROM _bak_roles;

INSERT INTO permission_blocks (
    id, tenant_id, scope_mode, object_kind, object_type, object_id, group_id,
    effect, conditions, created_at, updated_at, managed_by
)
SELECT id, tenant_id, scope_mode, object_kind, object_type, object_id, group_id,
       effect, conditions, created_at, updated_at, managed_by
FROM _bak_pb;

INSERT INTO object_group_entities (group_id, entity_id, tenant_id, created_at, updated_at)
SELECT group_id, entity_id, tenant_id, created_at, updated_at
FROM _bak_oge;

INSERT INTO object_group_resources (group_id, resource_id, tenant_id, created_at, updated_at)
SELECT group_id, resource_id, tenant_id, created_at, updated_at
FROM _bak_ogr;

INSERT INTO object_group_hierarchy (parent_id, child_id, tenant_id, created_at, updated_at)
SELECT parent_id, child_id, tenant_id, created_at, updated_at
FROM _bak_ogh;

INSERT INTO permission_block_actions (permission_block_id, action_id)
SELECT permission_block_id, action_id
FROM _bak_pba;

INSERT INTO role_permission_blocks (role_id, permission_block_id, created_at)
SELECT role_id, permission_block_id, created_at
FROM _bak_rpb;

INSERT INTO role_assignments (id, tenant_id, subject_kind, subject_id, role_id, created_at, managed_by)
SELECT id, tenant_id, subject_kind, subject_id, role_id, created_at, managed_by
FROM _bak_ra;

INSERT INTO direct_policies (id, tenant_id, subject_kind, subject_id, permission_block_id, created_at, managed_by)
SELECT id, tenant_id, subject_kind, subject_id, permission_block_id, created_at, managed_by
FROM _bak_dp;

INSERT INTO credential_permission_limit_actions (limit_id, action_id)
SELECT limit_id, action_id
FROM _bak_cpla;

INSERT INTO tenant_admin_default_actions (action_id)
SELECT action_id
FROM _bak_tada;

UPDATE tenant_invitations
SET role_id = (SELECT b.role_id FROM _bak_ti_roles b WHERE b.id = tenant_invitations.id)
WHERE id IN (SELECT id FROM _bak_ti_roles);

DROP TABLE _bak_ti_roles;
DROP TABLE _bak_tada;
DROP TABLE _bak_cpla;
DROP TABLE _bak_ra;
DROP TABLE _bak_roles;
DROP TABLE _bak_dp;
DROP TABLE _bak_rpb;
DROP TABLE _bak_pba;
DROP TABLE _bak_pb;
DROP TABLE _bak_ogr;
DROP TABLE _bak_ogh;
DROP TABLE _bak_oge;
DROP TABLE _bak_og;
DROP TABLE _bak_aar;
DROP TABLE _bak_aa;
DROP TABLE _bak_actions;

-- 3. Core AppSpec tables and indexes.

CREATE TABLE appspecs (
    app_id BLOB PRIMARY KEY NOT NULL,
    tenant_id BLOB REFERENCES tenants(id) ON DELETE CASCADE,
    app_key TEXT NOT NULL,
    environment TEXT NOT NULL CHECK (environment IN ('development', 'preview', 'staging', 'production')),
    current_revision INTEGER NOT NULL DEFAULT 0,
    current_spec TEXT NOT NULL CHECK (json_valid(current_spec)),
    spec_sha256 TEXT NOT NULL,
    managed_objects TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(managed_objects)),
    created_by BLOB REFERENCES entities(id) ON DELETE SET NULL,
    updated_by BLOB REFERENCES entities(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z')
);

CREATE UNIQUE INDEX idx_appspecs_tenant ON appspecs (tenant_id) WHERE tenant_id IS NOT NULL;
CREATE UNIQUE INDEX idx_appspecs_platform ON appspecs ((1)) WHERE tenant_id IS NULL;

CREATE TABLE appspec_revisions (
    id BLOB PRIMARY KEY NOT NULL DEFAULT (unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6)))),
    app_id BLOB NOT NULL REFERENCES appspecs(app_id) ON DELETE CASCADE,
    revision INTEGER NOT NULL,
    request_id BLOB NOT NULL,
    spec TEXT NOT NULL CHECK (json_valid(spec)),
    spec_sha256 TEXT NOT NULL,
    plan_summary TEXT NOT NULL CHECK (json_valid(plan_summary)),
    applied_by BLOB REFERENCES entities(id) ON DELETE SET NULL,
    applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    UNIQUE (app_id, revision)
);

CREATE TABLE appspec_receipts (
    actor_id BLOB NOT NULL,
    request_id BLOB NOT NULL,
    app_id BLOB NOT NULL,
    request_sha256 TEXT NOT NULL,
    response TEXT NOT NULL CHECK (json_valid(response)),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    PRIMARY KEY (actor_id, request_id)
);

CREATE INDEX idx_appspec_receipts_created ON appspec_receipts (created_at);

CREATE TABLE tenant_default_member_roles (
    tenant_id BLOB NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    role_id BLOB NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
    managed_by TEXT CHECK (managed_by IS NULL OR managed_by IN ('config', 'appspec')),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    PRIMARY KEY (tenant_id, role_id)
);

CREATE INDEX idx_tenant_default_member_roles_role ON tenant_default_member_roles (role_id);

-- 4. Seed AppSpec capability actions and tenant applicability.
--    Deliberately excluded from `tenant_admin_default_actions`.

INSERT OR IGNORE INTO actions (id, name, description, created_at, updated_at, managed_by) VALUES
    (x'80f09c2aa12f438d93d7466d584d6f86', 'appspec.read', 'Read AppSpec state and revisions', (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'), (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'), NULL),
    (x'dd91e65803d842a89499e48035597579', 'appspec.plan', 'Plan / dry-run an AppSpec change', (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'), (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'), NULL),
    (x'8c8939b5e883470ca1590022632ca51e', 'appspec.apply', 'Apply an AppSpec change', (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'), (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'), NULL);

INSERT OR IGNORE INTO action_applicability (action_id, object_kind, object_type)
SELECT id, 'tenant', NULL
FROM actions
WHERE name IN ('appspec.read', 'appspec.plan', 'appspec.apply');
