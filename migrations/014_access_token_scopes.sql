-- A scoped access token allows `Model:action` on the app's records: one of
-- `read`, `create`, `update` or `delete` on one model, in any tenant or only
-- `tenant_id`, on every record or only `record_id`. Proton applies them inside
-- every plan. The old permission ceiling (credential_permission_limits) is no
-- longer written or read for decisions; its tables go with the old engine's.
-- Tokens scoped under it keep `scoped` and, holding no scope, allow nothing.

CREATE TABLE access_token_scopes (
    credential_id UUID        NOT NULL REFERENCES credentials(id) ON DELETE CASCADE,
    model         TEXT        NOT NULL CHECK (model <> ''),
    action        TEXT        NOT NULL CHECK (action IN ('read', 'create', 'update', 'delete')),
    tenant_id     UUID        REFERENCES tenants(id) ON DELETE CASCADE,
    record_id     UUID,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX access_token_scopes_credential ON access_token_scopes(credential_id);
