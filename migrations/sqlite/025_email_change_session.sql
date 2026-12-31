-- SQLite counterpart of migrations/025_email_change_session.sql.
--
-- Deleting a session looks here for the email changes asked for in it: all of
-- the table for each session, without this.
CREATE INDEX idx_email_change_tokens_session ON email_change_tokens(session_id);
