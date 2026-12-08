-- Spike (branch neutron-no-core): callers move out of the generic `entities`
-- table into the tables Atom's Neutron project generates for each kind
-- (`human`, `device`), registered in `principals`.
--
-- `entities` is kept as `legacy_entities` so its rows can be copied into the
-- kind tables when Atom installs its Neutron project at startup; Atom then
-- reads callers through an `entities` view over them. Every foreign key that
-- pointed at `entities` points at `principals` instead, with the same
-- ON DELETE rule.
ALTER TABLE entities RENAME TO legacy_entities;

INSERT INTO principals (id, kind) SELECT id, kind FROM legacy_entities;

DO $$
DECLARE
    fk record;
BEGIN
    FOR fk IN
        SELECT c.conname,
               c.conrelid::regclass AS tbl,
               a.attname AS col,
               c.confdeltype
        FROM pg_constraint c
        JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = c.conkey[1]
        WHERE c.contype = 'f'
          AND c.confrelid = 'legacy_entities'::regclass
          AND c.conrelid <> 'legacy_entities'::regclass
          AND array_length(c.conkey, 1) = 1
    LOOP
        EXECUTE format('ALTER TABLE %s DROP CONSTRAINT %I', fk.tbl, fk.conname);
        EXECUTE format(
            'ALTER TABLE %s ADD CONSTRAINT %I FOREIGN KEY (%I) REFERENCES principals (id) ON DELETE %s',
            fk.tbl, fk.conname, fk.col,
            CASE fk.confdeltype
                WHEN 'c' THEN 'CASCADE'
                WHEN 'n' THEN 'SET NULL'
                WHEN 'd' THEN 'SET DEFAULT'
                WHEN 'r' THEN 'RESTRICT'
                ELSE 'NO ACTION'
            END);
    END LOOP;
END $$;
