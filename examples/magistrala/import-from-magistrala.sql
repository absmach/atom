-- Move a running Magistrala's data into this app's tables, once, after Atom
-- has switched to the app (ATOM_APP_DIR=examples/magistrala) and applied its
-- migrations. Run it on Atom's database; it reads the rules engine's, the
-- alarms service's and the UI backend's databases through dblink:
--
--   psql "$ATOM_DB_URL" -v re="$RE_DB" -v alarms="$ALARMS_DB" -v ui="$UI_DB" -f import-from-magistrala.sql
--
-- where each of RE_DB, ALARMS_DB and UI_DB is a libpq connection string
-- ("host=re-db dbname=rules_engine user=... password=..."). Every step skips
-- what is already there, so running it again changes nothing. It is one
-- transaction: all of it, or nothing.
--
-- Where things were, and where they go:
--   Atom's tenant-admin role               admin in the workspace's membership
--   a device of a workspace                a member of it, with no role
--   Atom's object groups and their nesting group
--   Atom's resources of kind channel       channel (in its group)
--   Atom's entity groups of devices        device.group
--   direct policies, publish / subscribe   channel_publishers / channel_subscribers
--   the rules engine's rules               rule
--   the alarms service's alarms            alarm
--   the UI backend's dashboards            dashboard; shared with chosen
--                                          users: dashboard_viewer /
--                                          dashboard_editor grants

\set ON_ERROR_STOP on
CREATE EXTENSION IF NOT EXISTS dblink;
BEGIN;

-- Roles: everyone in a workspace is a member; Atom's tenant admins are its
-- admins.
UPDATE tenant_memberships m
SET roles = ARRAY(
  SELECT DISTINCT r FROM unnest(
    m.roles || ARRAY['member'] ||
    CASE WHEN EXISTS (
      SELECT 1 FROM role_assignments ra JOIN roles ro ON ro.id = ra.role_id
      WHERE ro.tenant_id = m.tenant_id AND ro.name = 'tenant-admin' AND ra.subject_id = m.principal_id
    ) THEN ARRAY['admin'] ELSE ARRAY[]::text[] END
  ) AS r ORDER BY r
);

-- Devices: members of their workspace, with no role, as the broker's
-- questions about them are asked inside it.
INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles)
SELECT d.tenant_id, 'device', d.id, '{}' FROM device d
WHERE d.tenant_id IS NOT NULL
  AND NOT EXISTS (SELECT 1 FROM tenant_memberships m WHERE m.tenant_id = d.tenant_id AND m.principal_id = d.id);

-- Groups, then their nesting.
INSERT INTO "group" (id, workspace_id, name, description)
SELECT g.id, g.tenant_id, left(g.name, 256), left(g.description, 1024)
FROM object_groups g
WHERE g.deleted_at IS NULL AND g.tenant_id IN (SELECT id FROM tenants)
ON CONFLICT (id) DO NOTHING;

UPDATE "group" g SET parent_id = h.parent_id
FROM object_group_hierarchy h JOIN "group" p ON p.id = h.parent_id
WHERE h.child_id = g.id AND g.parent_id IS NULL AND p.workspace_id = g.workspace_id;

-- Channels, in their group. A route that is not a valid one is left out.
INSERT INTO channel (id, workspace_id, name, route, group_id)
SELECT r.id, r.tenant_id, left(coalesce(r.name, r.id::text), 256),
  CASE WHEN coalesce(r.attributes->>'route', r.alias) ~ '^[a-z0-9][a-z0-9._-]{0,63}$'
       THEN coalesce(r.attributes->>'route', r.alias) END,
  (SELECT m.group_id FROM object_group_resources m JOIN "group" g ON g.id = m.group_id
   WHERE m.resource_id = r.id AND g.workspace_id = r.tenant_id LIMIT 1)
FROM resources r
WHERE r.kind = 'channel' AND r.deleted_at IS NULL AND r.tenant_id IN (SELECT id FROM tenants)
ON CONFLICT (id) DO NOTHING;

