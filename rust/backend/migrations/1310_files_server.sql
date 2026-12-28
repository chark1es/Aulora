-- What the server knows of a file beside its log (1300) and its links to Drive (1301).

ALTER TABLE file_revisions ADD FOREIGN KEY (author) REFERENCES users;
ALTER TABLE drive_grants ADD FOREIGN KEY (member) REFERENCES users;
ALTER TABLE drive_accounts ADD FOREIGN KEY (member) REFERENCES users;
ALTER TABLE drive_links ADD FOREIGN KEY (owner) REFERENCES users;

-- `files.name` is sealed under the scope `file.log.name` and the file's ID.
CREATE TABLE file_details (
    file_id text PRIMARY KEY REFERENCES files,
    owner text NOT NULL REFERENCES users,
    -- Null for a private file.
    channel_id text REFERENCES channels,
    created_at bigint NOT NULL,
    -- Counts every change of who may use the file. The log locks this row, so a
    -- transaction that saw an older one starts again.
    generation bigint NOT NULL DEFAULT 0,
    deleted_at bigint,
    -- When its bytes were let go. Nothing brings it back after that.
    purged_at bigint,
    CHECK (purged_at IS NULL OR deleted_at IS NOT NULL)
);
CREATE INDEX file_details_channel ON file_details (channel_id) WHERE deleted_at IS NULL;
CREATE INDEX file_details_owner ON file_details (owner);
CREATE INDEX file_details_deleted ON file_details (deleted_at) WHERE purged_at IS NULL;

-- Who may use a file wherever it is. The owner has a row too.
CREATE TABLE file_people (
    file_id text NOT NULL REFERENCES files,
    user_id text NOT NULL REFERENCES users,
    editor boolean NOT NULL,
    PRIMARY KEY (file_id, user_id)
);
CREATE INDEX file_people_user ON file_people (user_id);

-- The keys of the log: one that seals files, by version, and the one of its digests
-- as version 0. Each is random and sealed by the server's own keys.
CREATE TABLE file_keys (
    version integer PRIMARY KEY CHECK (version >= 0),
    sealed text NOT NULL
);

-- Every change of roles, members and channels moves this row on. The log commits at
-- SERIALIZABLE, whose snapshot is older than any wait for a lock. Locking this row
-- there fails if policy changed since, and the commit starts again.
CREATE TABLE file_policy (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    generation bigint NOT NULL DEFAULT 0
);
INSERT INTO file_policy DEFAULT VALUES;
CREATE FUNCTION file_policy_changed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE file_policy SET generation = generation + 1;
    RETURN NULL;
END
$$;
DO $$
DECLARE name text;
BEGIN
    FOREACH name IN ARRAY ARRAY['roles', 'members', 'member_roles', 'bans', 'categories',
        'channels', 'channel_members', 'bot_channels', 'overrides']
    LOOP
        EXECUTE format('CREATE TRIGGER file_policy AFTER INSERT OR UPDATE OR DELETE ON %I
            FOR EACH STATEMENT EXECUTE FUNCTION file_policy_changed()', name);
    END LOOP;
END
$$;

-- What the engine told somebody. It names versions and reasons, never content.
CREATE TABLE file_notices (
    member text NOT NULL REFERENCES users,
    id text NOT NULL,
    kind text NOT NULL,
    file_id text NOT NULL REFERENCES files,
    lines jsonb NOT NULL,
    at bigint NOT NULL,
    PRIMARY KEY (member, id)
);
CREATE INDEX file_notices_at ON file_notices (member, at DESC);

CREATE VIEW stored_objects_files AS
    SELECT o.key, o.stored_sha256 AS sha256, o.stored_length AS bytes FROM file_objects o
    WHERE EXISTS (SELECT FROM file_object_refs r WHERE r.object_key = o.key);
