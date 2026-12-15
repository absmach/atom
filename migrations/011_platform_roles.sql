-- Platform roles: roles a caller holds outside any tenant (`atom-admin`),
-- which the app's rules name as `context.platform_roles`. They were role
-- assignments outside any tenant, to a caller or a group of callers; they are
-- a table of their own, each held by a caller. Group holders are expanded to
-- their members, members of descendant groups included, as Atom's engine read
-- them.

CREATE TABLE platform_roles (
    principal_id UUID        NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    role         TEXT        NOT NULL CHECK (role ~ '^[a-z][a-z0-9_-]*$'),
    managed_by   TEXT        CHECK (managed_by IS NULL OR managed_by = 'config'),
    created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (principal_id, role)
);

INSERT INTO platform_roles (principal_id, role, managed_by)
WITH RECURSIVE below(group_id, top) AS (
    SELECT g.id, g.id FROM principal_groups g WHERE g.deleted_at IS NULL AND g.status = 'active'
    UNION
    SELECT h.child_id, b.top FROM principal_group_hierarchy h JOIN below b ON b.group_id = h.parent_id
)
SELECT DISTINCT p.id, r.name, ra.managed_by
FROM role_assignments ra
JOIN roles r ON r.id = ra.role_id AND r.deleted_at IS NULL
JOIN principals p ON (ra.subject_kind = 'entity' AND p.id = ra.subject_id)
    OR (ra.subject_kind = 'group' AND p.id IN (
        SELECT m.entity_id FROM principal_group_members m
        JOIN below b ON b.group_id = m.group_id
        WHERE b.top = ra.subject_id))
WHERE ra.tenant_id IS NULL
  AND r.name ~ '^[a-z][a-z0-9_-]*$'
ON CONFLICT DO NOTHING;
