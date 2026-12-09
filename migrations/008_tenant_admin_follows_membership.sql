-- A tenant's administrators, in one place.
--
-- Neutron apps read a tenant's administrators from the `admin` role on the
-- membership. Atom's own decision engine reads them from an assignment of the
-- tenant's system `tenant-admin` role. Until Atom decides through Neutron for
-- every kind of object, these triggers keep the two in step, in both
-- directions: whichever is written, the other follows. The backfill below
-- brings what is already there into step first.
--
-- Group subjects keep their role assignments as they are: a membership role
-- belongs to one caller.

-- The tenant's system administration role, when it has one.
CREATE FUNCTION tenant_admin_role(p_tenant UUID) RETURNS UUID
LANGUAGE sql STABLE AS $$
    SELECT id FROM roles
    WHERE tenant_id = p_tenant
      AND managed_by = 'system:tenant-admin'
      AND deleted_at IS NULL
    ORDER BY created_at, id
    LIMIT 1
$$;

-- Backfill: an assignment of a tenant's admin role to a caller makes it an
-- admin member...
INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles)
SELECT ra.tenant_id, p.kind, p.id, ARRAY['admin']
FROM role_assignments ra
JOIN principals p ON p.id = ra.subject_id
WHERE ra.subject_kind = 'entity'
  AND ra.tenant_id IS NOT NULL
  AND ra.role_id = tenant_admin_role(ra.tenant_id)
ON CONFLICT (tenant_id, principal_id) DO UPDATE
    SET roles = array_append(tenant_memberships.roles, 'admin')
    WHERE NOT 'admin' = ANY (tenant_memberships.roles);

-- ...and an admin member holds the assignment.
INSERT INTO role_assignments (tenant_id, subject_kind, subject_id, role_id)
SELECT m.tenant_id, 'entity', m.principal_id, tenant_admin_role(m.tenant_id)
FROM tenant_memberships m
WHERE 'admin' = ANY (m.roles)
  AND tenant_admin_role(m.tenant_id) IS NOT NULL
  AND NOT EXISTS (
      SELECT 1 FROM role_assignments ra
      WHERE ra.role_id = tenant_admin_role(m.tenant_id)
        AND ra.subject_kind = 'entity'
        AND ra.subject_id = m.principal_id
  );

-- One side's trigger writes the other side: the flag keeps that write from
-- bouncing back.
CREATE FUNCTION tenant_admin_syncing() RETURNS BOOLEAN
LANGUAGE sql STABLE AS $$
    SELECT coalesce(current_setting('atom.tenant_admin_sync', true), '') = 'on'
$$;

-- The membership changed: hold the admin role's assignment exactly while the
-- membership carries `admin`.
CREATE FUNCTION tenant_admin_from_membership() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    was BOOLEAN := TG_OP <> 'INSERT' AND 'admin' = ANY (OLD.roles);
    is_now BOOLEAN := TG_OP <> 'DELETE' AND 'admin' = ANY (NEW.roles);
    tenant UUID := CASE WHEN TG_OP = 'DELETE' THEN OLD.tenant_id ELSE NEW.tenant_id END;
    who UUID := CASE WHEN TG_OP = 'DELETE' THEN OLD.principal_id ELSE NEW.principal_id END;
    admin_role UUID;
BEGIN
    IF tenant_admin_syncing() OR was = is_now THEN
        RETURN NULL;
    END IF;
    admin_role := tenant_admin_role(tenant);
    IF admin_role IS NULL THEN
        RETURN NULL;
    END IF;
    PERFORM set_config('atom.tenant_admin_sync', 'on', true);
    IF is_now THEN
        INSERT INTO role_assignments (tenant_id, subject_kind, subject_id, role_id)
        SELECT tenant, 'entity', who, admin_role
        WHERE NOT EXISTS (
            SELECT 1 FROM role_assignments
            WHERE role_id = admin_role AND subject_kind = 'entity' AND subject_id = who
        );
    ELSE
        DELETE FROM role_assignments
        WHERE role_id = admin_role AND subject_kind = 'entity' AND subject_id = who;
    END IF;
    PERFORM set_config('atom.tenant_admin_sync', 'off', true);
    RETURN NULL;
END
$$;

CREATE TRIGGER tenant_admin_from_membership
AFTER INSERT OR DELETE OR UPDATE OF roles ON tenant_memberships
FOR EACH ROW EXECUTE FUNCTION tenant_admin_from_membership();

-- The admin role was assigned to, or taken from, a caller: the membership
-- carries `admin` exactly while it holds the assignment. Assigning it to a
-- caller who is not a member yet makes it one.
CREATE FUNCTION tenant_admin_from_assignment() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    a role_assignments%ROWTYPE;
BEGIN
    IF TG_OP = 'DELETE' THEN
        a := OLD;
    ELSE
        a := NEW;
    END IF;
    IF tenant_admin_syncing()
       OR a.subject_kind <> 'entity'
       OR a.tenant_id IS NULL
       OR a.role_id IS DISTINCT FROM tenant_admin_role(a.tenant_id) THEN
        RETURN NULL;
    END IF;
    PERFORM set_config('atom.tenant_admin_sync', 'on', true);
    IF TG_OP = 'INSERT' THEN
        INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles)
        SELECT a.tenant_id, p.kind, p.id, ARRAY['admin'] FROM principals p WHERE p.id = a.subject_id
        ON CONFLICT (tenant_id, principal_id) DO UPDATE
            SET roles = array_append(tenant_memberships.roles, 'admin')
            WHERE NOT 'admin' = ANY (tenant_memberships.roles);
    ELSIF NOT EXISTS (
        -- Another assignment of the same role still makes it an admin.
        SELECT 1 FROM role_assignments
        WHERE role_id = a.role_id AND subject_kind = 'entity' AND subject_id = a.subject_id AND id <> a.id
    ) THEN
        UPDATE tenant_memberships
        SET roles = array_remove(roles, 'admin')
        WHERE tenant_id = a.tenant_id AND principal_id = a.subject_id;
    END IF;
    PERFORM set_config('atom.tenant_admin_sync', 'off', true);
    RETURN NULL;
END
$$;

CREATE TRIGGER tenant_admin_from_assignment
AFTER INSERT OR DELETE ON role_assignments
FOR EACH ROW EXECUTE FUNCTION tenant_admin_from_assignment();
