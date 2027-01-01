-- What the app's jobs are to do: for each job and record one row, from when it
-- is started until it is done. Starting it again moves the row. One that is
-- done is deleted, and the audit log has what it did.
--
-- The clock of a job that comes again in each tenant is a row too, on the
-- record 0: when it is due, it starts the job in each tenant.
CREATE TABLE jobs (
    name       TEXT        NOT NULL,
    target_id  UUID        NOT NULL,
    tenant_id  UUID        REFERENCES tenants(id) ON DELETE CASCADE,
    -- Who made the write or called the operation that started it, if anyone.
    actor_id   UUID,
    -- 1 when a caller or the clock started it, one more after another job.
    step       INTEGER     NOT NULL DEFAULT 1,
    -- When it may be taken next: its time, the end of the claim of who runs
    -- it, or of the pause after it went wrong.
    due_at     TIMESTAMPTZ NOT NULL,
    claim_id   UUID,
    attempts   INTEGER     NOT NULL DEFAULT 0,
    -- What went wrong last, and since when nobody tries again.
    error      TEXT,
    failed_at  TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (name, target_id)
);

CREATE INDEX idx_jobs_due ON jobs (due_at) WHERE failed_at IS NULL;
CREATE INDEX idx_jobs_failed ON jobs (failed_at) WHERE failed_at IS NOT NULL;
CREATE INDEX idx_jobs_tenant ON jobs (tenant_id);
