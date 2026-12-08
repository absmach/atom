-- Every caller's id, with its kind. A caller's own record lives in the table
-- the app's Neutron project generates for its kind (`user`, `device`, ...),
-- whose id references this row with the same kind; Atom's sign-in tables
-- reference this table. Deleting a row here deletes the caller everywhere.
-- It holds nothing else: what describes a caller is in its kind's table.
CREATE TABLE principals (
    id   UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    kind TEXT NOT NULL,
    UNIQUE (id, kind)
);