-- Devices, into their group.
UPDATE device d SET group_id = m.group_id
FROM object_group_entities m JOIN "group" g ON g.id = m.group_id
WHERE m.entity_id = d.id AND d.group_id IS NULL AND g.workspace_id = d.tenant_id;

-- Connections: a device's direct policy on a channel, to publish or subscribe.
CREATE TEMPORARY TABLE connection ON COMMIT DROP AS
SELECT DISTINCT ch.workspace_id AS tenant_id, ch.id AS channel_id, d.id AS device_id, a.name AS action
FROM direct_policies dp
JOIN permission_blocks pb ON pb.id = dp.permission_block_id AND pb.object_type = 'resource:channel'
JOIN permission_block_actions pba ON pba.permission_block_id = pb.id
JOIN actions a ON a.id = pba.action_id AND a.name IN ('publish', 'subscribe')
JOIN device d ON d.id = dp.subject_id
JOIN channel ch ON ch.id = pb.object_id;

INSERT INTO channel_publishers (tenant_id, channel_id, device_id)
SELECT c.tenant_id, c.channel_id, c.device_id FROM connection c
WHERE c.action = 'publish'
  AND NOT EXISTS (SELECT 1 FROM channel_publishers p WHERE p.channel_id = c.channel_id AND p.device_id = c.device_id);

INSERT INTO channel_subscribers (tenant_id, channel_id, device_id)
SELECT c.tenant_id, c.channel_id, c.device_id FROM connection c
WHERE c.action = 'subscribe'
  AND NOT EXISTS (SELECT 1 FROM channel_subscribers s WHERE s.channel_id = c.channel_id AND s.device_id = c.device_id);

-- Rules, from the rules engine (status 0 enabled, 1 disabled, 2 deleted;
-- logic 0 Lua, 1 Go). A rule's owner is the person who made it.
INSERT INTO rule (id, workspace_id, name, owner_id, input_channel_id, input_topic, status, logic_type, logic_value, outputs, created_at)
SELECT x.id::uuid, x.workspace_id::uuid, left(coalesce(nullif(x.name, ''), x.id), 1024), x.created_by::uuid,
  (SELECT c.id FROM channel c WHERE c.id::text = x.input_channel AND c.workspace_id::text = x.workspace_id),
  left(nullif(x.input_topic, ''), 1024),
  CASE x.status WHEN 1 THEN 'disabled' ELSE 'enabled' END,
  CASE x.logic_type WHEN 1 THEN 'go' ELSE 'lua' END,
  coalesce(convert_from(x.logic_value, 'UTF8'), ''),
  x.outputs,
  extract(epoch FROM coalesce(x.created_at, now()))::bigint
FROM dblink(:'re', 'SELECT id, workspace_id, name, created_by, input_channel, input_topic, status, logic_type, logic_value, outputs, created_at FROM rules WHERE status <> 2')
  AS x(id text, workspace_id text, name text, created_by text, input_channel text, input_topic text,
       status smallint, logic_type smallint, logic_value bytea, outputs jsonb, created_at timestamp)
WHERE x.workspace_id IN (SELECT id::text FROM tenants) AND x.created_by IN (SELECT id::text FROM human)
ON CONFLICT (id) DO NOTHING;

-- Alarms, from the alarms service (status 0 active, 1 cleared), of the rules
-- and channels above.
INSERT INTO alarm (id, workspace_id, rule_id, channel_id, device_id, subtopic, measurement, value, unit, threshold, cause,
                   status, severity, assignee_id, assigned_at, acknowledged_by_id, acknowledged_at, resolved_by_id, resolved_at, created_at)
