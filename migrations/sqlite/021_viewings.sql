-- SQLite counterpart of migrations/021_viewings.sql.

CREATE TABLE viewings (
    session_id        BLOB PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
    entity_id         BLOB NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    viewer_id         BLOB NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    viewer_session_id BLOB NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    reason            TEXT NOT NULL,
    created_at        TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z')
);

CREATE INDEX idx_viewings_entity ON viewings(entity_id, created_at);
CREATE INDEX idx_viewings_viewer ON viewings(viewer_id);
CREATE INDEX idx_viewings_viewer_session ON viewings(viewer_session_id);
