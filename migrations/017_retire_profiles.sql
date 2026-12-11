-- Entity profiles go: what an app's records hold is its Cedar schema, and
-- Atom's callers keep no attributes of their own. The `entities` view keeps
-- its (always NULL) profile columns until every reader moves to the callers'
-- tables.

DROP TABLE profile_versions;
DROP TABLE profiles;
