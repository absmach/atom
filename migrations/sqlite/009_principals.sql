-- Every caller's id, with its kind (see the PostgreSQL migration of the same
-- name).
CREATE TABLE principals (
    id BLOB PRIMARY KEY NOT NULL DEFAULT (unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6)))),
    kind TEXT NOT NULL,
    UNIQUE (id, kind)
);
