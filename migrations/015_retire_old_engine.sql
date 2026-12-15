-- The old authorization engine's data goes: its actions, permission blocks,
-- roles, assignments and direct policies, the grant expansion over them, the
-- access-token permission ceiling (replaced by access_token_scopes, 014), the
-- protected-object registry that guarded their references, and the generic
-- `resources` store. The app's Cedar rules decide; the app's models hold its
-- data. Groups stay.

-- The protected-object registry.
DROP TRIGGER register_protected_object_id ON api_endpoints;
DROP TRIGGER reject_protected_object_id_update ON api_endpoints;
DROP TRIGGER unregister_protected_object_id ON api_endpoints;
DROP TRIGGER register_protected_object_id ON credentials;
DROP TRIGGER reject_protected_object_id_update ON credentials;
DROP TRIGGER unregister_protected_object_id ON credentials;
DROP TRIGGER register_protected_object_id ON direct_policies;
DROP TRIGGER reject_protected_object_id_update ON direct_policies;
DROP TRIGGER unregister_protected_object_id ON direct_policies;
DROP TRIGGER register_protected_object_id ON object_groups;
DROP TRIGGER reject_protected_object_id_update ON object_groups;
DROP TRIGGER unregister_protected_object_id ON object_groups;
DROP TRIGGER register_protected_object_id ON principal_groups;
DROP TRIGGER reject_protected_object_id_update ON principal_groups;
DROP TRIGGER unregister_protected_object_id ON principal_groups;
DROP TRIGGER register_protected_object_id ON principals;
DROP TRIGGER reject_protected_object_id_update ON principals;
DROP TRIGGER unregister_protected_object_id ON principals;
DROP TRIGGER register_protected_object_id ON resources;
DROP TRIGGER reject_protected_object_id_update ON resources;
DROP TRIGGER unregister_protected_object_id ON resources;
DROP TRIGGER register_protected_object_id ON role_assignments;
DROP TRIGGER reject_protected_object_id_update ON role_assignments;
DROP TRIGGER unregister_protected_object_id ON role_assignments;
DROP TRIGGER register_protected_object_id ON roles;
DROP TRIGGER reject_protected_object_id_update ON roles;
DROP TRIGGER unregister_protected_object_id ON roles;
DROP TRIGGER register_protected_object_id ON tenants;
DROP TRIGGER reject_protected_object_id_update ON tenants;
DROP TRIGGER unregister_protected_object_id ON tenants;
DROP TRIGGER reject_protected_object_truncate ON api_endpoints;
DROP TRIGGER reject_protected_object_truncate ON credentials;
DROP TRIGGER reject_protected_object_truncate ON direct_policies;
DROP TRIGGER reject_protected_object_truncate ON object_groups;
DROP TRIGGER reject_protected_object_truncate ON principal_groups;
DROP TRIGGER reject_protected_object_truncate ON principals;
DROP TRIGGER reject_protected_object_truncate ON resources;
DROP TRIGGER reject_protected_object_truncate ON role_assignments;
DROP TRIGGER reject_protected_object_truncate ON roles;
DROP TRIGGER reject_protected_object_truncate ON tenants;
DROP TABLE protected_object_ids;
DROP FUNCTION register_protected_object_id();
DROP FUNCTION reject_protected_object_id_update();
DROP FUNCTION unregister_protected_object_id();
DROP FUNCTION reject_protected_object_truncate();

-- Grant expansion and its views.
DROP FUNCTION subject_effective_grants;
DROP FUNCTION effective_access_edges;
DROP FUNCTION effective_role_actions;
DROP FUNCTION grant_scope_matches;
DROP VIEW permission_block_scopes;
DROP VIEW credential_permission_limit_scopes;

-- The access-token permission ceiling.
DROP TABLE credential_permission_limit_actions;
DROP TABLE credential_permission_limits;

-- Roles, assignments, direct policies, permission blocks and actions.
-- Invitations name role names (012); their old role id goes.
ALTER TABLE tenant_invitations DROP COLUMN role_id;
DROP TABLE direct_policies;
DROP TABLE role_assignments;
DROP FUNCTION purge_blocks_targeting_policy();
DROP TABLE role_permission_blocks;
DROP TABLE roles;
DROP TABLE permission_block_actions;
DROP TABLE permission_blocks;
DROP TABLE action_assignment_rules;
DROP TABLE action_applicability;
DROP TABLE tenant_admin_default_actions;
DROP TABLE actions;

-- The generic resource store.
DROP VIEW group_resource_parents;
DROP TABLE object_group_resources;
DROP TABLE resources;
