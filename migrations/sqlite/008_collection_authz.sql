-- SQLite counterpart of migrations/008_collection_authz.sql.
-- Same applicability seed, `scope_mode = 'owner'` permission_blocks constraints/views,
-- and active-pending partial unique indexes for tenant_invitations (#121).

PRAGMA defer_foreign_keys = ON;

-- 1. Enable `create` on `resource` (and therefore any `resource:<kind>` type).
INSERT OR IGNORE INTO action_applicability (action_id, object_kind, object_type)
SELECT id, 'resource', NULL
FROM actions
WHERE name = 'create';

-- 2. Rebuild `permission_blocks` to allow `scope_mode = 'owner'`.
--    Snapshot parent and referencing child tables into TEMP tables before
--    deleting from `direct_policies` (whose triggers purge `object_id` blocks
--    and `protected_object_ids` registrations).
CREATE TEMP TABLE _bak_pb AS
SELECT id, tenant_id, scope_mode, object_kind, object_type, object_id, group_id,
       effect, conditions, created_at, updated_at, managed_by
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

DELETE FROM role_permission_blocks;
DELETE FROM permission_block_actions;
DELETE FROM direct_policies;

DROP VIEW permission_block_scopes;
DROP VIEW effective_access_edges;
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
    CONSTRAINT permission_blocks_managed_by_check CHECK (((managed_by IS NULL) OR (managed_by IN ('config', 'system:tenant-admin')))),
    CONSTRAINT permission_blocks_scope_mode_check CHECK ((scope_mode IN ('platform', 'tenant', 'object_kind', 'object_type', 'object', 'group', 'group_direct_objects', 'group_descendant_objects', 'group_child_groups', 'group_descendant_groups', 'owner'))),
    CONSTRAINT permission_blocks_scope_shape CHECK ((((scope_mode = 'platform') AND (tenant_id IS NULL) AND (object_id IS NULL) AND (object_kind IS NULL) AND (object_type IS NULL) AND (group_id IS NULL)) OR ((scope_mode = 'tenant') AND (tenant_id IS NOT NULL) AND (object_id IS NULL) AND (object_kind IS NULL) AND (object_type IS NULL) AND (group_id IS NULL)) OR ((scope_mode = 'object_kind') AND (object_kind IS NOT NULL) AND (object_id IS NULL) AND (object_type IS NULL) AND (group_id IS NULL)) OR ((scope_mode = 'object_type') AND (object_kind IS NOT NULL) AND (object_type IS NOT NULL) AND (object_id IS NULL) AND (group_id IS NULL)) OR ((scope_mode = 'object') AND (object_id IS NOT NULL) AND (group_id IS NULL)) OR ((scope_mode = 'group') AND (tenant_id IS NOT NULL) AND (group_id IS NOT NULL) AND (object_id IS NULL) AND (object_kind IS NULL) AND (object_type IS NULL)) OR ((scope_mode IN ('group_direct_objects', 'group_descendant_objects')) AND (tenant_id IS NOT NULL) AND (group_id IS NOT NULL) AND (object_kind IN ('entity', 'resource')) AND (object_id IS NULL)) OR ((scope_mode IN ('group_child_groups', 'group_descendant_groups')) AND (tenant_id IS NOT NULL) AND (group_id IS NOT NULL) AND (object_id IS NULL) AND (object_kind IS NULL) AND (object_type IS NULL)) OR ((scope_mode = 'owner') AND (object_id IS NULL) AND (group_id IS NULL) AND ((object_kind IS NULL) OR (object_kind = 'resource')) AND ((object_type IS NULL) OR (object_kind IS NOT NULL)))))
);

CREATE INDEX idx_permission_blocks_group ON permission_blocks (group_id);
CREATE INDEX idx_permission_blocks_object ON permission_blocks (object_id);
CREATE INDEX idx_permission_blocks_scope ON permission_blocks (scope_mode, object_kind, object_type);
CREATE INDEX idx_permission_blocks_tenant ON permission_blocks (tenant_id);

-- 3. Recreate `permission_block_scopes` and `effective_access_edges` with `'owner'`.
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

-- 4. Restore rows in parent-first order and clean up temporary snapshots.
INSERT INTO permission_blocks (
    id, tenant_id, scope_mode, object_kind, object_type, object_id, group_id,
    effect, conditions, created_at, updated_at, managed_by
)
SELECT id, tenant_id, scope_mode, object_kind, object_type, object_id, group_id,
       effect, conditions, created_at, updated_at, managed_by
FROM _bak_pb;

INSERT INTO permission_block_actions (permission_block_id, action_id)
SELECT permission_block_id, action_id
FROM _bak_pba;

INSERT INTO role_permission_blocks (role_id, permission_block_id, created_at)
SELECT role_id, permission_block_id, created_at
FROM _bak_rpb;

INSERT INTO direct_policies (
    id, tenant_id, subject_kind, subject_id, permission_block_id, created_at, managed_by
)
SELECT id, tenant_id, subject_kind, subject_id, permission_block_id, created_at, managed_by
FROM _bak_dp;

DROP TABLE _bak_dp;
DROP TABLE _bak_rpb;
DROP TABLE _bak_pba;
DROP TABLE _bak_pb;

-- 5. Restrict tenant invitation uniqueness to pending invitations (#121).
DROP INDEX idx_tenant_invitations_tenant_invitee_user;
CREATE UNIQUE INDEX idx_tenant_invitations_tenant_invitee_user
    ON tenant_invitations (tenant_id, invitee_user_id)
    WHERE (invitee_user_id IS NOT NULL)
      AND (accepted_at IS NULL)
      AND (rejected_at IS NULL)
      AND (revoked_at IS NULL);

DROP INDEX idx_tenant_invitations_tenant_invitee_email;
CREATE UNIQUE INDEX idx_tenant_invitations_tenant_invitee_email
    ON tenant_invitations (tenant_id, lower(invitee_email))
    WHERE (invitee_email IS NOT NULL)
      AND (accepted_at IS NULL)
      AND (rejected_at IS NULL)
      AND (revoked_at IS NULL);

-- 6. Narrow the seeded `domain-creator` permission block to `object_kind = 'tenant'`
--    (matching migrations/008_collection_authz.sql).
UPDATE permission_blocks
SET scope_mode = 'object_kind',
    object_kind = 'tenant',
    updated_at = (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z')
WHERE id = x'00000000000000000000000000000009'
  AND scope_mode = 'platform'
  AND tenant_id IS NULL
  AND object_kind IS NULL
  AND object_type IS NULL
  AND object_id IS NULL
  AND group_id IS NULL;
