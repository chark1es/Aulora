-- Messages and what people did with them. Text and emojis are sealed as in 1.x,
-- the text for its channel's ID and an emoji for its message's ID. Everything
-- else here can be read by the operator, as before: who, when, where and whom
-- a message names.
--
-- Locks are taken in this order: chat_channels, then a reply before the first
-- message of its thread, then everything that belongs to a message.

-- Gives out the places in a channel, one sender at a time.
CREATE TABLE chat_channels (
    channel_id text PRIMARY KEY,
    last_seq bigint NOT NULL,
    last_at bigint NOT NULL
);

CREATE TABLE messages (
    id text PRIMARY KEY,
    -- No foreign key: when a channel goes, nobody can read it any more, and a
    -- job removes its messages in steps.
    channel_id text NOT NULL,
    -- Later messages have higher places, in the order of their commits. Times
    -- never fall within a channel, so both give the same order.
    seq bigint NOT NULL,
    author_id text NOT NULL REFERENCES users,
    created_at bigint NOT NULL,
    -- Sealed. Null once the message is deleted.
    body text,
    -- The first message of its thread. Threads are one level deep.
    thread_id text REFERENCES messages,
    reply_to text REFERENCES messages ON DELETE SET NULL,
    attachments text[] NOT NULL DEFAULT '{}',
    -- As the author wrote them, to show. message_mentions decides who counts.
    mention_users text[] NOT NULL DEFAULT '{}',
    mention_roles text[] NOT NULL DEFAULT '{}',
    mention_channels text[] NOT NULL DEFAULT '{}',
    mention_categories text[] NOT NULL DEFAULT '{}',
    mention_everyone boolean NOT NULL DEFAULT false,
    mention_here boolean NOT NULL DEFAULT false,
    edited_at bigint,
    deleted_at bigint,
    pinned_at bigint,
    -- A line about something that happened, and the ID of what it speaks of.
    system_kind text,
    system_target text,
    -- Only on the first message of a thread. Without deleted replies.
    reply_count integer NOT NULL DEFAULT 0 CHECK (reply_count >= 0),
    last_reply_at bigint,
    -- Who replied last, newest first, at most four.
    repliers text[] NOT NULL DEFAULT '{}',
    UNIQUE (channel_id, seq),
    CHECK ((body IS NULL) = (deleted_at IS NOT NULL)),
    CHECK (deleted_at IS NULL OR pinned_at IS NULL),
    CHECK (thread_id IS NULL OR reply_count = 0),
    CHECK (system_target IS NULL OR system_kind IS NOT NULL)
);
CREATE INDEX messages_timeline ON messages (channel_id, seq) WHERE thread_id IS NULL;
CREATE INDEX messages_unread ON messages (channel_id, seq)
    WHERE thread_id IS NULL AND deleted_at IS NULL AND system_kind IS NULL;
CREATE INDEX messages_mass ON messages (channel_id, seq)
    WHERE (mention_everyone OR mention_here) AND deleted_at IS NULL;
CREATE INDEX messages_thread ON messages (thread_id, seq) WHERE thread_id IS NOT NULL;
CREATE INDEX messages_pinned ON messages (channel_id, pinned_at, id) WHERE pinned_at IS NOT NULL;
CREATE INDEX messages_quoted ON messages (reply_to) WHERE reply_to IS NOT NULL;

-- Whom a message names, directly or through a role. Never its author. The rows
-- go when the message is deleted, so counts need nothing else.
CREATE TABLE message_mentions (
    message_id text NOT NULL REFERENCES messages ON DELETE CASCADE,
    user_id text NOT NULL REFERENCES users,
    channel_id text NOT NULL,
    seq bigint NOT NULL,
    -- The thread that the message is in, or that it starts.
    thread_id text NOT NULL,
    PRIMARY KEY (message_id, user_id)
);
CREATE INDEX message_mentions_channel ON message_mentions (user_id, channel_id, seq)
    WHERE thread_id = message_id;
CREATE INDEX message_mentions_thread ON message_mentions (thread_id, user_id, seq);

-- Everyone who replied in a thread or was named in it, once it has a reply.
CREATE TABLE thread_participants (
    thread_id text NOT NULL REFERENCES messages ON DELETE CASCADE,
    user_id text NOT NULL REFERENCES users,
    channel_id text NOT NULL,
    replied boolean NOT NULL DEFAULT false,
    following boolean NOT NULL DEFAULT true,
    -- The last message that names them, and up to where they have looked.
    mentioned_seq bigint NOT NULL DEFAULT 0,
    seen_seq bigint NOT NULL DEFAULT 0,
    PRIMARY KEY (thread_id, user_id)
);
CREATE INDEX thread_participants_user ON thread_participants (user_id);
CREATE INDEX thread_participants_unseen ON thread_participants (user_id, channel_id)
    WHERE following AND mentioned_seq > seen_seq;

-- One row for each emoji on a message, so that a crowd's reactions are opened
-- once and counted by Postgres.
CREATE TABLE reaction_emojis (
    id text PRIMARY KEY,
    message_id text NOT NULL REFERENCES messages ON DELETE CASCADE,
    emoji text NOT NULL,
    created_at bigint NOT NULL
);
CREATE INDEX reaction_emojis_message ON reaction_emojis (message_id, created_at, id);
CREATE TABLE reactions (
    id text PRIMARY KEY,
    emoji_id text NOT NULL REFERENCES reaction_emojis ON DELETE CASCADE,
    user_id text NOT NULL REFERENCES users,
    created_at bigint NOT NULL,
    UNIQUE (emoji_id, user_id)
);
CREATE INDEX reactions_order ON reactions (emoji_id, created_at, id);
CREATE INDEX reactions_user ON reactions (user_id);

-- Up to where someone has read a channel. Counts are never stored.
CREATE TABLE read_states (
    user_id text NOT NULL REFERENCES users,
    channel_id text NOT NULL,
    seq bigint NOT NULL,
    PRIMARY KEY (user_id, channel_id)
);
CREATE INDEX read_states_channel ON read_states (channel_id);
