-- The roles a member holds in a tenant, by name, as a JSON list (see the
-- PostgreSQL migration of the same name).
ALTER TABLE tenant_memberships ADD COLUMN roles TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(roles));
