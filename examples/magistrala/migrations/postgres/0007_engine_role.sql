-- 0007_engine_role
-- Roles: the rules engine's service account holds `engine`, the only role
-- that raises alarms. Give it to that account: a member alone raises none.

ALTER TABLE "tenant_memberships" DROP CONSTRAINT "tenant_memberships_roles_check";
ALTER TABLE "tenant_memberships" ADD CONSTRAINT "tenant_memberships_roles_check" CHECK ("roles" <@ ARRAY['admin', 'engine', 'member', 'operator']::text[]);
