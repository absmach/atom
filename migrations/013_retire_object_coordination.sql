-- Object coordination (`commitObjectChanges` batches and object leases on
-- entities and resources) is retired: change requests and leases come back
-- addressing the app's records. Revisions on entities and resources stay.

DROP TRIGGER principals_purge_leases ON principals;
DROP TRIGGER resources_purge_leases ON resources;
DROP FUNCTION purge_object_leases();
DROP TABLE object_leases;
DROP TABLE object_change_requests;
