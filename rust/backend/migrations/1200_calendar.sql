-- A person's calendars at Google, and what was read from them. All of it goes
-- with the connection.
CREATE TABLE calendars (
    id text PRIMARY KEY,
    connection_id text NOT NULL REFERENCES connections ON DELETE CASCADE,
    -- Google's ID, mostly an address.
    external_id text NOT NULL,
    -- Name and color, sealed.
    details text NOT NULL,
    time_zone text NOT NULL,
    role text NOT NULL CHECK (role IN ('free_busy', 'reader', 'writer', 'owner')),
    is_primary boolean NOT NULL,
    selected boolean NOT NULL,
    -- Continues after the last complete read.
    sync_token text,
    -- Continues in the middle of a read.
    page_token text,
    -- Names the full read that is going on. Events that it doesn't bring are
    -- removed at its end, and not before.
    full_run text,
    -- Full reads start here.
    since bigint,
    synced_at bigint,
    due_at bigint NOT NULL,
    -- Google refused notifications. Not asked again before this.
    watch_after bigint NOT NULL DEFAULT 0,
    UNIQUE (connection_id, external_id)
);
CREATE INDEX calendars_due ON calendars (due_at) WHERE selected;

CREATE TABLE calendar_lists (
    connection_id text PRIMARY KEY REFERENCES connections ON DELETE CASCADE,
    due_at bigint NOT NULL,
    synced_at bigint
);
CREATE INDEX calendar_lists_due ON calendar_lists (due_at);

CREATE TABLE calendar_events (
    calendar_id text NOT NULL REFERENCES calendars ON DELETE CASCADE,
    external_id text NOT NULL,
    -- For one changed or cancelled time of a series: the series, and when it
    -- would have been.
    series_id text,
    original_at bigint,
    -- Null only for a cancelled time.
    starts_at bigint,
    ends_at bigint,
    -- Has a rule of repetition.
    recurring boolean NOT NULL,
    cancelled boolean NOT NULL,
    version text NOT NULL,
    -- Everything that people read, sealed.
    details text NOT NULL,
    run text,
    PRIMARY KEY (calendar_id, external_id),
    CHECK (cancelled OR (starts_at IS NOT NULL AND ends_at IS NOT NULL))
);
CREATE INDEX calendar_events_time ON calendar_events (calendar_id, starts_at);
CREATE INDEX calendar_events_series ON calendar_events (calendar_id, series_id)
    WHERE series_id IS NOT NULL;

-- Google's notifications for one calendar.
CREATE TABLE calendar_channels (
    id text PRIMARY KEY,
    connection_id text NOT NULL REFERENCES connections ON DELETE CASCADE,
    -- Without one it only waits to be stopped.
    calendar_id text REFERENCES calendars ON DELETE SET NULL,
    token_hash bytea NOT NULL CHECK (octet_length(token_hash) = 32),
    -- Null until Google has answered.
    resource_id text,
    expires_at bigint NOT NULL
);
CREATE INDEX calendar_channels_calendar ON calendar_channels (calendar_id);
CREATE INDEX calendar_channels_connection ON calendar_channels (connection_id);

-- Changes that someone made in Aulora, until Google has them.
CREATE TABLE calendar_writes (
    id text PRIMARY KEY,
    user_id text NOT NULL,
    calendar_id text NOT NULL REFERENCES calendars ON DELETE CASCADE,
    event_id text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('create', 'update', 'delete')),
    -- The version that the person saw.
    version text,
    -- Sealed. Cleared when it is done.
    draft text,
    notify boolean NOT NULL,
    state text NOT NULL DEFAULT 'sending' CHECK (state IN ('sending', 'done', 'failed')),
    message text,
    created_at bigint NOT NULL
);
CREATE INDEX calendar_writes_age ON calendar_writes (created_at);

-- Aulora meetings that someone also wants in their calendar. Aulora decides
-- what is in the copy.
CREATE TABLE calendar_meetings (
    meeting_id text NOT NULL,
    user_id text NOT NULL,
    calendar_id text NOT NULL REFERENCES calendars ON DELETE CASCADE,
    event_id text NOT NULL,
    -- What it should look like, sealed. Null to remove the copy.
    draft text,
    -- Counts the changes, and which of them Google has.
    wanted bigint NOT NULL,
    written bigint NOT NULL DEFAULT 0,
    PRIMARY KEY (meeting_id, user_id)
);
CREATE INDEX calendar_meetings_event ON calendar_meetings (calendar_id, event_id);
