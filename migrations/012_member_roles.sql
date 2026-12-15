-- A member's roles in a tenant live on its membership alone.
--
-- 008 kept a tenant's `admin` members and the holders of its system
-- `tenant-admin` role in step, while Atom's own engine still decided. Proton
-- decides now, from the membership, so the triggers go and nothing writes the
-- role assignment any more.
--
-- An invitation names the roles the invitee will hold, as the membership
-- does: an invitation to the tenant's admin role becomes `admin`; any other
-- role a plain membership.

DROP TRIGGER tenant_admin_from_membership ON tenant_memberships;
DROP TRIGGER tenant_admin_from_assignment ON role_assignments;
DROP FUNCTION tenant_admin_from_membership();
DROP FUNCTION tenant_admin_from_assignment();
DROP FUNCTION tenant_admin_syncing();

ALTER TABLE tenant_invitations ADD COLUMN roles JSONB NOT NULL DEFAULT '[]';

UPDATE tenant_invitations
SET roles = '["admin"]'
WHERE role_id IS NOT NULL
  AND role_id = tenant_admin_role(tenant_id);

DROP FUNCTION tenant_admin_role(UUID);
