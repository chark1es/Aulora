-- The file log. Who may use a file is the host's: the server's own tables, or those
-- of `standalone.sql`. Times are milliseconds since the epoch, written from the
-- injected clock so every time rule is testable.

-- One row: writers share it and a restore takes it alone.
CREATE TABLE file_gate (
    one boolean PRIMARY KEY DEFAULT true CHECK (one),
    writes_open boolean NOT NULL,
    -- Set by an operator to say this database was restored.
    restored boolean NOT NULL DEFAULT false,
    -- Which mark: a restore run may only finish the one it started under.
    restore_generation bigint NOT NULL DEFAULT 0
);
INSERT INTO file_gate(writes_open) VALUES (true);
CREATE TABLE file_backups (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    started_at bigint NOT NULL, finished_at bigint
);

CREATE TABLE files (
    -- 128 random bits, so that an ID cannot be found by guessing.
    id text PRIMARY KEY CHECK (id ~ '^[0-9a-f]{32}$'),
    workspace text NOT NULL,
    -- As the host stores it: it may be sealed.
    name text NOT NULL,
    format text NOT NULL CHECK (format IN
        ('docx','xlsx','pptx','pdf','png','jpeg','gif','webp','text'))
);

-- A key's whole life. Rows are never deleted, so a key is never reused.
-- No file or member foreign keys: a stage precedes a new file.
CREATE TABLE file_objects (
    key text PRIMARY KEY,
    file_id text NOT NULL,
    member text,
    save_id text,
    -- The file whose editor grant staging needed; null for a new file.
    access_file text,
    -- The identity of the one command that may publish this stage.
    payload bytea,
    digest bytea CHECK (octet_length(digest) = 32),
    length bigint CHECK (length >= 0),
    key_version bigint,
    -- Of the sealed bytes as the store returned them. Backups check these.
    stored_sha256 bytea CHECK (octet_length(stored_sha256) = 32),
    stored_length bigint,
    state text NOT NULL
        CHECK (state IN ('staged','verified','live','void','claimed','deleted')),
    lease_until bigint NOT NULL,
    unreferenced_at bigint,
    UNIQUE (key, file_id),
    CHECK (state NOT IN ('verified','live')
        OR (digest IS NOT NULL AND length IS NOT NULL AND payload IS NOT NULL))
);

-- States only move forward, whatever the caller.
CREATE FUNCTION refuse_object_regression() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.state = OLD.state
        OR (OLD.state = 'staged' AND NEW.state IN ('verified','void','claimed'))
        OR (OLD.state = 'verified' AND NEW.state IN ('live','void','claimed'))
        OR (OLD.state IN ('live','void') AND NEW.state = 'claimed')
        OR (OLD.state = 'claimed' AND NEW.state = 'deleted')
    THEN RETURN NEW;
    END IF;
    RAISE EXCEPTION 'an object cannot go from % to %', OLD.state, NEW.state;
END
$$;
CREATE TRIGGER objects_forward BEFORE UPDATE OF state ON file_objects
    FOR EACH ROW EXECUTE FUNCTION refuse_object_regression();
CREATE INDEX file_objects_claimable ON file_objects (state, lease_until, unreferenced_at);

-- Immutable history. Whether the bytes are still kept is object_refs' business.
CREATE TABLE file_revisions (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    file_id text NOT NULL REFERENCES files,
    author text NOT NULL,
    save_id text NOT NULL,
    object_key text NOT NULL,
    digest bytea NOT NULL CHECK (octet_length(digest) = 32),
    length bigint NOT NULL,
    created_at bigint NOT NULL,
    forked_from bigint REFERENCES file_revisions,
    UNIQUE (id, file_id),
    FOREIGN KEY (object_key, file_id) REFERENCES file_objects (key, file_id)
);
CREATE INDEX file_revisions_history ON file_revisions (file_id, id);
CREATE TABLE file_parents (
    revision_id bigint NOT NULL,
    parent_id bigint NOT NULL,
    file_id text NOT NULL,
    PRIMARY KEY (revision_id, parent_id),
    FOREIGN KEY (revision_id, file_id) REFERENCES file_revisions (id, file_id),
    FOREIGN KEY (parent_id, file_id) REFERENCES file_revisions (id, file_id),
    CHECK (parent_id < revision_id)
);
CREATE INDEX file_parents_children ON file_parents (parent_id);

CREATE FUNCTION refuse_history_change() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'revisions are immutable';
END
$$;
CREATE TRIGGER revisions_immutable BEFORE UPDATE OR DELETE ON file_revisions
    FOR EACH ROW EXECUTE FUNCTION refuse_history_change();
