-- 0012_group_operators
-- Roles: who has access follows from the groups, so what is in which is for
-- `group_operator` to say. `operator` includes it: nobody has to be given it.

ALTER TABLE "tenant_memberships" DROP CONSTRAINT "tenant_memberships_roles_check";
ALTER TABLE "tenant_memberships" ADD CONSTRAINT "tenant_memberships_roles_check" CHECK ("roles" <@ ARRAY['admin', 'engine', 'group_operator', 'member', 'operator']::text[]);
