-- AppSpec v1 persistence, idempotency receipts, default member roles,
-- `managed_by = 'appspec'` markers, and appspec.* action seeds (ATOM-E01).

-- 1. Core AppSpec tables and indexes.

CREATE TABLE appspecs (
    app_id           UUID        PRIMARY KEY,
    tenant_id        UUID        REFERENCES tenants(id) ON DELETE CASCADE,
    app_key          TEXT        NOT NULL,
    environment      TEXT        NOT NULL
                                 CHECK (environment IN ('development', 'preview', 'staging', 'production')),
    current_revision BIGINT      NOT NULL DEFAULT 0,
    current_spec     JSONB       NOT NULL,
    spec_sha256      TEXT        NOT NULL,
    managed_objects  JSONB       NOT NULL DEFAULT '{}'::jsonb,
    created_by       UUID        REFERENCES entities(id) ON DELETE SET NULL,
    updated_by       UUID        REFERENCES entities(id) ON DELETE SET NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX idx_appspecs_tenant
    ON appspecs (tenant_id)
    WHERE tenant_id IS NOT NULL;

CREATE UNIQUE INDEX idx_appspecs_platform
    ON appspecs ((1))
    WHERE tenant_id IS NULL;

CREATE TABLE appspec_revisions (
    id           UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    app_id       UUID        NOT NULL REFERENCES appspecs(app_id) ON DELETE CASCADE,
    revision     BIGINT      NOT NULL,
    request_id   UUID        NOT NULL,
    spec         JSONB       NOT NULL,
    spec_sha256  TEXT        NOT NULL,
    plan_summary JSONB       NOT NULL,
    applied_by   UUID        REFERENCES entities(id) ON DELETE SET NULL,
    applied_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (app_id, revision)
);

CREATE TABLE appspec_receipts (
    actor_id       UUID        NOT NULL,
    request_id     UUID        NOT NULL,
    app_id         UUID        NOT NULL,
    request_sha256 TEXT        NOT NULL,
    response       JSONB       NOT NULL,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (actor_id, request_id)
);

CREATE INDEX idx_appspec_receipts_created
    ON appspec_receipts (created_at);

CREATE TABLE tenant_default_member_roles (
    tenant_id  UUID        NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    role_id    UUID        NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
    managed_by TEXT        CHECK (managed_by IS NULL OR managed_by IN ('config', 'appspec')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, role_id)
);

CREATE INDEX idx_tenant_default_member_roles_role
    ON tenant_default_member_roles (role_id);

-- 2. Add `managed_by` to AppSpec-managed schema and endpoint tables.

ALTER TABLE profiles
    ADD COLUMN managed_by TEXT CHECK (managed_by IS NULL OR managed_by IN ('config', 'appspec'));

ALTER TABLE profile_versions
    ADD COLUMN managed_by TEXT CHECK (managed_by IS NULL OR managed_by IN ('config', 'appspec'));

ALTER TABLE api_endpoints
    ADD COLUMN managed_by TEXT CHECK (managed_by IS NULL OR managed_by IN ('config', 'appspec'));

-- 3. Widen `managed_by` CHECK constraints on existing RBAC/group/action tables.

ALTER TABLE actions
    DROP CONSTRAINT actions_managed_by_check,
    ADD CONSTRAINT actions_managed_by_check
        CHECK (managed_by IS NULL OR managed_by IN ('config', 'appspec'));

ALTER TABLE action_applicability
    DROP CONSTRAINT action_applicability_managed_by_check,
    ADD CONSTRAINT action_applicability_managed_by_check
        CHECK (managed_by IS NULL OR managed_by IN ('config', 'appspec'));

ALTER TABLE action_assignment_rules
    DROP CONSTRAINT action_assignment_rules_managed_by_check,
    ADD CONSTRAINT action_assignment_rules_managed_by_check
        CHECK (managed_by IS NULL OR managed_by IN ('config', 'appspec'));

ALTER TABLE object_groups
    DROP CONSTRAINT object_groups_managed_by_check,
    ADD CONSTRAINT object_groups_managed_by_check
        CHECK (managed_by IS NULL OR managed_by IN ('config', 'appspec'));

ALTER TABLE permission_blocks
    DROP CONSTRAINT permission_blocks_managed_by_check,
    ADD CONSTRAINT permission_blocks_managed_by_check
        CHECK (managed_by IS NULL OR managed_by IN ('config', 'system:tenant-admin', 'appspec'));

ALTER TABLE roles
    DROP CONSTRAINT roles_managed_by_check,
    ADD CONSTRAINT roles_managed_by_check
        CHECK (managed_by IS NULL OR managed_by IN ('config', 'system:tenant-admin', 'appspec'));

ALTER TABLE role_assignments
    DROP CONSTRAINT role_assignments_managed_by_check,
    ADD CONSTRAINT role_assignments_managed_by_check
        CHECK (managed_by IS NULL OR managed_by IN ('config', 'appspec'));

-- 4. Seed AppSpec capability actions and tenant applicability.
--    Deliberately excluded from `tenant_admin_default_actions`.

INSERT INTO actions (name, description) VALUES
    ('appspec.read',  'Read AppSpec state and revisions'),
    ('appspec.plan',  'Plan / dry-run an AppSpec change'),
    ('appspec.apply', 'Apply an AppSpec change')
ON CONFLICT (name) DO NOTHING;

INSERT INTO action_applicability (action_id, object_kind, object_type)
SELECT id, 'tenant', NULL
FROM actions
WHERE name IN ('appspec.read', 'appspec.plan', 'appspec.apply')
ON CONFLICT DO NOTHING;
