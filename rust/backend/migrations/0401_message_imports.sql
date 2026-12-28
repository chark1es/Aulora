-- Messages of 1.x that don't have their place in a channel yet. Only the import uses
-- this. It is empty before and afterwards.
--
-- A message can name another one that comes later in the export, and its place is known
-- only once the whole channel is here. So it waits here, and is written into messages
-- once and for all. Whatever this table takes, messages has to take as well.
CREATE TABLE message_imports (
    id text NOT NULL,
    channel_id text NOT NULL,
    -- The exact time, in steps of 1/4096 milliseconds.
    place bigint NOT NULL,
    -- As 1.x named them, also if they are gone.
    thread text,
    quote text,
    author_id text NOT NULL,
    created_at bigint NOT NULL,
    body text,
    attachments text[] NOT NULL,
    mention_users text[] NOT NULL,
    mention_channels text[] NOT NULL,
    mention_categories text[] NOT NULL,
    mention_everyone boolean NOT NULL,
    mention_here boolean NOT NULL,
    edited_at bigint,
    deleted_at bigint,
    pinned_at bigint,
    system_kind text,
    system_target text,
    CHECK ((body IS NULL) = (deleted_at IS NOT NULL)),
    CHECK (deleted_at IS NULL OR pinned_at IS NULL),
    CHECK (system_target IS NULL OR system_kind IS NOT NULL)
);
CREATE INDEX message_imports_channel ON message_imports (channel_id);
