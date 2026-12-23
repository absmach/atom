-- A token's scope may name an action of the app's own, such as `publish` on a
-- channel. Which those are only the app knows: Atom checks it when the scope is
-- made.

ALTER TABLE access_token_scopes DROP CONSTRAINT access_token_scopes_action_check;
ALTER TABLE access_token_scopes ADD CONSTRAINT access_token_scopes_action_check CHECK (action <> '');
