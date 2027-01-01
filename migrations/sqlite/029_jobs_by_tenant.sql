-- SQLite counterpart of migrations/029_jobs_by_tenant.sql.

-- The next job of one tenant that is due, however many of other tenants are
-- due before it. It serves the deletion of a tenant as well, as the index in
-- its place did.
CREATE INDEX idx_jobs_tenant_next ON jobs (tenant_id, name, due_at);
DROP INDEX idx_jobs_tenant;
