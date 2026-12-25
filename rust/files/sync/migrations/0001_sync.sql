-- Applies on top of the file log's schema. Times are milliseconds from the
-- injected clock. See the crate's README.

-- A grant is only an opaque reference: the token lives in the server's store.
CREATE TABLE drive_grants (
    id text PRIMARY KEY,
    workspace text NOT NULL REFERENCES workspaces,
    member text NOT NULL REFERENCES members,
    reference text NOT NULL,
    revoked boolean NOT NULL DEFAULT false
);

-- One authority for one Aulora file and one Drive file.
CREATE TABLE drive_links (
    id text PRIMARY KEY,
    workspace text NOT NULL REFERENCES workspaces,
    file_id text NOT NULL REFERENCES files,
    drive_file_id text NOT NULL,
    grant_id text NOT NULL REFERENCES drive_grants,
    drive_id text,
    audience text NOT NULL,
    pair_revision bigint NOT NULL REFERENCES revisions,
    pair_drive_revision text NOT NULL,
    pair_md5 text NOT NULL,
    pair_size bigint NOT NULL,
    pair_sha bytea NOT NULL,
    -- The file version that confirmed the pair's Drive revision as head. A
    -- revision seen as head only below it is older (E2, R12).
    pair_version bigint NOT NULL,
    generation bigint NOT NULL DEFAULT 0,
    worker text,
    lease_until bigint NOT NULL DEFAULT 0,
    pulled_at bigint NOT NULL,
    UNIQUE (workspace, file_id, drive_file_id)
);
-- Why a link does not go on. Each reason is opened and closed by itself.
-- blocked: no push, pulls go on. stopped: nothing moves.
CREATE TABLE drive_halts (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    link_id text NOT NULL REFERENCES drive_links,
    state text NOT NULL CHECK (state IN ('blocked','stopped')),
    reason text NOT NULL,
    at bigint NOT NULL,
    closed_at bigint
);
CREATE UNIQUE INDEX drive_halts_open ON drive_halts (link_id, reason) WHERE closed_at IS NULL;
-- The worst of the open reasons.
CREATE FUNCTION drive_state(link text) RETURNS text LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN bool_or(state='stopped') THEN 'stopped' WHEN count(*)>0 THEN 'blocked'
        ELSE 'active' END
    FROM drive_halts WHERE link_id=$1 AND closed_at IS NULL
$$;
-- Further grants that picked the same pair. Only the link's own writes.
CREATE TABLE drive_link_grants (
    link_id text NOT NULL REFERENCES drive_links,
    grant_id text NOT NULL REFERENCES drive_grants,
    PRIMARY KEY (link_id, grant_id)
);

-- The revision ledger. Never updated or deleted. Every writer holds the lock on
-- the link's row before it inserts, so that within a link `seq` order is commit
-- order.
CREATE TABLE drive_observations (
    seq bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    link_id text NOT NULL REFERENCES drive_links,
    source text NOT NULL CHECK (source IN ('link','precheck','snapshot','head','in_window',
        'upload_response','status_query','changes')),
    operation text,
    at bigint NOT NULL,
    revision_id text NOT NULL,
    md5 text,
    size bigint,
    version bigint,
    modified_time text,
    keep_forever boolean,
    last_user text
);
CREATE INDEX drive_observations_link ON drive_observations (link_id, revision_id);
CREATE INDEX drive_observations_head ON drive_observations (link_id, version)
    WHERE version IS NOT NULL;
