-- Atom as an OAuth provider: apps that people let in, and with what.
--
-- A grant is one app's access to one person's account. What it allows is a
-- scoped access token's: a row of `credentials` that has no secret, so it
-- works through the tokens signed for it alone. Revoking that credential ends
-- the grant.

CREATE TABLE oauth_clients (
    id            UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    -- What the app calls itself in a request: its row's id, or the address of
    -- the document that describes it.
    client_id     TEXT        NOT NULL UNIQUE,
    -- It described itself; nobody registered it.
    from_document BOOLEAN     NOT NULL DEFAULT false,
    name          TEXT        NOT NULL CHECK (name <> ''),
    redirect_uris JSONB       NOT NULL,
    -- Keyed digest; none for an app that cannot keep a secret.
    secret_hash   BYTEA,
    created_by    UUID        REFERENCES principals(id) ON DELETE SET NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX idx_oauth_clients_created_by ON oauth_clients(created_by);

CREATE TABLE oauth_grants (
    credential_id UUID        PRIMARY KEY REFERENCES credentials(id) ON DELETE CASCADE,
    client        UUID        NOT NULL REFERENCES oauth_clients(id) ON DELETE CASCADE,
    entity_id     UUID        NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    -- The OAuth scopes the person agreed to, in order, separated by spaces.
    scope         TEXT        NOT NULL,
    -- The one tenant it holds in, if the person chose one.
    tenant_id     UUID        REFERENCES tenants(id) ON DELETE CASCADE,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX idx_oauth_grants_client ON oauth_grants(client);
CREATE INDEX idx_oauth_grants_entity ON oauth_grants(entity_id, client);
CREATE INDEX idx_oauth_grants_tenant ON oauth_grants(tenant_id);

-- What an app exchanges once for tokens. Its id names the family of the
-- refresh tokens that come of it.
CREATE TABLE oauth_codes (
    id             UUID        PRIMARY KEY,
    credential_id  UUID        NOT NULL REFERENCES oauth_grants(credential_id) ON DELETE CASCADE,
    secret_hash    BYTEA       NOT NULL,
    redirect_uri   TEXT        NOT NULL,
    code_challenge TEXT,
    nonce          TEXT,
    -- When the person last signed in.
    auth_time      TIMESTAMPTZ NOT NULL,
    expires_at     TIMESTAMPTZ NOT NULL,
    consumed_at    TIMESTAMPTZ,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX idx_oauth_codes_credential ON oauth_codes(credential_id);
CREATE INDEX idx_oauth_codes_expiry ON oauth_codes(expires_at);

CREATE TABLE oauth_refresh_tokens (
    id            UUID        PRIMARY KEY,
    family        UUID        NOT NULL,
    credential_id UUID        NOT NULL REFERENCES oauth_grants(credential_id) ON DELETE CASCADE,
    secret_hash   BYTEA       NOT NULL,
    auth_time     TIMESTAMPTZ NOT NULL,
    expires_at    TIMESTAMPTZ NOT NULL,
    consumed_at   TIMESTAMPTZ,
    revoked_at    TIMESTAMPTZ,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX idx_oauth_refresh_tokens_family ON oauth_refresh_tokens(family);
CREATE INDEX idx_oauth_refresh_tokens_credential ON oauth_refresh_tokens(credential_id);
CREATE INDEX idx_oauth_refresh_tokens_expiry ON oauth_refresh_tokens(expires_at);
