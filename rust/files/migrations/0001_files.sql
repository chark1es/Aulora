-- Applies on top of the server schema. Times are milliseconds since the epoch,
-- written from the injected clock so every time rule is testable.

-- One row: writers share it and a restore takes it alone.
CREATE TABLE gate (
    one boolean PRIMARY KEY DEFAULT true CHECK (one),
    writes_open boolean NOT NULL
);
INSERT INTO gate(writes_open) VALUES (true);
CREATE TABLE backups (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    started_at bigint NOT NULL, finished_at bigint
);

CREATE TABLE files (
    id text PRIMARY KEY,
    workspace text NOT NULL REFERENCES workspaces,
    name text NOT NULL,
    format text NOT NULL CHECK (format IN ('docx','xlsx','pptx','pdf'))
);
CREATE TABLE file_grants (
    file_id text REFERENCES files,
    member text REFERENCES members,
    editor boolean NOT NULL,
    revoked_at timestamptz,
    PRIMARY KEY (file_id, member)
);

-- A key's whole life. Rows are never deleted, so a key is never reused.
-- No file or member foreign keys: a stage precedes a new file.
CREATE TABLE objects (
    key text PRIMARY KEY,
    file_id text NOT NULL,
    member text,
    save_id text,
    digest bytea CHECK (octet_length(digest) = 32),
    length bigint CHECK (length >= 0),
    key_version bigint,
    state text NOT NULL CHECK (state IN ('staged','verified','live','claimed','deleted')),
    lease_until bigint NOT NULL,
    unreferenced_at bigint,
    UNIQUE (key, file_id),
    CHECK (state NOT IN ('verified','live') OR (digest IS NOT NULL AND length IS NOT NULL))
);
CREATE INDEX objects_claimable ON objects (state, lease_until, unreferenced_at);

-- Immutable history. Whether the bytes are still kept is object_refs' business.
CREATE TABLE revisions (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    file_id text NOT NULL REFERENCES files,
    author text NOT NULL REFERENCES members,
    save_id text NOT NULL,
    object_key text NOT NULL,
    digest bytea NOT NULL CHECK (octet_length(digest) = 32),
    length bigint NOT NULL,
    created_at bigint NOT NULL,
    forked_from bigint REFERENCES revisions,
    UNIQUE (id, file_id),
    FOREIGN KEY (object_key, file_id) REFERENCES objects (key, file_id)
);
CREATE INDEX revisions_history ON revisions (file_id, id);
CREATE TABLE revision_parents (
    revision_id bigint NOT NULL,
    parent_id bigint NOT NULL,
    file_id text NOT NULL,
    PRIMARY KEY (revision_id, parent_id),
    FOREIGN KEY (revision_id, file_id) REFERENCES revisions (id, file_id),
    FOREIGN KEY (parent_id, file_id) REFERENCES revisions (id, file_id),
    CHECK (parent_id < revision_id)
);
CREATE INDEX revision_children ON revision_parents (parent_id);

CREATE FUNCTION refuse_history_change() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'revisions are immutable';
END
$$;
CREATE TRIGGER revisions_immutable BEFORE UPDATE OR DELETE ON revisions
    FOR EACH ROW EXECUTE FUNCTION refuse_history_change();
CREATE TRIGGER parents_immutable BEFORE UPDATE OR DELETE ON revision_parents
    FOR EACH ROW EXECUTE FUNCTION refuse_history_change();

CREATE TABLE object_refs (
    revision_id bigint PRIMARY KEY,
    file_id text NOT NULL,
    object_key text NOT NULL,
    FOREIGN KEY (revision_id, file_id) REFERENCES revisions (id, file_id),
    FOREIGN KEY (object_key, file_id) REFERENCES objects (key, file_id)
);
CREATE INDEX object_refs_key ON object_refs (object_key);
CREATE INDEX object_refs_file ON object_refs (file_id);

CREATE TABLE file_heads (
    file_id text PRIMARY KEY REFERENCES files,
    revision_id bigint NOT NULL,
    FOREIGN KEY (revision_id, file_id) REFERENCES revisions (id, file_id)
);

-- A stale-save branch: it forked at `base` and ends at `tip`.
CREATE TABLE conflicts (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    file_id text NOT NULL,
    base bigint NOT NULL,
    tip bigint NOT NULL,
    resolved_by bigint,
    FOREIGN KEY (base, file_id) REFERENCES revisions (id, file_id),
    FOREIGN KEY (tip, file_id) REFERENCES revisions (id, file_id),
    FOREIGN KEY (resolved_by, file_id) REFERENCES revisions (id, file_id)
);
CREATE UNIQUE INDEX open_tips ON conflicts (file_id, tip) WHERE resolved_by IS NULL;

-- No foreign keys: the receipt is claimed before any policy lock is taken.
CREATE TABLE save_receipts (
    file_id text NOT NULL,
    save_id text NOT NULL,
    payload bytea NOT NULL CHECK (octet_length(payload) = 32),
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
    revision_id bigint NOT NULL REFERENCES revisions,
    conflict_id bigint REFERENCES conflicts,
    PRIMARY KEY (workspace, stream_id, seq),
    FOREIGN KEY (workspace, stream_id) REFERENCES file_streams
);

CREATE TABLE file_jobs (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    kind text NOT NULL CHECK (kind = 'stale_editor_alert'),
    file_id text NOT NULL REFERENCES files,
    member text NOT NULL REFERENCES members,
    revision_id bigint NOT NULL REFERENCES revisions,
    conflict_id bigint NOT NULL REFERENCES conflicts,
    created_at bigint NOT NULL,
    UNIQUE (kind, revision_id, member)
);

CREATE TABLE expiries (
    revision_id bigint PRIMARY KEY REFERENCES revisions,
    expired_at bigint NOT NULL
);
-- Protection hooks for later slices: nothing here creates one yet.
CREATE TABLE holds (
    revision_id bigint NOT NULL REFERENCES revisions,
    reason text NOT NULL CHECK (reason IN ('open_gap','common_base','pending_delivery')),
    holder text NOT NULL,
    PRIMARY KEY (revision_id, reason, holder)
);
