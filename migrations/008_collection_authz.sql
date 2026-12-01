-- Collection-scoped resource creation, owner-scoped permission blocks/listings,
-- and active-pending partial unique indexes for tenant invitations (#121).

-- 1. Enable `create` on `resource` (and therefore any `resource:<kind>` type).
INSERT INTO action_applicability (action_id, object_kind, object_type)
SELECT id, 'resource', NULL
FROM actions
WHERE name = 'create'
ON CONFLICT DO NOTHING;

-- 2. Allow `scope_mode = 'owner'` on `permission_blocks`, optionally narrowed by
--    `tenant_id`, `object_kind = 'resource'`, and `object_type = 'resource:<kind>'`.
DO $$
DECLARE
    constraint_name TEXT;
BEGIN
    SELECT conname
    INTO constraint_name
    FROM pg_constraint
    WHERE conrelid = 'permission_blocks'::regclass
      AND contype = 'c'
      AND pg_get_constraintdef(oid) LIKE '%scope_mode IN%'
    LIMIT 1;

    IF constraint_name IS NOT NULL THEN
        EXECUTE format('ALTER TABLE permission_blocks DROP CONSTRAINT %I', constraint_name);
    END IF;
END $$;

ALTER TABLE permission_blocks
    DROP CONSTRAINT IF EXISTS permission_blocks_scope_mode_check,
    ADD CONSTRAINT permission_blocks_scope_mode_check
    CHECK (scope_mode IN (
        'platform', 'tenant', 'object_kind', 'object_type', 'object',
        'group', 'group_direct_objects', 'group_descendant_objects',
        'group_child_groups', 'group_descendant_groups', 'owner'
    ));

ALTER TABLE permission_blocks
    DROP CONSTRAINT IF EXISTS permission_blocks_scope_shape,
    ADD CONSTRAINT permission_blocks_scope_shape
    CHECK (
        (scope_mode = 'platform' AND tenant_id IS NULL AND object_id IS NULL AND object_kind IS NULL AND object_type IS NULL AND group_id IS NULL)
        OR (scope_mode = 'tenant' AND tenant_id IS NOT NULL AND object_id IS NULL AND object_kind IS NULL AND object_type IS NULL AND group_id IS NULL)
        OR (scope_mode = 'object_kind' AND object_kind IS NOT NULL AND object_id IS NULL AND object_type IS NULL AND group_id IS NULL)
        OR (scope_mode = 'object_type' AND object_kind IS NOT NULL AND object_type IS NOT NULL AND object_id IS NULL AND group_id IS NULL)
        OR (scope_mode = 'object' AND object_id IS NOT NULL AND group_id IS NULL)
        OR (scope_mode = 'group' AND tenant_id IS NOT NULL AND group_id IS NOT NULL AND object_id IS NULL AND object_kind IS NULL AND object_type IS NULL)
        OR (scope_mode IN ('group_direct_objects', 'group_descendant_objects') AND tenant_id IS NOT NULL AND group_id IS NOT NULL AND object_kind IN ('entity', 'resource') AND object_id IS NULL)
        OR (scope_mode IN ('group_child_groups', 'group_descendant_groups') AND tenant_id IS NOT NULL AND group_id IS NOT NULL AND object_id IS NULL AND object_kind IS NULL AND object_type IS NULL)
        OR (scope_mode = 'owner' AND object_id IS NULL AND group_id IS NULL AND (object_kind IS NULL OR object_kind = 'resource') AND (object_type IS NULL OR object_kind IS NOT NULL))
    );

-- 3. Map `scope_mode = 'owner'` in `permission_block_scopes` and `effective_access_edges`.
CREATE OR REPLACE VIEW permission_block_scopes AS
SELECT
    pb.id AS permission_block_id,
    CASE
        WHEN pb.scope_mode = 'group_direct_objects' THEN 'group_object_type'
        WHEN pb.scope_mode = 'group_descendant_objects' THEN 'group_tree_object_type'
        WHEN pb.scope_mode = 'group_child_groups' THEN 'group_child_kind'
        WHEN pb.scope_mode = 'group_descendant_groups' THEN 'group_descendant_kind'
        ELSE pb.scope_mode
    END AS scope_kind,
    CASE
        WHEN pb.scope_mode = 'platform' THEN NULL
        WHEN pb.scope_mode = 'tenant' THEN pb.tenant_id::text
        WHEN pb.scope_mode = 'object_kind' THEN pb.object_kind
        WHEN pb.scope_mode = 'object_type' THEN pb.object_type
        WHEN pb.scope_mode = 'object' THEN pb.object_id::text
        WHEN pb.scope_mode = 'group' THEN pb.group_id::text || ':group'
        WHEN pb.scope_mode IN ('group_direct_objects', 'group_descendant_objects') THEN pb.group_id::text || ':' || pb.object_type
        WHEN pb.scope_mode IN ('group_child_groups', 'group_descendant_groups') THEN pb.group_id::text || ':group'
        WHEN pb.scope_mode = 'owner' THEN COALESCE(pb.object_type, pb.object_kind)
    END AS scope_ref
FROM permission_blocks pb;

CREATE OR REPLACE FUNCTION effective_access_edges()
RETURNS TABLE(
    id UUID,
    tenant_id UUID,
    subject_kind TEXT,
    subject_id UUID,
    grant_kind TEXT,
    grant_id UUID,
    scope_kind TEXT,
    scope_ref TEXT,
    effect TEXT,
    conditions JSONB,
    created_at TIMESTAMPTZ
)
LANGUAGE sql
STABLE
AS $$
SELECT
    dp.id,
    dp.tenant_id,
    dp.subject_kind,
    dp.subject_id,
    'capability'::text AS grant_kind,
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
        WHEN pb.scope_mode = 'tenant' THEN pb.tenant_id::text
        WHEN pb.scope_mode = 'object_kind' THEN pb.object_kind
        WHEN pb.scope_mode = 'object_type' THEN pb.object_type
        WHEN pb.scope_mode = 'object' THEN pb.object_id::text
        WHEN pb.scope_mode = 'group' THEN pb.group_id::text || ':group'
        WHEN pb.scope_mode IN ('group_direct_objects', 'group_descendant_objects') THEN pb.group_id::text || ':' || pb.object_type
        WHEN pb.scope_mode IN ('group_child_groups', 'group_descendant_groups') THEN pb.group_id::text || ':group'
        WHEN pb.scope_mode = 'owner' THEN COALESCE(pb.object_type, pb.object_kind)
    END AS scope_ref,
    pb.effect,
    pb.conditions,
    dp.created_at
FROM direct_policies dp
JOIN permission_blocks pb ON pb.id = dp.permission_block_id
JOIN permission_block_actions pba ON pba.permission_block_id = pb.id
UNION ALL
SELECT
    ra.id,
    ra.tenant_id,
    ra.subject_kind,
    ra.subject_id,
    'role'::text AS grant_kind,
    ra.role_id AS grant_id,
    CASE WHEN ra.tenant_id IS NULL THEN 'platform' ELSE 'tenant' END AS scope_kind,
    ra.tenant_id::text AS scope_ref,
    'allow'::text AS effect,
    '{}'::jsonb AS conditions,
    ra.created_at
FROM role_assignments ra
JOIN roles r ON r.id = ra.role_id AND r.deleted_at IS NULL;
$$;

-- 4. Extend `grant_scope_matches` to evaluate `scope_kind = 'owner'` against
--    `(p_target_owner_id, p_caller_entity_id)`. Defaults preserve existing 8-arg
--    callers (e.g., tenant visibility queries, which have no owner_id).
DROP FUNCTION grant_scope_matches(TEXT, TEXT, TEXT, TEXT, UUID, UUID, UUID[], UUID[]);

CREATE FUNCTION grant_scope_matches(
    p_scope_kind       TEXT,
    p_scope_ref        TEXT,
    p_coarse_kind      TEXT,
    p_sub_kind         TEXT,
    p_object_id        UUID,
    p_object_tenant    UUID,
    p_parent_groups    UUID[],
    p_ancestors        UUID[],
    p_target_owner_id  UUID DEFAULT NULL,
    p_caller_entity_id UUID DEFAULT NULL
)
RETURNS BOOLEAN
LANGUAGE sql
IMMUTABLE
AS $$
    SELECT CASE p_scope_kind
        WHEN 'platform' THEN TRUE
        WHEN 'tenant' THEN p_object_tenant IS NOT NULL AND p_scope_ref = p_object_tenant::text
        WHEN 'object_kind' THEN p_scope_ref = p_coarse_kind
        WHEN 'object_type' THEN p_scope_ref = p_coarse_kind || ':' || p_sub_kind
        WHEN 'object' THEN p_scope_ref = p_object_id::text
        WHEN 'owner' THEN
            p_caller_entity_id IS NOT NULL
            AND p_target_owner_id IS NOT NULL
            AND p_target_owner_id = p_caller_entity_id
            AND (
                p_scope_ref IS NULL
                OR p_scope_ref = p_coarse_kind
                OR p_scope_ref = p_coarse_kind || ':' || p_sub_kind
            )
        WHEN 'group_object_type' THEN
            substr(p_scope_ref, strpos(p_scope_ref, ':') + 1) = p_coarse_kind || ':' || p_sub_kind
            AND split_part(p_scope_ref, ':', 1)::uuid = ANY(p_parent_groups)
        WHEN 'group_tree_object_type' THEN
            substr(p_scope_ref, strpos(p_scope_ref, ':') + 1) = p_coarse_kind || ':' || p_sub_kind
            AND split_part(p_scope_ref, ':', 1)::uuid = ANY(p_ancestors)
        WHEN 'group_child_kind' THEN
            p_coarse_kind = 'group'
            AND split_part(p_scope_ref, ':', 2) = 'group'
            AND split_part(p_scope_ref, ':', 1)::uuid = ANY(p_parent_groups)
        WHEN 'group_descendant_kind' THEN
            p_coarse_kind = 'group'
            AND split_part(p_scope_ref, ':', 2) = 'group'
            AND (
                split_part(p_scope_ref, ':', 1)::uuid = ANY(p_parent_groups)
                OR split_part(p_scope_ref, ':', 1)::uuid = ANY(p_ancestors)
            )
        ELSE FALSE
    END
$$;

-- 5. Restrict tenant invitation uniqueness to pending invitations so terminal
--    (accepted/rejected/revoked) rows keep their history without blocking
--    fresh invitations (#121).
DROP INDEX idx_tenant_invitations_tenant_invitee_user;
CREATE UNIQUE INDEX idx_tenant_invitations_tenant_invitee_user
    ON tenant_invitations(tenant_id, invitee_user_id)
    WHERE invitee_user_id IS NOT NULL
      AND accepted_at IS NULL
      AND rejected_at IS NULL
      AND revoked_at IS NULL;

DROP INDEX idx_tenant_invitations_tenant_invitee_email;
CREATE UNIQUE INDEX idx_tenant_invitations_tenant_invitee_email
    ON tenant_invitations(tenant_id, lower(invitee_email))
    WHERE invitee_email IS NOT NULL
      AND accepted_at IS NULL
      AND rejected_at IS NULL
      AND revoked_at IS NULL;

-- 6. Narrow the seeded `domain-creator` permission block to `object_kind = 'tenant'`.
--    Enabling `create` on `resource` above would otherwise let a platform-scoped
--    `create` grant on `authenticated-users` create resources in every tenant.
UPDATE permission_blocks
SET scope_mode = 'object_kind',
    object_kind = 'tenant',
    updated_at = now()
WHERE id = '00000000-0000-0000-0000-000000000009'
  AND scope_mode = 'platform'
  AND tenant_id IS NULL
  AND object_kind IS NULL
  AND object_type IS NULL
  AND object_id IS NULL
  AND group_id IS NULL;
