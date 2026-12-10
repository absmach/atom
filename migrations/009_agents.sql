-- Agents: callers of kind `agent`, software that reasons and acts (an LLM
-- agent calling tools) with an identity of its own. The app's model gives
-- them a table (Atom's default app, `0002_agents`); here Atom's own tables
-- accept the kind, a default profile, and the actions other callers have.
-- PostgreSQL only, as apps are.

ALTER TABLE profiles DROP CONSTRAINT profiles_check, ADD CONSTRAINT profiles_check CHECK (
    object_kind <> 'entity'
    OR kind IN ('human', 'device', 'service', 'workload', 'application', 'agent')
);

ALTER TABLE action_assignment_rules
    DROP CONSTRAINT action_assignment_rules_entity_kind_check,
    ADD CONSTRAINT action_assignment_rules_entity_kind_check
        CHECK (entity_kind IN ('human', 'device', 'service', 'workload', 'application', 'agent'));

WITH seeded AS (
    INSERT INTO profiles (object_kind, kind, key, display_name)
    VALUES ('entity', 'agent', 'agent', 'Agent')
    ON CONFLICT DO NOTHING
    RETURNING id
)
INSERT INTO profile_versions (profile_id, version, json_schema, ui_schema)
SELECT id, 1, '{}'::jsonb, '{}'::jsonb FROM seeded;

INSERT INTO action_applicability (action_id, object_kind, object_type)
SELECT action_id, object_kind, 'entity:agent'
FROM action_applicability
WHERE object_type = 'entity:application'
ON CONFLICT DO NOTHING;
