-- Spike (branch neutron-no-core): callers leave `entities` on PostgreSQL
-- only for now. SQLite cannot re-point foreign keys without rebuilding every
-- table that holds one; that comes with the rest of the move.
SELECT 1;
