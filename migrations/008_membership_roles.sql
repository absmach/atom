-- The roles a member holds in a tenant, by name. The names are the roles the
-- tenant model of Atom's Neutron project declares (crates/atom-app/atom);
-- Neutron applies their inheritance, so only directly granted roles are kept.
ALTER TABLE tenant_memberships ADD COLUMN roles TEXT[] NOT NULL DEFAULT '{}';
