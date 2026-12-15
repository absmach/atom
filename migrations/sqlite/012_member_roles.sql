-- SQLite counterpart of migrations/012_member_roles.sql: a member's roles in
-- a tenant live on its membership alone, and an invitation names the roles
-- the invitee will hold. See the PostgreSQL file for the reasoning.

DROP TRIGGER tenant_admin_from_membership_ins;
DROP TRIGGER tenant_admin_from_membership_upd;
DROP TRIGGER tenant_admin_from_membership_del;
DROP TRIGGER tenant_admin_from_assignment_ins;
DROP TRIGGER tenant_admin_from_assignment_del;

ALTER TABLE tenant_invitations ADD COLUMN roles TEXT NOT NULL DEFAULT '[]';

UPDATE tenant_invitations
SET roles = '["admin"]'
WHERE role_id IS NOT NULL
  AND role_id = (
      SELECT r.id FROM roles r
      WHERE r.tenant_id = tenant_invitations.tenant_id
        AND r.managed_by = 'system:tenant-admin'
        AND r.deleted_at IS NULL
      ORDER BY r.created_at, r.id LIMIT 1);
