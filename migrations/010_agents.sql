-- Private agent state. Times are Unix seconds. JSON in data is owned by
-- the versioned Rust contract. Fences and claim eligibility remain typed.
CREATE TABLE agent_definitions (
    id UUID PRIMARY KEY NOT NULL,
    tenant_id UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    owner_id UUID NOT NULL REFERENCES entities(id) ON DELETE CASCADE,
    version BIGINT NOT NULL CHECK (version > 0),
    paused INTEGER NOT NULL CHECK (paused IN (0, 1)),
    next_due BIGINT,
    data TEXT NOT NULL
);
CREATE INDEX agent_definitions_due ON agent_definitions(next_due) WHERE paused = 0;
CREATE INDEX agent_definitions_owner ON agent_definitions(tenant_id, owner_id);

CREATE TABLE agent_runs (
    id UUID PRIMARY KEY NOT NULL,
    agent_id UUID NOT NULL REFERENCES agent_definitions(id) ON DELETE CASCADE,
    tenant_id UUID NOT NULL,
    owner_id UUID NOT NULL,
    version BIGINT NOT NULL,
    status TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    due_at BIGINT NOT NULL,
    occurrence TEXT,
    attempts BIGINT NOT NULL,
    fence BIGINT NOT NULL,
    lease_until BIGINT,
    credential_id UUID,
    data TEXT NOT NULL,
    UNIQUE (agent_id, occurrence)
);
CREATE INDEX agent_runs_due ON agent_runs(status, due_at);
CREATE INDEX agent_runs_tenant ON agent_runs(tenant_id, status, lease_until);
CREATE INDEX agent_runs_history ON agent_runs(agent_id, created_at);
CREATE UNIQUE INDEX agent_runs_running ON agent_runs(tenant_id) WHERE status = 'running';

CREATE TABLE agent_attempts (
    run_id UUID NOT NULL REFERENCES agent_runs(id) ON DELETE CASCADE,
    fence BIGINT NOT NULL,
    started_at BIGINT NOT NULL,
    status TEXT NOT NULL,
    PRIMARY KEY (run_id, fence)
);

CREATE TABLE agent_actions (
    id UUID PRIMARY KEY NOT NULL,
    run_id UUID NOT NULL UNIQUE,
    status TEXT NOT NULL,
    expires_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    data TEXT NOT NULL
);
CREATE INDEX agent_actions_expiry ON agent_actions(status, expires_at);
CREATE INDEX agent_actions_recovery ON agent_actions(status, updated_at);

CREATE TABLE agent_chunks (
    tenant_id UUID NOT NULL REFERENCES tenants(id) ON DELETE CASCADE,
    owner_id UUID NOT NULL REFERENCES entities(id) ON DELETE CASCADE,
    source_id UUID NOT NULL REFERENCES resources(id) ON DELETE CASCADE,
    revision BIGINT NOT NULL,
    sha256 TEXT NOT NULL,
    parser TEXT NOT NULL,
    start_offset BIGINT NOT NULL,
    end_offset BIGINT NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (tenant_id, owner_id, source_id, start_offset)
);
CREATE INDEX agent_chunks_source ON agent_chunks(source_id);

-- A physical purge must not erase evidence of a possible external effect.
-- Preserve redacted receipts even after the parent run no longer exists.
CREATE FUNCTION agent_redact_action_after_purge() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE agent_actions
       SET status = CASE WHEN status = 'dispatching' THEN 'outcome_unknown'
                         WHEN status IN ('approved', 'awaiting_approval') THEN 'cancelled'
                         ELSE status END,
           data = (data::jsonb - 'preview')::text
     WHERE run_id = OLD.id;
    RETURN OLD;
END
$$;
CREATE TRIGGER agent_redact_on_purge AFTER DELETE ON agent_runs
FOR EACH ROW EXECUTE FUNCTION agent_redact_action_after_purge();