-- One row for each revision ever seen, with what became of it.
CREATE TABLE drive_revisions (
    link_id text NOT NULL REFERENCES drive_links,
    revision_id text NOT NULL,
    first_seq bigint NOT NULL,
    md5 text,
    size bigint,
    -- The first modifiedTime seen (R17). Corroboration only.
    modified_time text,
    -- The push that R1 and R2 attribute it to.
    attributed_to text,
    -- The Aulora revision holding its bytes.
    imported bigint REFERENCES revisions,
    -- In the listing taken when the file was linked, and no newer than the
    -- original by its time.
    linked boolean NOT NULL DEFAULT false,
    -- The push whose interval it is a candidate of (R12).
    candidate_of text,
    -- Matched against every session digest (R7).
    checked boolean NOT NULL DEFAULT false,
    annotation text,
    PRIMARY KEY (link_id, revision_id)
);
-- An import happens once per remote revision.
CREATE TABLE drive_imports (
    link_id text NOT NULL REFERENCES drive_links,
    drive_file_id text NOT NULL,
    remote_revision_id text NOT NULL,
    revision_id bigint NOT NULL REFERENCES revisions,
    PRIMARY KEY (link_id, drive_file_id, remote_revision_id)
);

CREATE TABLE drive_cursors (
    grant_id text NOT NULL REFERENCES drive_grants,
    log text NOT NULL,
    token text NOT NULL,
    PRIMARY KEY (grant_id, log)
);

CREATE TABLE drive_jobs (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    link_id text REFERENCES drive_links,
    grant_id text REFERENCES drive_grants,
    log text,
    session_id text,
    kind text NOT NULL CHECK (kind IN ('push','pull','drain','full_bytes','retire')),
    state text NOT NULL DEFAULT 'queued' CHECK (state IN ('queued','done','paused')),
    not_before bigint NOT NULL,
    deadline bigint NOT NULL,
    -- Provider errors drawn: before the commit, and after it (R6).
    retries int NOT NULL DEFAULT 0,
    post_retries int NOT NULL DEFAULT 0,
    -- Its own five for the R7 status queries before a push.
    probe_retries int NOT NULL DEFAULT 0,
    operation text,
    -- Times the same job was asked for again while it was still queued.
    asked int NOT NULL DEFAULT 0,
    -- For a push: the Aulora revision it carries.
    queued bigint,
    -- Why it paused.
    why text,
    CHECK (state <> 'paused' OR why IS NOT NULL),
    CHECK ((kind = 'drain') = (link_id IS NULL))
);
CREATE UNIQUE INDEX drive_jobs_one ON drive_jobs (link_id, kind, coalesce(session_id,''))
    WHERE state = 'queued';
CREATE UNIQUE INDEX drive_drain_one ON drive_jobs (grant_id, log)
    WHERE state = 'queued' AND kind = 'drain';

-- One push operation: what it journals before it sends.
CREATE TABLE drive_pushes (
    operation text PRIMARY KEY,
    link_id text NOT NULL REFERENCES drive_links,
    -- preparing: nothing can have committed. sending: the last byte may have
    -- left. completed: the completion reply is stored.
    phase text NOT NULL CHECK (phase IN ('preparing','sending','completed','ended')),
    session_id text,
    queued_revision bigint NOT NULL REFERENCES revisions,
    queued_md5 text NOT NULL,
    queued_size bigint NOT NULL,
    base_drive_revision text NOT NULL,
    base_md5 text NOT NULL,
    -- The version that confirmed the base.
    base_version bigint NOT NULL,
    deadline bigint NOT NULL,
    -- The newest ledger row when the final chunk was recorded, first and last.
    -- What had been seen by then was there before the chunk left, so it is not
    -- U (R1, R2). It says nothing of what is older than P.
    first_sent_seq bigint,
    last_sent_seq bigint,
    -- The final chunk may have left, and nothing has proven it committed
    -- nothing. A revision that was head since the base may be displaced by it.
    may_have_written boolean NOT NULL DEFAULT false,
    completed_version bigint,
    -- The completion body, or null when the reply had none.
    reply text,
    snapshot_attempts int NOT NULL DEFAULT 0
);
-- Every pre-check, with what was measured around the final chunk (R24).
CREATE TABLE drive_windows (
    operation text NOT NULL REFERENCES drive_pushes,
    precheck_seq bigint NOT NULL,
    checked_at bigint NOT NULL,
    sent_at bigint,
    answered_at bigint,
    PRIMARY KEY (operation, precheck_seq)
);
-- Every complete post-commit traversal (R2), across restarts and workers.
-- Written with its last page.
CREATE TABLE drive_traversals (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    operation text NOT NULL REFERENCES drive_pushes,
    -- Set once the closing head read shows the version of the opening one.
    stable boolean NOT NULL DEFAULT false,
    -- The entries, as JSON.
    listing text NOT NULL
);
CREATE INDEX drive_traversals_push ON drive_traversals (operation);

