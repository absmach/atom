CREATE TABLE device_binding_codes (
    device_id UUID PRIMARY KEY REFERENCES entities(id) ON DELETE CASCADE,
    code_digest BYTEA NOT NULL UNIQUE CHECK (octet_length(code_digest) = 32)
);

CREATE FUNCTION remove_deleted_device_binding_code() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM device_binding_codes WHERE device_id = NEW.id;
    RETURN NEW;
END;
$$;

CREATE TRIGGER remove_deleted_device_binding_code
AFTER UPDATE OF deleted_at ON entities
FOR EACH ROW WHEN (OLD.deleted_at IS NULL AND NEW.deleted_at IS NOT NULL)
EXECUTE FUNCTION remove_deleted_device_binding_code();
