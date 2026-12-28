-- What people say about themselves. Names of people are in accounts, and
-- nicknames are in members.
CREATE TABLE profiles (
    user_id text PRIMARY KEY REFERENCES users,
    -- Sealed, as in 1.x.
    bio text,
    -- A file. Without one, clients draw the avatar that belongs to the ID.
    avatar text,
    -- Only for a bot, which has no account.
    bot_name text
);
CREATE INDEX profiles_avatar ON profiles (avatar) WHERE avatar IS NOT NULL;

-- Private to the author.
CREATE TABLE member_notes (
    id text NOT NULL UNIQUE,
    author_id text NOT NULL REFERENCES users,
    about_id text NOT NULL REFERENCES users,
    -- Sealed under both IDs, as in 1.x.
    body text NOT NULL,
    updated_at bigint NOT NULL,
    PRIMARY KEY (author_id, about_id)
);
CREATE INDEX member_notes_about ON member_notes (about_id);

-- Written when something changes, and never for a sign of life. Lock this row
-- before the connections of the same person.
CREATE TABLE presence (
    user_id text PRIMARY KEY REFERENCES users,
    choice text NOT NULL DEFAULT 'automatic'
        CHECK (choice IN ('automatic', 'idle', 'dnd', 'invisible')),
    -- What others see.
    status text NOT NULL DEFAULT 'offline'
        CHECK (status IN ('online', 'idle', 'dnd', 'offline')),
    -- Sealed, as in 1.x.
    text text,
    text_until bigint,
    -- When the last visible connection ended.
    last_online_at bigint,
    version bigint NOT NULL DEFAULT 0,
    CHECK (text IS NOT NULL OR text_until IS NULL)
);
CREATE INDEX presence_text_until ON presence (text_until) WHERE text_until IS NOT NULL;

-- One row for each running server process. It renews the row while it lives, so
-- the connections of a crashed one are found and removed.
CREATE TABLE presence_servers (
    id text PRIMARY KEY,
    renewed_at bigint NOT NULL
);
CREATE TABLE presence_connections (
    id text PRIMARY KEY,
    server_id text NOT NULL REFERENCES presence_servers ON DELETE CASCADE,
    user_id text NOT NULL REFERENCES users,
    -- Someone is at the device.
    active boolean NOT NULL,
    -- Closed, and kept for a moment in case the device comes back.
    gone_at bigint
);
CREATE INDEX presence_connections_user ON presence_connections (user_id);
CREATE INDEX presence_connections_server ON presence_connections (server_id, user_id);
