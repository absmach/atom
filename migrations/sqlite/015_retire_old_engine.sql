-- SQLite counterpart of migrations/015_retire_old_engine.sql: the old
-- authorization engine's data, the access-token permission ceiling, the
-- protected-object registry and the generic `resources` store go. Groups stay.

DROP TRIGGER register_protected_object_id_api_endpoints;
DROP TRIGGER reject_protected_object_id_update_api_endpoints;
DROP TRIGGER unregister_protected_object_id_api_endpoints;
DROP TRIGGER register_protected_object_id_credentials;
DROP TRIGGER reject_protected_object_id_update_credentials;
DROP TRIGGER unregister_protected_object_id_credentials;
DROP TRIGGER register_protected_object_id_direct_policies;
DROP TRIGGER reject_protected_object_id_update_direct_policies;
DROP TRIGGER unregister_protected_object_id_direct_policies;
DROP TRIGGER register_protected_object_id_object_groups;
DROP TRIGGER reject_protected_object_id_update_object_groups;
DROP TRIGGER unregister_protected_object_id_object_groups;
DROP TRIGGER register_protected_object_id_principal_groups;
DROP TRIGGER reject_protected_object_id_update_principal_groups;
DROP TRIGGER unregister_protected_object_id_principal_groups;
DROP TRIGGER register_protected_object_id_principals;
DROP TRIGGER reject_protected_object_id_update_principals;
DROP TRIGGER unregister_protected_object_id_principals;
DROP TRIGGER register_protected_object_id_resources;
DROP TRIGGER reject_protected_object_id_update_resources;
DROP TRIGGER unregister_protected_object_id_resources;
DROP TRIGGER register_protected_object_id_role_assignments;
DROP TRIGGER reject_protected_object_id_update_role_assignments;
DROP TRIGGER unregister_protected_object_id_role_assignments;
DROP TRIGGER register_protected_object_id_roles;
DROP TRIGGER reject_protected_object_id_update_roles;
DROP TRIGGER unregister_protected_object_id_roles;
DROP TRIGGER register_protected_object_id_tenants;
DROP TRIGGER reject_protected_object_id_update_tenants;
DROP TRIGGER unregister_protected_object_id_tenants;
DROP TABLE protected_object_ids;

DROP VIEW effective_access_edges;
DROP VIEW effective_role_actions;
DROP VIEW permission_block_scopes;
DROP VIEW credential_permission_limit_scopes;

DROP TABLE credential_permission_limit_actions;
DROP TABLE credential_permission_limits;

-- Invitations name role names (012); their old role id goes. SQLite cannot
-- drop a foreign key, so the table is rebuilt.
CREATE TABLE tenant_invitations_new (
    id BLOB PRIMARY KEY NOT NULL DEFAULT (unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6)))),
    tenant_id BLOB NOT NULL,
    invitee_user_id BLOB,
    invitee_email TEXT,
    invited_by BLOB NOT NULL,
    secret_hash TEXT,
    expires_at TEXT,
    accepted_by BLOB,
    accepted_at TEXT,
    rejected_at TEXT,
    revoked_at TEXT,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    updated_at TEXT,
    roles TEXT NOT NULL DEFAULT '[]',
    CONSTRAINT tenant_invitations_accepted_by_fkey FOREIGN KEY (accepted_by) REFERENCES principals(id) ON DELETE SET NULL,
    CONSTRAINT tenant_invitations_invited_by_fkey FOREIGN KEY (invited_by) REFERENCES principals(id) ON DELETE CASCADE,
    CONSTRAINT tenant_invitations_invitee_user_id_fkey FOREIGN KEY (invitee_user_id) REFERENCES principals(id) ON DELETE CASCADE,
    CONSTRAINT tenant_invitations_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES tenants(id) ON DELETE CASCADE
);
INSERT INTO tenant_invitations_new
    (id, tenant_id, invitee_user_id, invitee_email, invited_by, secret_hash, expires_at,
     accepted_by, accepted_at, rejected_at, revoked_at, created_at, updated_at, roles)
SELECT id, tenant_id, invitee_user_id, invitee_email, invited_by, secret_hash, expires_at,
       accepted_by, accepted_at, rejected_at, revoked_at, created_at, updated_at, roles
FROM tenant_invitations;
DROP TABLE tenant_invitations;
ALTER TABLE tenant_invitations_new RENAME TO tenant_invitations;
CREATE INDEX idx_tenant_invitations_invitee ON tenant_invitations (invitee_user_id, created_at DESC) WHERE (invitee_user_id IS NOT NULL);
CREATE INDEX idx_tenant_invitations_tenant ON tenant_invitations (tenant_id, created_at DESC);
CREATE UNIQUE INDEX idx_tenant_invitations_tenant_invitee_email ON tenant_invitations (tenant_id, lower(invitee_email)) WHERE (invitee_email IS NOT NULL);
CREATE UNIQUE INDEX idx_tenant_invitations_tenant_invitee_user ON tenant_invitations (tenant_id, invitee_user_id) WHERE (invitee_user_id IS NOT NULL);
CREATE INDEX idx_tenant_invitations_token_active ON tenant_invitations (id) WHERE ((secret_hash IS NOT NULL) AND (accepted_at IS NULL) AND (revoked_at IS NULL));

DROP TRIGGER trg_direct_policies_purge_object_blocks;
DROP TRIGGER trg_role_assignments_purge_object_blocks;
DROP TABLE direct_policies;
DROP TABLE role_assignments;
DROP TABLE role_permission_blocks;
DROP TABLE roles;
DROP TABLE permission_block_actions;
DROP TABLE permission_blocks;
DROP TABLE action_assignment_rules;
DROP TABLE action_applicability;
DROP TABLE tenant_admin_default_actions;
DROP TABLE actions;

DROP VIEW group_resource_parents;
DROP TABLE object_group_resources;
DROP TRIGGER resources_revision;
DROP TABLE resources;
