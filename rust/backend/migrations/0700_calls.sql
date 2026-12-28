-- Calls that are live, and for five minutes those that have ended. Sound and
-- pictures never come here. 1.x kept no history of calls either, so an import
-- brings nothing. Whoever keeps a call's ID for longer keeps it as plain text.
CREATE TABLE calls (
    id text PRIMARY KEY,
    -- Null for a meeting with a room of its own.
    channel_id text REFERENCES channels ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('voice', 'video')),
    status text NOT NULL CHECK (status IN ('ringing', 'active', 'ended')),
    initiator text NOT NULL,
    started_at bigint NOT NULL,
    ended_at bigint,
    ended_because text
        CHECK (ended_because IN ('finished', 'alone', 'unanswered', 'lost')),
    version bigint NOT NULL DEFAULT 1,
    -- The room's name in LiveKit, and how often the call has moved.
    room text NOT NULL UNIQUE,
    room_generation bigint NOT NULL DEFAULT 1,
    -- The generation of the newest seat. Never used twice in one call.
    last_seat bigint NOT NULL DEFAULT 0,
    sharer text,
    alone_since bigint,
    alone_deadline bigint,
    -- When LiveKit last said who is in the room.
    checked_at bigint NOT NULL,
    -- Since when the server can't reach LiveKit and asks the apps instead.
    asked_at bigint,
    CHECK ((status = 'ended') = (ended_at IS NOT NULL)),
    CHECK ((ended_at IS NULL) = (ended_because IS NULL)),
    CHECK ((alone_since IS NULL) = (alone_deadline IS NULL))
);
-- Two people who start a call at the same moment get the same one.
CREATE UNIQUE INDEX calls_channel ON calls (channel_id) WHERE status <> 'ended';
CREATE INDEX calls_live ON calls (started_at) WHERE status <> 'ended';
CREATE INDEX calls_ended ON calls (ended_at) WHERE status = 'ended';

CREATE TABLE call_seats (
    -- One seat for each person, whatever the call. No foreign key, so that a
    -- guest can have one too.
    user_id text PRIMARY KEY,
    call_id text NOT NULL REFERENCES calls ON DELETE CASCADE,
    client text NOT NULL,
    -- The sign-in that took the seat. It ends with it.
    session_id text,
    generation bigint NOT NULL,
    joined_at bigint NOT NULL,
    muted boolean NOT NULL DEFAULT false,
    deafened boolean NOT NULL DEFAULT false,
    camera boolean NOT NULL DEFAULT false,
    sharing boolean NOT NULL DEFAULT false,
    may_speak boolean NOT NULL,
    may_use_camera boolean NOT NULL,
    may_share boolean NOT NULL,
    -- Since when LiveKit doesn't have this seat in the room.
    missing_since bigint,
    -- When its app last said that it is connected, while LiveKit didn't answer.
    reported_at bigint,
    -- When LiveKit has to be told its rights again. That revokes older tokens.
    renew_at bigint,
    UNIQUE (call_id, generation)
);

CREATE TABLE call_rings (
    call_id text NOT NULL REFERENCES calls ON DELETE CASCADE,
    user_id text NOT NULL,
    -- 'quiet' once somebody else has answered.
    state text NOT NULL CHECK (state IN ('ringing', 'quiet', 'answered', 'declined', 'missed')),
    PRIMARY KEY (call_id, user_id)
);
CREATE INDEX call_rings_user ON call_rings (user_id);

-- What a moderator decided about someone, for the rest of the call.
CREATE TABLE call_limits (
    call_id text NOT NULL REFERENCES calls ON DELETE CASCADE,
    user_id text NOT NULL,
    silenced boolean NOT NULL DEFAULT false,
    removed boolean NOT NULL DEFAULT false,
    PRIMARY KEY (call_id, user_id)
);

-- Seats that ended. LiveKit has to put each of them out and refuse its tokens.
-- Kept until those tokens have run out, also after the call is gone.
CREATE TABLE call_evictions (
    room text NOT NULL,
    identity text NOT NULL,
    at bigint NOT NULL,
    -- Whoever had the seat may no longer hear the call.
    barred boolean NOT NULL DEFAULT false,
    -- When LiveKit confirmed it. Null again if it has to be repeated.
    done_at bigint,
    -- When LiveKit confirmed it for the first time.
    confirmed_at bigint,
    PRIMARY KEY (room, identity)
);
CREATE INDEX call_evictions_open ON call_evictions (room) WHERE done_at IS NULL;
CREATE INDEX call_evictions_at ON call_evictions (at);
