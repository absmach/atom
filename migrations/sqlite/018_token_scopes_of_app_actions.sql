-- SQLite counterpart of migrations/018_token_scopes_of_app_actions.sql: SQLite
-- changes a table's check by making the table again.

CREATE TABLE access_token_scopes_new (
    credential_id BLOB NOT NULL,
    model TEXT NOT NULL CHECK (model <> ''),
    action TEXT NOT NULL CHECK (action <> ''),
    tenant_id BLOB,
    record_id BLOB,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    CONSTRAINT access_token_scopes_credential_id_fkey FOREIGN KEY (credential_id) REFERENCES credentials(id) ON DELETE CASCADE,
    CONSTRAINT access_token_scopes_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES tenants(id) ON DELETE CASCADE
);
INSERT INTO access_token_scopes_new (credential_id, model, action, tenant_id, record_id, created_at)
SELECT credential_id, model, action, tenant_id, record_id, created_at FROM access_token_scopes;
DROP TABLE access_token_scopes;
ALTER TABLE access_token_scopes_new RENAME TO access_token_scopes;
CREATE INDEX access_token_scopes_credential ON access_token_scopes(credential_id);
