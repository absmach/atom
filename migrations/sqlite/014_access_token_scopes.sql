-- SQLite counterpart of migrations/014_access_token_scopes.sql: a scoped
-- access token allows `Model:action` on the app's records.

CREATE TABLE access_token_scopes (
    credential_id BLOB NOT NULL,
    model TEXT NOT NULL CHECK (model <> ''),
    action TEXT NOT NULL CHECK (action IN ('read', 'create', 'update', 'delete')),
    tenant_id BLOB,
    record_id BLOB,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    CONSTRAINT access_token_scopes_credential_id_fkey FOREIGN KEY (credential_id) REFERENCES credentials(id) ON DELETE CASCADE,
    CONSTRAINT access_token_scopes_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES tenants(id) ON DELETE CASCADE
);
CREATE INDEX access_token_scopes_credential ON access_token_scopes(credential_id);
