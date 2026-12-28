-- What the server knows of the use of a key version that isn't active any more.
ALTER TABLE encryption_keys
    -- When the server last looked for values that it sealed, and what was found: a list
    -- of places with a number each.
    ADD COLUMN checked_at bigint,
    ADD COLUMN used_by jsonb NOT NULL DEFAULT '[]',
    -- Since when nothing here needs it. Backups from before that still do.
    ADD COLUMN unused_since bigint,
    -- The server doesn't ask for this key any more. The row stays, so that nobody gives
    -- the same name to another key.
    ADD COLUMN removed_at bigint,
    ADD CHECK (unused_since IS NULL OR status = 'retired'),
    ADD CHECK (removed_at IS NULL OR unused_since IS NOT NULL);

-- One row for each place, and version to which its values are moved.
ALTER TABLE reseal_cursors
    ADD COLUMN moved bigint NOT NULL DEFAULT 0,
    -- Values that didn't open. They stay as they are.
    ADD COLUMN failed bigint NOT NULL DEFAULT 0,
    ADD COLUMN finished_at bigint;