-- R0 and R7. Rows are permanent: a digest is matched for ever.
CREATE TABLE drive_sessions (
    id text PRIMARY KEY,
    link_id text NOT NULL REFERENCES drive_links,
    operation text NOT NULL REFERENCES drive_pushes,
    -- Encrypted like a token, and never logged.
    uri bytea NOT NULL,
    md5 text NOT NULL,
    size bigint NOT NULL,
    state text NOT NULL CHECK (state IN ('active','outstanding','inert','reconciled')),
    completion_known boolean NOT NULL DEFAULT false,
    -- Only a revision first seen after this row can be its late completion.
    floor_seq bigint NOT NULL,
    -- The last committed pair when it left `active`.
    boundary_revision bigint,
    boundary_drive_revision text,
    previous_head text,
    -- The last payload-bearing request: when, until when, and which bytes.
    payload_at bigint,
    payload_until bigint,
    payload_from bigint,
    payload_to bigint,
    status_at bigint,
    range_received bigint,
    range_at bigint,
    sent_since_range boolean NOT NULL DEFAULT false,
    prior_lease_until bigint NOT NULL DEFAULT 0,
    resumes int NOT NULL DEFAULT 0,
    -- The full-bytes deadline (K14).
    full_until bigint,
    retired boolean NOT NULL DEFAULT false,
    created_at bigint NOT NULL
);
CREATE FUNCTION refuse_session_loss() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' OR NEW.md5 <> OLD.md5 OR NEW.size <> OLD.size THEN
        RAISE EXCEPTION 'session digests are permanent';
    END IF;
    RETURN NEW;
END
$$;
CREATE TRIGGER drive_sessions_kept BEFORE UPDATE OR DELETE ON drive_sessions
    FOR EACH ROW EXECUTE FUNCTION refuse_session_loss();

CREATE INDEX drive_jobs_link ON drive_jobs (link_id);
CREATE INDEX drive_jobs_due ON drive_jobs (not_before, id) WHERE state = 'queued';
CREATE INDEX drive_pushes_link ON drive_pushes (link_id);
CREATE INDEX drive_sessions_link ON drive_sessions (link_id);
CREATE INDEX drive_sessions_watched ON drive_sessions (id) WHERE NOT retired;

CREATE TABLE drive_gaps (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    link_id text NOT NULL REFERENCES drive_links,
    operation text,
    reason text NOT NULL CHECK (reason IN ('G7','G8')),
    detail text NOT NULL,
    evidence text NOT NULL,
    at bigint NOT NULL
);
CREATE INDEX drive_gaps_link ON drive_gaps (link_id);
-- What a later slice must still do. Nothing here does it.
CREATE TABLE drive_owed (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    link_id text NOT NULL REFERENCES drive_links,
    kind text NOT NULL CHECK (kind IN ('interval','inspection','retired_inspection',
        'revision','delivery')),
    -- The operation, session or revision it belongs to.
    subject text NOT NULL,
    detail text NOT NULL,
    at bigint NOT NULL,
    closed_at bigint,
    -- For a revision that nothing accounts for (R12), opened with its first
    -- sighting: the newest file version known then, and whether a pull has run
    -- since and left it behind. Until one has, no push sends.
    since_version bigint,
    settled boolean NOT NULL DEFAULT false,
    UNIQUE (link_id, kind, subject)
);
