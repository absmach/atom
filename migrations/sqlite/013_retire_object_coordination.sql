-- SQLite counterpart of migrations/013_retire_object_coordination.sql: object
-- coordination is retired; revisions on entities and resources stay.

DROP TRIGGER principals_purge_leases;
DROP TRIGGER resources_purge_leases;
DROP TABLE object_leases;
DROP TABLE object_change_requests;
