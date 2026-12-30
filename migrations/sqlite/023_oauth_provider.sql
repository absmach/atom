-- SQLite counterpart of migrations/023_oauth_provider.sql.

CREATE TABLE oauth_clients (
    id BLOB PRIMARY KEY NOT NULL DEFAULT (unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6)))),
    client_id TEXT NOT NULL UNIQUE,
    from_document INTEGER NOT NULL DEFAULT 0 CHECK (from_document IN (0, 1)),
    name TEXT NOT NULL CHECK (name <> ''),
    redirect_uris TEXT NOT NULL CHECK (json_valid(redirect_uris)),
    secret_hash BLOB,
    created_by BLOB REFERENCES principals(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z')
);

CREATE INDEX idx_oauth_clients_created_by ON oauth_clients(created_by);

CREATE TABLE oauth_grants (
    credential_id BLOB PRIMARY KEY NOT NULL REFERENCES credentials(id) ON DELETE CASCADE,
    client BLOB NOT NULL REFERENCES oauth_clients(id) ON DELETE CASCADE,
    entity_id BLOB NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    scope TEXT NOT NULL,
    tenant_id BLOB REFERENCES tenants(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z')
);

CREATE INDEX idx_oauth_grants_client ON oauth_grants(client);
CREATE INDEX idx_oauth_grants_entity ON oauth_grants(entity_id, client);
CREATE INDEX idx_oauth_grants_tenant ON oauth_grants(tenant_id);

CREATE TABLE oauth_codes (
    id BLOB PRIMARY KEY NOT NULL,
    credential_id BLOB NOT NULL REFERENCES oauth_grants(credential_id) ON DELETE CASCADE,
    secret_hash BLOB NOT NULL,
    redirect_uri TEXT NOT NULL,
    code_challenge TEXT,
    nonce TEXT,
    auth_time TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    consumed_at TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z')
);

CREATE INDEX idx_oauth_codes_credential ON oauth_codes(credential_id);
CREATE INDEX idx_oauth_codes_expiry ON oauth_codes(expires_at);

CREATE TABLE oauth_refresh_tokens (
    id BLOB PRIMARY KEY NOT NULL,
    family BLOB NOT NULL,
    credential_id BLOB NOT NULL REFERENCES oauth_grants(credential_id) ON DELETE CASCADE,
    secret_hash BLOB NOT NULL,
    auth_time TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    consumed_at TEXT,
    revoked_at TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z')
);

CREATE INDEX idx_oauth_refresh_tokens_family ON oauth_refresh_tokens(family);
CREATE INDEX idx_oauth_refresh_tokens_credential ON oauth_refresh_tokens(credential_id);
CREATE INDEX idx_oauth_refresh_tokens_expiry ON oauth_refresh_tokens(expires_at);
