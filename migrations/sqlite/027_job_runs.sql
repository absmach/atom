-- SQLite counterpart of migrations/027_job_runs.sql.
--
-- A run of a job has an id of its own, which other services know it by. It was
-- made of the time of its start, and two starts can have the same. SQLite adds
-- no column with such a default, so the table is made again.
CREATE TABLE jobs_new (
    name       TEXT    NOT NULL,
    target_id  BLOB    NOT NULL,
    tenant_id  BLOB    REFERENCES tenants(id) ON DELETE CASCADE,
    -- Who made the write or called the operation that started it, if anyone.
    actor_id   BLOB,
    -- 1 when a caller or the clock started it, one more after another job.
    step       INTEGER NOT NULL DEFAULT 1,
    -- When it may be taken next: its time, the end of the claim of who runs
    -- it, or of the pause after it went wrong.
    due_at     TEXT    NOT NULL,
    claim_id   BLOB,
    -- The same each time it is tried, and another once it is started again.
    run_id     BLOB    NOT NULL DEFAULT (unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6)))),
    attempts   INTEGER NOT NULL DEFAULT 0,
    -- What went wrong last, and since when nobody tries again.
    error      TEXT,
    failed_at  TEXT,
    created_at TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z'),
    PRIMARY KEY (name, target_id)
);

INSERT INTO jobs_new (name, target_id, tenant_id, actor_id, step, due_at, claim_id, attempts, error, failed_at, created_at)
SELECT name, target_id, tenant_id, actor_id, step, due_at, claim_id, attempts, error, failed_at, created_at FROM jobs;
DROP INDEX idx_jobs_due;
DROP TABLE jobs;
ALTER TABLE jobs_new RENAME TO jobs;

-- The next one of each job that is due, however many of others are due before
-- it or wait for later.
CREATE INDEX idx_jobs_next ON jobs (name, due_at) WHERE failed_at IS NULL;
CREATE INDEX idx_jobs_failed ON jobs (failed_at) WHERE failed_at IS NOT NULL;
CREATE INDEX idx_jobs_tenant ON jobs (tenant_id);
