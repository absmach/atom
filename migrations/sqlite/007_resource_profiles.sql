-- SQLite counterpart of migrations/007_resource_profiles.sql (resource schema
-- binding and per-collection enforced profiles). Same columns, indexes and
-- invariants; see the PostgreSQL file for the reasoning.
ALTER TABLE resources ADD COLUMN profile_id BLOB REFERENCES profiles(id);
ALTER TABLE resources ADD COLUMN profile_version_id BLOB REFERENCES profile_versions(id);

CREATE INDEX idx_resources_profile ON resources(profile_id);
CREATE INDEX idx_resources_profile_version ON resources(profile_version_id);

ALTER TABLE profiles ADD COLUMN enforced INTEGER NOT NULL DEFAULT 0 CHECK (enforced IN (0, 1)) CHECK (enforced = 0 OR object_kind = 'resource');

CREATE UNIQUE INDEX idx_profiles_enforced_global
    ON profiles(object_kind, kind)
    WHERE tenant_id IS NULL AND enforced = 1 AND status = 'active';

CREATE UNIQUE INDEX idx_profiles_enforced_tenant
    ON profiles(tenant_id, object_kind, kind)
    WHERE tenant_id IS NOT NULL AND enforced = 1 AND status = 'active';
