-- Scheduled calls, as in 1.x. Titles, descriptions and guests' names are sealed
-- under the ID of their row, so an imported row keeps its ID.
CREATE TABLE meetings (
    id text PRIMARY KEY,
    title text NOT NULL,
    description text,
    starts_at bigint NOT NULL,
    -- Null is four hours.
    duration_minutes bigint CHECK (duration_minutes > 0),
    lead_minutes bigint NOT NULL CHECK (lead_minutes >= 0),
    -- Null is a room of its own.
    channel_id text REFERENCES channels ON DELETE CASCADE,
    invite_only boolean NOT NULL,
    locked boolean NOT NULL DEFAULT false,
    created_by text NOT NULL REFERENCES users,
    status text NOT NULL CHECK (status IN ('scheduled', 'open', 'ended', 'cancelled')),
    -- Its newest call. No foreign key, because calls are deleted soon after their
    -- end. One that isn't live any more means nothing.
    call_id text,
    created_at bigint NOT NULL,
    updated_at bigint NOT NULL,
    cancelled_at bigint,
    ended_at bigint,
    CHECK (channel_id IS NOT NULL OR invite_only)
);
-- A room never belongs to two meetings.
CREATE UNIQUE INDEX meetings_call ON meetings (call_id) WHERE call_id IS NOT NULL;
CREATE INDEX meetings_start ON meetings (starts_at, id);
CREATE INDEX meetings_live ON meetings (starts_at) WHERE status IN ('scheduled', 'open');
CREATE INDEX meetings_creator ON meetings (created_by, starts_at);

CREATE TABLE meeting_people (
    meeting_id text NOT NULL REFERENCES meetings ON DELETE CASCADE,
    user_id text NOT NULL REFERENCES users,
    PRIMARY KEY (meeting_id, user_id)
);
CREATE INDEX meeting_people_user ON meeting_people (user_id);
CREATE TABLE meeting_roles (
    meeting_id text NOT NULL REFERENCES meetings ON DELETE CASCADE,
    role_id text NOT NULL REFERENCES roles ON DELETE CASCADE,
    PRIMARY KEY (meeting_id, role_id)
);
CREATE INDEX meeting_roles_role ON meeting_roles (role_id);

-- Who waits at the door, and whom a host has let in or turned away.
CREATE TABLE meeting_waiting (
    meeting_id text NOT NULL REFERENCES meetings ON DELETE CASCADE,
    user_id text NOT NULL REFERENCES users,
    kind text NOT NULL CHECK (kind IN ('early', 'knock')),
    state text NOT NULL CHECK (state IN ('waiting', 'admitted', 'declined')),
    requested_at bigint NOT NULL,
    expires_at bigint NOT NULL,
    decided_by text,
    PRIMARY KEY (meeting_id, user_id)
);
CREATE INDEX meeting_waiting_user ON meeting_waiting (user_id);
CREATE INDEX meeting_waiting_expiry ON meeting_waiting (expires_at);

-- Who wants a meeting in their own calendar, and in which zone.
CREATE TABLE meeting_copies (
    meeting_id text NOT NULL REFERENCES meetings ON DELETE CASCADE,
    user_id text NOT NULL REFERENCES users,
    zone text NOT NULL,
    PRIMARY KEY (meeting_id, user_id)
);
CREATE INDEX meeting_copies_user ON meeting_copies (user_id);

CREATE TABLE guest_links (
    id text PRIMARY KEY,
    -- SHA-256 of the code. The code itself is never stored.
    code_hash bytea NOT NULL UNIQUE CHECK (octet_length(code_hash) = 32),
    -- A link for a meeting has no channel here, also if the meeting has one.
    channel_id text REFERENCES channels ON DELETE CASCADE,
    meeting_id text REFERENCES meetings ON DELETE CASCADE,
    created_by text NOT NULL,
    created_at bigint NOT NULL,
    expires_at bigint NOT NULL,
    max_uses integer NOT NULL CHECK (max_uses > 0),
    uses integer NOT NULL DEFAULT 0 CHECK (uses >= 0),
    revoked_at bigint,
    label text,
    CHECK (num_nonnulls(channel_id, meeting_id) = 1)
);
CREATE INDEX guest_links_channel ON guest_links (channel_id, created_at);
CREATE INDEX guest_links_meeting ON guest_links (meeting_id, created_at);
CREATE INDEX guest_links_creator ON guest_links (created_by, created_at);

-- Browsers of guests who were removed, by the SHA-256 of their ID.
CREATE TABLE guest_blocks (
    link_id text NOT NULL REFERENCES guest_links ON DELETE CASCADE,
    client_hash bytea NOT NULL CHECK (octet_length(client_hash) = 32),
    PRIMARY KEY (link_id, client_hash)
);

-- One request to join, and the guest's session once it is granted.
CREATE TABLE guests (
    id text PRIMARY KEY,
    link_id text NOT NULL REFERENCES guest_links ON DELETE CASCADE,
    token_hash bytea NOT NULL UNIQUE CHECK (octet_length(token_hash) = 32),
    name text NOT NULL,
    affiliation text,
    client text,
    status text NOT NULL
        CHECK (status IN ('pending', 'admitted', 'denied', 'removed', 'left', 'displaced',
            'expired')),
    -- The one call that they asked to join.
    call_id text,
    requested_at bigint NOT NULL,
    admitted_at bigint,
    admitted_by text,
    -- When they were denied or removed.
    refused_at bigint,
    expires_at bigint NOT NULL
);
CREATE INDEX guests_link ON guests (link_id, status);
CREATE INDEX guests_call ON guests (call_id, status);
CREATE INDEX guests_expiry ON guests (expires_at);
