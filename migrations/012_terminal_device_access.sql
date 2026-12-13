CREATE TABLE device_owners (
    device_id UUID NOT NULL PRIMARY KEY REFERENCES entities(id) ON DELETE CASCADE,
    owner_user_id UUID NOT NULL REFERENCES entities(id) ON DELETE CASCADE,
    channel_id UUID NOT NULL REFERENCES resources(id) ON DELETE CASCADE,
    bound_at TIMESTAMPTZ NOT NULL,
    device_policy_id UUID REFERENCES direct_policies(id) ON DELETE SET NULL,
    channel_policy_id UUID REFERENCES direct_policies(id) ON DELETE SET NULL
);

CREATE INDEX device_owners_by_user ON device_owners (owner_user_id);

CREATE TABLE device_shares (
    id UUID NOT NULL PRIMARY KEY,
    device_id UUID NOT NULL REFERENCES entities(id) ON DELETE CASCADE,
    shared_by UUID NOT NULL REFERENCES entities(id) ON DELETE CASCADE,
    recipient_user_id UUID NOT NULL REFERENCES entities(id) ON DELETE CASCADE,
    access_level TEXT NOT NULL CHECK (access_level = 'read_only'),
    status TEXT NOT NULL CHECK (status IN ('pending', 'active', 'revoked')),
    created_at TIMESTAMPTZ NOT NULL,
    CHECK (shared_by <> recipient_user_id)
);

CREATE UNIQUE INDEX device_shares_live_recipient ON device_shares (device_id, recipient_user_id) WHERE status <> 'revoked';
CREATE INDEX device_shares_by_recipient ON device_shares (recipient_user_id, status);

CREATE TABLE device_share_policies (
    share_id UUID NOT NULL REFERENCES device_shares(id) ON DELETE CASCADE,
    atom_policy_id UUID NOT NULL REFERENCES direct_policies(id) ON DELETE CASCADE,
    PRIMARY KEY (share_id, atom_policy_id)
);
