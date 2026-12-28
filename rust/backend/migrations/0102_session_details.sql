ALTER TABLE sessions
    ADD COLUMN device text,
    ADD COLUMN platform text,
    -- Written at most every five minutes.
    ADD COLUMN seen_at bigint,
    -- The last time that this session proved who it is, and with what.
    ADD COLUMN proven_at bigint,
    ADD COLUMN proven_by text CHECK (proven_by IN ('password', 'provider', 'factor'));
CREATE INDEX sessions_expiry ON sessions (expires_at) WHERE revoked_at IS NULL;
