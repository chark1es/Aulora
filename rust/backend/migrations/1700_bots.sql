-- A bot acts through a row in users and one in members. What it may do is
-- access's part of members, and it is switched off by users.disabled_at.
-- Nothing here repeats that.
CREATE TABLE bots (
    id text PRIMARY KEY,
    user_id text NOT NULL UNIQUE REFERENCES users,
    name text NOT NULL,
    description text,
    created_by text NOT NULL,
    created_at bigint NOT NULL,
    -- The newest row in bot_revisions, and the one that the server runs.
    revision bigint NOT NULL,
    deployed bigint,
    -- Another number makes the runner start the program again.
    restarts bigint NOT NULL DEFAULT 0,
    -- SHA-256 of random tokens. The runner gets one of its own for each start.
    token_hash bytea UNIQUE CHECK (octet_length(token_hash) = 32),
    token_hint text,
    hosted_hash bytea UNIQUE CHECK (octet_length(hosted_hash) = 32),
    status text NOT NULL DEFAULT 'stopped'
        CHECK (status IN ('stopped', 'starting', 'running', 'crashed')),
    status_message text,
    status_at bigint NOT NULL,
    -- The row stays, so that its messages keep their name.
    deleted_at bigint,
    CHECK ((token_hash IS NULL) = (token_hint IS NULL)),
    CHECK (deleted_at IS NULL OR (token_hash IS NULL AND hosted_hash IS NULL AND deployed IS NULL))
);
CREATE UNIQUE INDEX bots_name ON bots (lower(name)) WHERE deleted_at IS NULL;

-- Each state of a bot's code and environment. Never changed.
CREATE TABLE bot_revisions (
    bot_id text NOT NULL REFERENCES bots,
    revision bigint NOT NULL,
    language text NOT NULL CHECK (language IN ('typescript', 'python')),
    -- A sealed JSON object, as in 1.x. Null without variables.
    env text,
    author text NOT NULL,
    -- The MCP token that made it.
    mcp_token text,
    created_at bigint NOT NULL,
    PRIMARY KEY (bot_id, revision)
);
-- A file belongs to every revision from `since` up to, but without, `until`.
CREATE TABLE bot_files (
    id text PRIMARY KEY,
    bot_id text NOT NULL REFERENCES bots,
    path text NOT NULL,
    -- Sealed, as in 1.x.
    content text NOT NULL,
    bytes integer NOT NULL,
    since bigint NOT NULL,
    until bigint CHECK (until > since)
);
CREATE UNIQUE INDEX bot_files_newest ON bot_files (bot_id, path) WHERE until IS NULL;
CREATE INDEX bot_files_bot ON bot_files (bot_id, since);

-- What hosted programs printed. Sealed, and only the newest lines are kept.
CREATE TABLE bot_logs (
    n bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    bot_id text NOT NULL REFERENCES bots,
    stream text NOT NULL CHECK (stream IN ('stdout', 'stderr', 'system')),
    line text NOT NULL,
    at bigint NOT NULL
);
CREATE INDEX bot_logs_bot ON bot_logs (bot_id, n);

-- For bots that ask instead of listening. Written with each message, without a
-- place, so that senders never wait for each other here. Whoever asks first
-- afterwards gives out the places.
CREATE TABLE bot_events (
    n bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    seq bigint UNIQUE,
    kind text NOT NULL CHECK (kind IN ('posted', 'edited', 'deleted', 'added', 'removed')),
    channel_id text NOT NULL,
    message_id text NOT NULL,
    -- Who did it. For a deletion the author, as in 1.x.
    user_id text NOT NULL,
    -- For a reaction, sealed for its message.
    emoji text,
    at bigint NOT NULL
);
CREATE INDEX bot_events_new ON bot_events (n) WHERE seq IS NULL;
CREATE INDEX bot_events_age ON bot_events (at);
CREATE TABLE bot_event_places (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    last bigint NOT NULL DEFAULT 0,
    -- Everything up to here may be gone.
    pruned bigint NOT NULL DEFAULT 0
);
INSERT INTO bot_event_places DEFAULT VALUES;

CREATE TABLE bot_runner (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    seen_at bigint
);
INSERT INTO bot_runner DEFAULT VALUES;

-- What lets an AI client work on bots. It never holds more than its creator does
-- at that moment.
CREATE TABLE mcp_tokens (
    id text PRIMARY KEY,
    name text NOT NULL,
    token_hash bytea NOT NULL UNIQUE CHECK (octet_length(token_hash) = 32),
    token_hint text NOT NULL,
    scope text NOT NULL CHECK (scope IN ('read', 'write')),
    -- Null is every bot.
    bots text[],
    created_by text NOT NULL,
    created_at bigint NOT NULL,
    expires_at bigint NOT NULL,
    last_used_at bigint
);
CREATE INDEX mcp_tokens_creator ON mcp_tokens (created_by);
CREATE INDEX mcp_tokens_expiry ON mcp_tokens (expires_at);
