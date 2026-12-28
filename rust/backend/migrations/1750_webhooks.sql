CREATE TABLE webhooks (
    id text PRIMARY KEY,
    -- The author of its messages. It isn't a member and can't sign in.
    user_id text NOT NULL UNIQUE REFERENCES users,
    -- No foreign key: without its channel a webhook posts nowhere, and its name
    -- is still needed.
    channel_id text NOT NULL,
    name text NOT NULL,
    -- SHA-256 of the random secret in the address, exactly as in 1.x.
    token_hash bytea UNIQUE CHECK (octet_length(token_hash) = 32),
    token_hint text,
    created_by text NOT NULL,
    created_at bigint NOT NULL,
    last_used_at bigint,
    -- The row stays, so that its messages keep their name.
    deleted_at bigint,
    CHECK ((token_hash IS NULL) = (token_hint IS NULL)),
    CHECK (deleted_at IS NULL OR token_hash IS NULL)
);
CREATE INDEX webhooks_channel ON webhooks (channel_id) WHERE deleted_at IS NULL;
