-- SQLite counterpart of migrations/024_covered_indexes.sql.
--
-- Indexes whose columns begin another index or key of the same table: every
-- write kept both, and no query needs them.

DROP INDEX idx_audit_tenant;
DROP INDEX idx_audit_target;
DROP INDEX idx_audit_event;
DROP INDEX idx_entity_emails_entity;
DROP INDEX idx_ownerships_owner;
DROP INDEX idx_certificate_issuance_requests_credential;
DROP INDEX idx_certificate_renewals_replacement;

-- On the id alone, which is the primary key.
DROP INDEX idx_sessions_active;
DROP INDEX idx_auth_exchange_codes_active;
DROP INDEX idx_email_verification_tokens_active;
DROP INDEX idx_oauth_login_states_active;
DROP INDEX idx_tenant_invitations_token_active;
