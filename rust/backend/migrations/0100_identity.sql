-- The accounts and sessions that every command needs. The identity feature
-- adds credentials, factors and verification in its own migrations.
-- Times are milliseconds since 1970, as in 1.x.
CREATE TABLE users (
    id text PRIMARY KEY,
    created_at bigint NOT NULL,
    -- Deleted or blocked. No session of a disabled account works.
    disabled_at bigint
);
CREATE TABLE sessions (
    id text PRIMARY KEY,
    user_id text NOT NULL REFERENCES users,
    -- SHA-256 of the bearer token. The token itself is never stored.
    token_hash bytea NOT NULL UNIQUE CHECK (octet_length(token_hash) = 32),
    created_at bigint NOT NULL,
    expires_at bigint NOT NULL,
    revoked_at bigint
);
CREATE INDEX sessions_user ON sessions (user_id);
