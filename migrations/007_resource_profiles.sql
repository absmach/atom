-- Resource schema binding and per-collection enforced profiles (#112, ATOM-E03-S01).
--
-- `profiles` already accepts `object_kind = 'resource'`. Adding `profile_id` and
-- `profile_version_id` to `resources` mirrors `entities` so every resource row
-- records the exact profile and immutable version its attributes were validated
-- against.
--
-- `profiles.enforced` lets an app or tenant mark one active profile per
-- `(tenant_id, object_kind, kind)` as required across every write surface
-- (`createResource`, `updateResource`, `commitObjectChanges`, custom endpoints),
-- preventing callers from bypassing collection validation by omitting `profileId`.
ALTER TABLE resources ADD COLUMN profile_id UUID REFERENCES profiles(id);
ALTER TABLE resources ADD COLUMN profile_version_id UUID REFERENCES profile_versions(id);

CREATE INDEX idx_resources_profile ON resources(profile_id);
CREATE INDEX idx_resources_profile_version ON resources(profile_version_id);

ALTER TABLE profiles ADD COLUMN enforced BOOLEAN NOT NULL DEFAULT false CHECK (enforced = false OR object_kind = 'resource');

CREATE UNIQUE INDEX idx_profiles_enforced_global
    ON profiles(object_kind, kind)
    WHERE tenant_id IS NULL AND enforced = true AND status = 'active';

CREATE UNIQUE INDEX idx_profiles_enforced_tenant
    ON profiles(tenant_id, object_kind, kind)
    WHERE tenant_id IS NOT NULL AND enforced = true AND status = 'active';
