-- SQLite counterpart of migrations/009_agents.sql: callers of kind `agent`.
-- The app's model gives them a table (Atom's default app, `0002_agents`);
-- 001 already lets Atom's own tables accept the kind, as SQLite cannot widen
-- a CHECK afterwards. Here: a default profile, and the actions other callers
-- have.

INSERT INTO profiles (object_kind, kind, key, display_name)
SELECT 'entity', 'agent', 'agent', 'Agent'
WHERE NOT EXISTS (
    SELECT 1 FROM profiles WHERE tenant_id IS NULL AND object_kind = 'entity' AND kind = 'agent' AND key = 'agent');

INSERT INTO profile_versions (profile_id, version, json_schema, ui_schema)
SELECT p.id, 1, '{}', '{}' FROM profiles p
WHERE p.tenant_id IS NULL AND p.object_kind = 'entity' AND p.kind = 'agent' AND p.key = 'agent'
  AND NOT EXISTS (SELECT 1 FROM profile_versions v WHERE v.profile_id = p.id);

INSERT INTO action_applicability (action_id, object_kind, object_type)
SELECT action_id, object_kind, 'entity:agent'
FROM action_applicability a
WHERE object_type = 'entity:application'
  AND NOT EXISTS (
      SELECT 1 FROM action_applicability b
      WHERE b.action_id = a.action_id AND b.object_kind = a.object_kind AND b.object_type = 'entity:agent');
