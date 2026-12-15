-- SQLite counterpart of migrations/008_tenant_admin_follows_membership.sql: a
-- tenant's administrators are one fact. The app's membership role `admin`
-- and Atom's system `tenant-admin` role assignment follow each other, each
-- way, so Atom's engine and Proton see the same administrators. See the
-- PostgreSQL file for the reasoning. A tenant's admin role is its
-- `system:tenant-admin` role, the oldest if there were ever two. Every write
-- is guarded so the triggers settle after one round each way.

INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles)
SELECT ra.tenant_id, p.kind, p.id, '["admin"]'
FROM role_assignments ra
JOIN principals p ON p.id = ra.subject_id
WHERE ra.subject_kind = 'entity'
  AND ra.tenant_id IS NOT NULL
  AND ra.role_id = (
      SELECT r.id FROM roles r
      WHERE r.tenant_id = ra.tenant_id AND r.managed_by = 'system:tenant-admin' AND r.deleted_at IS NULL
      ORDER BY r.created_at, r.id LIMIT 1)
ON CONFLICT (tenant_id, principal_id) DO UPDATE
    SET roles = json_insert(tenant_memberships.roles, '$[#]', 'admin')
    WHERE NOT EXISTS (SELECT 1 FROM json_each(tenant_memberships.roles) WHERE value = 'admin');

INSERT INTO role_assignments (tenant_id, subject_kind, subject_id, role_id)
SELECT m.tenant_id, 'entity', m.principal_id, r.id
FROM tenant_memberships m
JOIN roles r ON r.id = (
    SELECT id FROM roles
    WHERE tenant_id = m.tenant_id AND managed_by = 'system:tenant-admin' AND deleted_at IS NULL
    ORDER BY created_at, id LIMIT 1)
WHERE EXISTS (SELECT 1 FROM json_each(m.roles) WHERE value = 'admin')
  AND NOT EXISTS (
      SELECT 1 FROM role_assignments ra
      WHERE ra.role_id = r.id AND ra.subject_kind = 'entity' AND ra.subject_id = m.principal_id);

-- A member gaining `admin` is assigned the tenant's admin role.
CREATE TRIGGER tenant_admin_from_membership_ins AFTER INSERT ON tenant_memberships FOR EACH ROW
WHEN EXISTS (SELECT 1 FROM json_each(NEW.roles) WHERE value = 'admin')
BEGIN
    INSERT INTO role_assignments (tenant_id, subject_kind, subject_id, role_id)
    SELECT NEW.tenant_id, 'entity', NEW.principal_id, r.id
    FROM roles r
    WHERE r.id = (
        SELECT id FROM roles
        WHERE tenant_id = NEW.tenant_id AND managed_by = 'system:tenant-admin' AND deleted_at IS NULL
        ORDER BY created_at, id LIMIT 1)
      AND NOT EXISTS (
          SELECT 1 FROM role_assignments
          WHERE role_id = r.id AND subject_kind = 'entity' AND subject_id = NEW.principal_id);
END;

CREATE TRIGGER tenant_admin_from_membership_upd AFTER UPDATE OF roles ON tenant_memberships FOR EACH ROW
BEGIN
    INSERT INTO role_assignments (tenant_id, subject_kind, subject_id, role_id)
    SELECT NEW.tenant_id, 'entity', NEW.principal_id, r.id
    FROM roles r
    WHERE EXISTS (SELECT 1 FROM json_each(NEW.roles) WHERE value = 'admin')
      AND r.id = (
        SELECT id FROM roles
        WHERE tenant_id = NEW.tenant_id AND managed_by = 'system:tenant-admin' AND deleted_at IS NULL
        ORDER BY created_at, id LIMIT 1)
      AND NOT EXISTS (
          SELECT 1 FROM role_assignments
          WHERE role_id = r.id AND subject_kind = 'entity' AND subject_id = NEW.principal_id);
    DELETE FROM role_assignments
    WHERE NOT EXISTS (SELECT 1 FROM json_each(NEW.roles) WHERE value = 'admin')
      AND EXISTS (SELECT 1 FROM json_each(OLD.roles) WHERE value = 'admin')
      AND subject_kind = 'entity' AND subject_id = OLD.principal_id
      AND role_id = (
        SELECT id FROM roles
        WHERE tenant_id = OLD.tenant_id AND managed_by = 'system:tenant-admin' AND deleted_at IS NULL
        ORDER BY created_at, id LIMIT 1);
END;

CREATE TRIGGER tenant_admin_from_membership_del AFTER DELETE ON tenant_memberships FOR EACH ROW
WHEN EXISTS (SELECT 1 FROM json_each(OLD.roles) WHERE value = 'admin')
BEGIN
    DELETE FROM role_assignments
    WHERE subject_kind = 'entity' AND subject_id = OLD.principal_id
      AND role_id = (
        SELECT id FROM roles
        WHERE tenant_id = OLD.tenant_id AND managed_by = 'system:tenant-admin' AND deleted_at IS NULL
        ORDER BY created_at, id LIMIT 1);
END;

-- Being assigned the tenant's admin role makes the caller a member holding
-- `admin`; losing its last assignment takes `admin` away.
CREATE TRIGGER tenant_admin_from_assignment_ins AFTER INSERT ON role_assignments FOR EACH ROW
WHEN NEW.subject_kind = 'entity' AND NEW.tenant_id IS NOT NULL
 AND NEW.role_id = (
     SELECT id FROM roles
     WHERE tenant_id = NEW.tenant_id AND managed_by = 'system:tenant-admin' AND deleted_at IS NULL
     ORDER BY created_at, id LIMIT 1)
BEGIN
    INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles)
    SELECT NEW.tenant_id, p.kind, p.id, '["admin"]' FROM principals p WHERE p.id = NEW.subject_id
    ON CONFLICT (tenant_id, principal_id) DO UPDATE
        SET roles = json_insert(tenant_memberships.roles, '$[#]', 'admin')
        WHERE NOT EXISTS (SELECT 1 FROM json_each(tenant_memberships.roles) WHERE value = 'admin');
END;

CREATE TRIGGER tenant_admin_from_assignment_del AFTER DELETE ON role_assignments FOR EACH ROW
WHEN OLD.subject_kind = 'entity' AND OLD.tenant_id IS NOT NULL
 AND OLD.role_id = (
     SELECT id FROM roles
     WHERE tenant_id = OLD.tenant_id AND managed_by = 'system:tenant-admin' AND deleted_at IS NULL
     ORDER BY created_at, id LIMIT 1)
 AND NOT EXISTS (
     SELECT 1 FROM role_assignments
     WHERE role_id = OLD.role_id AND subject_kind = 'entity' AND subject_id = OLD.subject_id AND id <> OLD.id)
BEGIN
    UPDATE tenant_memberships
    SET roles = (SELECT json_group_array(value) FROM json_each(tenant_memberships.roles) WHERE value <> 'admin')
    WHERE tenant_id = OLD.tenant_id AND principal_id = OLD.subject_id
      AND EXISTS (SELECT 1 FROM json_each(tenant_memberships.roles) WHERE value = 'admin');
END;