SELECT x.id::uuid, x.workspace_id::uuid, x.rule_id::uuid, x.channel_id::uuid,
  (SELECT d.id FROM device d WHERE d.id::text = x.device_id),
  left(nullif(x.subtopic, ''), 1024), left(x.measurement, 256), x.value, nullif(x.unit, ''), nullif(x.threshold, ''), x.cause,
  CASE x.status WHEN 1 THEN 'cleared' ELSE 'active' END, x.severity,
  (SELECT h.id FROM human h WHERE h.id::text = x.assignee_id), extract(epoch FROM x.assigned_at)::bigint,
  (SELECT h.id FROM human h WHERE h.id::text = x.acknowledged_by), extract(epoch FROM x.acknowledged_at)::bigint,
  (SELECT h.id FROM human h WHERE h.id::text = x.resolved_by), extract(epoch FROM x.resolved_at)::bigint,
  extract(epoch FROM x.created_at)::bigint
FROM dblink(:'alarms', 'SELECT id, workspace_id, rule_id, channel_id, device_id, subtopic, measurement, value, unit, threshold, cause, status, severity, assignee_id, assigned_at, acknowledged_by, acknowledged_at, resolved_by, resolved_at, created_at FROM alarms')
  AS x(id text, workspace_id text, rule_id text, channel_id text, device_id text, subtopic text, measurement text, value text,
       unit text, threshold text, cause text, status smallint, severity smallint, assignee_id text, assigned_at timestamptz,
       acknowledged_by text, acknowledged_at timestamptz, resolved_by text, resolved_at timestamptz, created_at timestamptz)
WHERE x.rule_id IN (SELECT id::text FROM rule) AND x.channel_id IN (SELECT id::text FROM channel)
ON CONFLICT (id) DO NOTHING;

-- Dashboards, from the UI backend (share state 0 none, 1 chosen users,
-- 2 the workspace, 3 public: shared with the workspace here, as every
-- request has a caller). Templates are the UI's own, not a workspace's.
INSERT INTO dashboard (id, workspace_id, author_id, name, description, tags, layout, metadata, thumbnail, share, created_at)
SELECT x.id::uuid, x.workspace_id::uuid, x.created_by::uuid, left(x.name, 254), left(x.description, 1024),
  to_jsonb(x.tags), x.layout, x.metadata, x.thumbnail,
  CASE WHEN x.share_state >= 2 THEN 'workspace' ELSE 'private' END,
  extract(epoch FROM coalesce(x.created_at, now()))::bigint
FROM dblink(:'ui', 'SELECT id, workspace_id, created_by, name, description, tags, layout, metadata, thumbnail, share_state, created_at FROM dashboards WHERE NOT is_template')
  AS x(id text, workspace_id text, created_by text, name text, description text, tags text[], layout jsonb, metadata jsonb,
       thumbnail text, share_state smallint, created_at timestamp)
WHERE x.workspace_id IN (SELECT id::text FROM tenants) AND x.created_by IN (SELECT id::text FROM human)
ON CONFLICT (id) DO NOTHING;

-- A dashboard shared with chosen users: a grant each, to view or to edit.
INSERT INTO grants (tenant_id, "grant", principal_kind, principal_id, resource_type, resource_id)
SELECT d.workspace_id, CASE WHEN x.action = 'edit' THEN 'dashboard_editor' ELSE 'dashboard_viewer' END,
  'human', h.id, 'Dashboard', d.id
FROM dblink(:'ui', 'SELECT dashboard_id, user_id, action FROM dashboard_actions')
  AS x(dashboard_id text, user_id text, action text)
JOIN dashboard d ON d.id::text = x.dashboard_id
JOIN human h ON h.id::text = x.user_id
WHERE NOT EXISTS (
  SELECT 1 FROM grants g WHERE g.resource_type = 'Dashboard' AND g.resource_id = d.id AND g.principal_id = h.id
);

COMMIT;

SELECT 'groups' AS imported, count(*) FROM "group"
UNION ALL SELECT 'channels', count(*) FROM channel
UNION ALL SELECT 'connections', (SELECT count(*) FROM channel_publishers) + (SELECT count(*) FROM channel_subscribers)
UNION ALL SELECT 'rules', count(*) FROM rule
UNION ALL SELECT 'alarms', count(*) FROM alarm
UNION ALL SELECT 'dashboards', count(*) FROM dashboard;
