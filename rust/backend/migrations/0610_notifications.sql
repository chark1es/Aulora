-- What wakes someone's devices. Personal, and never shown to anyone else.
CREATE TABLE notification_preferences (
    id text NOT NULL UNIQUE,
    user_id text NOT NULL REFERENCES users,
    -- Null for the whole workspace.
    channel_id text REFERENCES channels ON DELETE CASCADE,
    -- Null follows the workspace, or its default.
    level text CHECK (level IN ('all', 'mentions', 'nothing')),
    -- The largest number stands for ever.
    muted_until bigint,
    no_broadcasts boolean,
    -- What Do Not Disturb silences. Only for the whole workspace.
    dnd text CHECK (dnd IN ('broadcasts', 'all_but_calls', 'everything')),
    CHECK (channel_id IS NULL OR dnd IS NULL),
    UNIQUE NULLS NOT DISTINCT (user_id, channel_id)
);

CREATE TABLE devices (
    id text PRIMARY KEY,
    user_id text NOT NULL REFERENCES users,
    -- Null only for a device from 1.x that hasn't signed in here yet. It isn't
    -- woken before it has.
    session_id text UNIQUE,
    platform text NOT NULL,
    -- How it is woken. Null if it can't be.
    kind text CHECK (kind IN ('web', 'ios', 'android', 'unified_push')),
    -- Sealed: whoever has a push address can use it.
    address text,
    address_hash bytea UNIQUE CHECK (octet_length(address_hash) = 32),
    created_at bigint NOT NULL,
    seen_at bigint NOT NULL,
    CHECK ((kind IS NULL) = (address IS NULL)),
    CHECK ((kind IS NULL) = (address_hash IS NULL))
);
CREATE INDEX devices_user ON devices (user_id);
CREATE INDEX devices_seen ON devices (seen_at);

-- Something that people should hear about. IDs only. The job that spreads it
-- works out the recipients, page by page.
CREATE TABLE notices (
    id text PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('message', 'ring', 'missed_call', 'meeting', 'card')),
    subject text NOT NULL,
    channel_id text REFERENCES channels ON DELETE CASCADE,
    -- Never woken by it.
    sender text,
    audience jsonb NOT NULL,
    -- For these people it is over.
    withdrawn text[] NOT NULL DEFAULT '{}',
    created_at bigint NOT NULL,
    expires_at bigint NOT NULL,
    -- The last person of the pages that are written.
    reached text,
    spread boolean NOT NULL DEFAULT false,
    done boolean NOT NULL DEFAULT false
);
CREATE INDEX notices_subject ON notices (subject);
CREATE INDEX notices_age ON notices (created_at);
CREATE INDEX notices_open ON notices (created_at) WHERE NOT done;

-- One row for each device and notice, so that no device is woken twice. It says
-- 'sent' from just before the request. After a crash nobody knows whether the
-- request left, and then it isn't repeated.
CREATE TABLE wakes (
    notice_id text NOT NULL REFERENCES notices ON DELETE CASCADE,
    -- No foreign key: someone who signs out and in again has a new device, and
    -- can still open the notification that is waiting on the old one.
    device_id text NOT NULL,
    user_id text NOT NULL REFERENCES users,
    reason text NOT NULL CHECK (reason IN ('message', 'mention', 'everyone', 'here', 'call')),
    -- Whose preferences apply. Not always the channel of the notice.
    place text,
    state text NOT NULL DEFAULT 'waiting' CHECK (state IN ('waiting', 'sent', 'dropped')),
    attempts integer NOT NULL DEFAULT 0,
    next_at bigint NOT NULL,
    PRIMARY KEY (notice_id, device_id)
);
CREATE INDEX wakes_waiting ON wakes (notice_id, next_at) WHERE state = 'waiting';
CREATE INDEX wakes_device ON wakes (device_id);
CREATE INDEX wakes_user ON wakes (user_id);
