-- A run of a job has an id of its own, which other services know it by. It was
-- made of the time of its start, and two starts can have the same.
ALTER TABLE jobs ADD COLUMN run_id UUID NOT NULL DEFAULT gen_random_uuid();

-- The next one of each job that is due, however many of others are due before
-- it or wait for later.
CREATE INDEX idx_jobs_next ON jobs (name, due_at) WHERE failed_at IS NULL;
DROP INDEX idx_jobs_due;
