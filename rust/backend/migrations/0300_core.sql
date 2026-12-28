-- One row for each operation ID that a user has used. It is claimed before
-- anything else in a command, so two copies of one command run one after the
-- other. No foreign key: a lock on the user's row must not come first.
CREATE TABLE receipts (
    user_id text NOT NULL,
    op text NOT NULL,
    digest bytea NOT NULL CHECK (octet_length(digest) = 32),
    -- Null until the command commits. A row can commit without an output only
    -- as a fence.
    output jsonb,
    -- Commands from older epochs than this may no longer commit.
    fence bigint NOT NULL DEFAULT 0,
    created_at bigint NOT NULL,
    PRIMARY KEY (user_id, op)
);
CREATE INDEX receipts_age ON receipts (created_at);

CREATE TABLE stream_heads (
    stream text PRIMARY KEY,
    head bigint NOT NULL CHECK (head > 0)
);
-- `data` holds references, never message text: this table isn't encrypted.
CREATE TABLE stream_events (
    stream text NOT NULL,
    seq bigint NOT NULL,
    kind text NOT NULL,
    data jsonb NOT NULL,
    created_at bigint NOT NULL,
    PRIMARY KEY (stream, seq)
);
CREATE INDEX stream_events_age ON stream_events (created_at);

CREATE TABLE jobs (
    id text PRIMARY KEY,
    kind text NOT NULL,
    -- At most one job of a kind has a given key.
    key text,
    payload jsonb NOT NULL,
    state text NOT NULL DEFAULT 'queued' CHECK (state IN ('queued', 'running', 'dead')),
    -- Asked for again while it was running. It runs once more afterwards.
    again boolean NOT NULL DEFAULT false,
    run_at bigint NOT NULL,
    attempts integer NOT NULL DEFAULT 0,
    lease text,
    lease_until bigint,
    error text,
    created_at bigint NOT NULL,
    CHECK ((state = 'running') = (lease IS NOT NULL)),
    CHECK ((lease IS NULL) = (lease_until IS NULL))
);
CREATE UNIQUE INDEX jobs_key ON jobs (kind, key) WHERE key IS NOT NULL;
CREATE INDEX jobs_due ON jobs (run_at) WHERE state = 'queued';
CREATE INDEX jobs_leased ON jobs (lease_until) WHERE state = 'running';

CREATE TABLE rate_limits (
    key text PRIMARY KEY,
    tokens double precision NOT NULL,
    at bigint NOT NULL
);
