CREATE TABLE device_binding_codes (
    device_id BLOB NOT NULL PRIMARY KEY REFERENCES entities(id) ON DELETE CASCADE,
    code_digest BLOB NOT NULL UNIQUE CHECK (length(code_digest) = 32)
);

CREATE TRIGGER remove_deleted_device_binding_code
AFTER UPDATE OF deleted_at ON entities
FOR EACH ROW WHEN OLD.deleted_at IS NULL AND NEW.deleted_at IS NOT NULL
BEGIN
    DELETE FROM device_binding_codes WHERE device_id = NEW.id;
END;
