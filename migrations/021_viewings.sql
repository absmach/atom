-- A superadmin reads as a user for a few minutes. The user's session of that
-- time is `session_id`; it holds only while `viewer_session_id`, the
-- superadmin's own, does.

CREATE TABLE viewings (
    session_id        UUID PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
    entity_id         UUID NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    viewer_id         UUID NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    viewer_session_id UUID NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    reason            TEXT NOT NULL,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX idx_viewings_entity ON viewings(entity_id, created_at);
CREATE INDEX idx_viewings_viewer ON viewings(viewer_id);
CREATE INDEX idx_viewings_viewer_session ON viewings(viewer_session_id);
