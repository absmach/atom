-- A retry key is its caller's, or that of a job and its record when a write is
-- made for the job: the next server that has the job may sign in as another,
-- and sends the same again. So the owner is no principal any more.

ALTER TABLE write_keys DROP CONSTRAINT write_keys_caller_id_fkey;
ALTER TABLE write_keys RENAME COLUMN caller_id TO owner_id;