CREATE TRIGGER parents_immutable BEFORE UPDATE OR DELETE ON file_parents
    FOR EACH ROW EXECUTE FUNCTION refuse_history_change();

CREATE TABLE file_object_refs (
    revision_id bigint PRIMARY KEY,
    file_id text NOT NULL,
    object_key text NOT NULL,
    FOREIGN KEY (revision_id, file_id) REFERENCES file_revisions (id, file_id),
    FOREIGN KEY (object_key, file_id) REFERENCES file_objects (key, file_id)
);
CREATE INDEX file_object_refs_key ON file_object_refs (object_key);
CREATE INDEX file_object_refs_file ON file_object_refs (file_id);

CREATE TABLE file_heads (
    file_id text PRIMARY KEY REFERENCES files,
    revision_id bigint NOT NULL,
    -- Taking the head lock bumps this, so that a transaction whose snapshot is
    -- older than the last holder's commit fails instead of reading stale rows.
    generation bigint NOT NULL DEFAULT 0,
    FOREIGN KEY (revision_id, file_id) REFERENCES file_revisions (id, file_id)
);

-- A branch that waits for a person: it forked at `base` and ends at `tip`.
CREATE TABLE file_conflicts (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    file_id text NOT NULL,
    base bigint NOT NULL,
    tip bigint NOT NULL,
    resolved_by bigint,
    -- The push whose captures these are; null for a stale save. Captures that
    -- nothing puts in order are tips of their own under one name.
    branch text,
    FOREIGN KEY (base, file_id) REFERENCES file_revisions (id, file_id),
    FOREIGN KEY (tip, file_id) REFERENCES file_revisions (id, file_id),
    FOREIGN KEY (resolved_by, file_id) REFERENCES file_revisions (id, file_id)
);
CREATE UNIQUE INDEX file_conflicts_tips ON file_conflicts (file_id, tip) WHERE resolved_by IS NULL;
CREATE INDEX file_conflicts_branches ON file_conflicts (branch) WHERE resolved_by IS NULL;

-- No foreign keys: the receipt is claimed before any policy lock is taken.
CREATE TABLE file_receipts (
    file_id text NOT NULL,
    save_id text NOT NULL,
    -- One version byte, then the digest of that encoding.
    payload bytea NOT NULL CHECK (octet_length(payload) = 33),
    created_at bigint NOT NULL,
    revision_id bigint,
    head_id bigint,
    conflict_id bigint,
    fork_file text,
    fork_revision bigint,
    UNIQUE (file_id, save_id)
);

CREATE TABLE file_streams (
    workspace text NOT NULL,
    stream_id text NOT NULL,
    head bigint NOT NULL,
    PRIMARY KEY (workspace, stream_id)
);
CREATE TABLE file_events (
    workspace text NOT NULL,
    stream_id text NOT NULL,
    seq bigint NOT NULL,
    kind text NOT NULL CHECK (kind IN ('created','head','conflict','resolved')),
    revision_id bigint NOT NULL REFERENCES file_revisions,
    conflict_id bigint REFERENCES file_conflicts,
    PRIMARY KEY (workspace, stream_id, seq),
    FOREIGN KEY (workspace, stream_id) REFERENCES file_streams
);

CREATE TABLE file_jobs (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    kind text NOT NULL CHECK (kind = 'stale_editor_alert'),
    file_id text NOT NULL REFERENCES files,
    member text NOT NULL,
    revision_id bigint NOT NULL REFERENCES file_revisions,
    conflict_id bigint NOT NULL REFERENCES file_conflicts,
    created_at bigint NOT NULL,
    UNIQUE (kind, revision_id, member)
);

CREATE TABLE file_expiries (
    revision_id bigint PRIMARY KEY REFERENCES file_revisions,
    expired_at bigint NOT NULL
);
-- Versions whose bytes a restore couldn't bring back, and which the operator gave up.
CREATE TABLE file_losses (
    revision_id bigint PRIMARY KEY REFERENCES file_revisions,
    -- There were bytes, but not the ones that were stored.
    altered boolean NOT NULL,
    lost_at bigint NOT NULL
);
-- Protection hooks for later slices: nothing here creates one yet.
CREATE TABLE file_holds (
    revision_id bigint NOT NULL REFERENCES file_revisions,
    reason text NOT NULL CHECK (reason IN ('open_gap','common_base','pending_delivery')),
    holder text NOT NULL,
    PRIMARY KEY (revision_id, reason, holder)
);
