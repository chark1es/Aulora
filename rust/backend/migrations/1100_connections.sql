-- One account at another service for each person and service. The ID stays the
-- same while someone reconnects, because Drive links refer to it.
CREATE TABLE connections (
    id text PRIMARY KEY,
    user_id text NOT NULL REFERENCES users,
    service text NOT NULL CHECK (service IN ('github', 'google_calendar', 'google_drive')),
    -- The service's own ID for the account. Null only for a token from 1.x.
    account_id text,
    -- Sealed.
    account_name text,
    scopes text[] NOT NULL DEFAULT '{}',
    lost text CHECK (lost IN ('revoked', 'retired')),
    -- The access and refresh token, sealed together. Gone once the grant is.
    tokens text,
    -- Null if the access token doesn't expire.
    token_expires_at bigint,
    -- Whoever holds the lease refreshes the token, and nobody else.
    lease text,
    lease_until bigint,
    -- The service asked for a pause, or it didn't answer this many times.
    strikes integer NOT NULL DEFAULT 0,
    resting_until bigint,
    created_at bigint NOT NULL,
    updated_at bigint NOT NULL,
    UNIQUE (user_id, service),
    CHECK ((lost IS NULL) = (tokens IS NOT NULL)),
    CHECK (tokens IS NULL OR account_id IS NOT NULL),
    CHECK ((lease IS NULL) = (lease_until IS NULL))
);
CREATE INDEX connections_account ON connections (service, account_id);

-- One way through the browser. Each digest below is of a random secret that
-- works once, and is cleared by its use.
CREATE TABLE connection_visits (
    id text PRIMARY KEY,
    user_id text NOT NULL REFERENCES users,
    session_id text NOT NULL,
    service text NOT NULL,
    access text NOT NULL CHECK (access IN ('read', 'write')),
    return_to text NOT NULL,
    tx text NOT NULL,
    -- SHA-256 of the client's verifier.
    challenge bytea NOT NULL CHECK (octet_length(challenge) = 32),
    -- 1. The address that the client opens.
    ticket_hash bytea UNIQUE,
    -- 2. At the service. Both have to come back together.
    state_hash bytea UNIQUE,
    cookie_hash bytea,
    -- 3. Back again. The browser brings this to the client.
    code_hash bytea UNIQUE,
    -- What the service gave: account, scopes, tokens and picked files, sealed.
    gift text,
    account_id text,
    -- 4. The client has it and asks the person.
    collected boolean NOT NULL DEFAULT false,
    expires_at bigint NOT NULL
);
CREATE INDEX connection_visits_age ON connection_visits (expires_at);
CREATE INDEX connection_visits_user ON connection_visits (user_id);

-- Grants to give back at the service. No reference to the person, because
-- their account may be deleted by then.
CREATE TABLE connection_revocations (
    id text PRIMARY KEY,
    service text NOT NULL,
    account_id text NOT NULL,
    -- Sealed.
    tokens text NOT NULL,
    token_expires_at bigint,
    -- Only this token, because the same account got a newer one.
    replaced boolean NOT NULL DEFAULT false,
    -- Google's notification channels to stop first: [{"id", "resourceId"}].
    channels jsonb NOT NULL DEFAULT '[]',
    -- Set before the service is asked.
    started_at bigint,
    created_at bigint NOT NULL
);
CREATE INDEX connection_revocations_account ON connection_revocations (service, account_id);

-- Files that someone picked for Aulora in Google Drive, for the Drive feature
-- to link.
CREATE TABLE connection_picks (
    connection_id text NOT NULL REFERENCES connections ON DELETE CASCADE,
    file_id text NOT NULL,
    picked_at bigint NOT NULL,
    PRIMARY KEY (connection_id, file_id)
);
