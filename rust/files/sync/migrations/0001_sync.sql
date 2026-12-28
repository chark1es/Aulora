-- Applies on top of the file log's schema. Times are milliseconds from the
-- injected clock. See the crate's README.

-- A grant is only an opaque reference: the token lives in the server's store.
CREATE TABLE drive_grants (
    id text PRIMARY KEY,
    workspace text NOT NULL REFERENCES workspaces,
    member text NOT NULL REFERENCES members,
    reference text NOT NULL,
    -- The provider's account, as Drive itself named it. Only the same one may
    -- take the grant up again after a disconnect.
    account text NOT NULL,
    address text NOT NULL,
    revoked boolean NOT NULL DEFAULT false
);
-- A member's Drive accounts, each verified when it was connected. They say who an
-- author in Drive is here.
CREATE TABLE drive_accounts (
    account text PRIMARY KEY,
    member text NOT NULL REFERENCES members,
    at bigint NOT NULL
);

-- One authority for one Aulora file and one Drive file.
CREATE TABLE drive_links (
    id text PRIMARY KEY,
    workspace text NOT NULL REFERENCES workspaces,
    file_id text NOT NULL REFERENCES files,
    drive_file_id text NOT NULL,
    grant_id text NOT NULL REFERENCES drive_grants,
    drive_id text,
    -- For a conflicted copy: the link of its original. It has a pair, a ledger and
    -- pushes of its own.
    copy_of text REFERENCES drive_links,
    -- Who linked it: the last to be told what nobody else can be.
    owner text NOT NULL REFERENCES members,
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
    -- Counts the transactions that added observations. A transaction whose
    -- snapshot is older than its lock on this row starts again.
    observed bigint NOT NULL DEFAULT 0,
    -- What the last complete listing held. A listing may leave anything out, so
    -- each is a lower bound (fact H).
    listed int NOT NULL DEFAULT 0,
    -- The IDs of those it showed pinned, as JSON.
    listed_pinned text NOT NULL DEFAULT '[]',
    listed_at bigint NOT NULL DEFAULT 0,
    UNIQUE (workspace, file_id, drive_file_id)
);
-- Never a second copy.
CREATE UNIQUE INDEX drive_links_copy ON drive_links (copy_of) WHERE copy_of IS NOT NULL;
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
        'upload_response','status_query','changes','revision')),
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
    -- The common Aulora revision when it was first seen.
    seen_over bigint REFERENCES revisions,
    -- The Aulora revision with its verified bytes, other than by a pull or a
    -- push: a capture, or what the session it matches had queued.
    held bigint REFERENCES revisions,
    -- The gap that ended the attempts to capture it, G2 to G6.
    lost text CHECK (lost IN ('G2','G3','G4','G5','G6')),
    -- Failed attempts, and when the next one may start.
    tries int NOT NULL DEFAULT 0,
    look_at bigint NOT NULL DEFAULT 0,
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
    -- For a capture: the revision whose bytes it fetches.
    revision_id text,
    kind text NOT NULL CHECK (kind IN ('push','pull','drain','full_bytes','retire','inspect',
        'capture','copy','share','deliver','notify')),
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
    -- A capture runs beside the link's other jobs, under a claim of its own.
    generation bigint NOT NULL DEFAULT 0,
    lease_until bigint NOT NULL DEFAULT 0,
    CHECK (state <> 'paused' OR why IS NOT NULL),
    CHECK ((kind = 'capture') = (revision_id IS NOT NULL)),
    CHECK ((kind = 'drain') = (link_id IS NULL))
);
CREATE UNIQUE INDEX drive_jobs_one ON drive_jobs (link_id, kind, coalesce(session_id,''),
    coalesce(revision_id,'')) WHERE state = 'queued';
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
    -- P on the Aulora side: what this push's captures hang off.
    base_revision bigint NOT NULL REFERENCES revisions,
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
    snapshot_attempts int NOT NULL DEFAULT 0,
    -- The divergence whose resolution it carries.
    delivers bigint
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
-- Every complete post-commit traversal (R2, R14), across restarts and workers.
-- Written with its last page.
CREATE TABLE drive_traversals (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    operation text NOT NULL REFERENCES drive_pushes,
    -- Set once the closing head read shows the version of the opening one.
    stable boolean NOT NULL DEFAULT false,
    -- What that read named as head, so after everything in the listing was there.
    head text,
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
    -- The revision it is about, if it is about one.
    revision_id text,
    reason text NOT NULL CHECK (reason IN ('G1','G2','G3','G4','G5','G6','G7','G8')),
    detail text NOT NULL,
    evidence text NOT NULL,
    at bigint NOT NULL
);
CREATE INDEX drive_gaps_link ON drive_gaps (link_id);
-- Once each, however often a crash or a second worker repeats the step. A G8 is
-- an event, and each has its own review.
CREATE UNIQUE INDEX drive_gaps_once ON drive_gaps (link_id, coalesce(operation,''), reason, detail,
    coalesce(revision_id,'')) WHERE reason <> 'G8';
CREATE FUNCTION refuse_gap_change() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'gaps are permanent';
END
$$;
CREATE TRIGGER drive_gaps_kept BEFORE UPDATE OR DELETE ON drive_gaps
    FOR EACH ROW EXECUTE FUNCTION refuse_gap_change();

-- What is known of each pin on a revision of a Drive file (D17). It belongs to
-- the file, not to a link, so that unlinking and linking again keep it.
CREATE TABLE drive_pins (
    drive_file_id text NOT NULL,
    revision_id text NOT NULL,
    -- intended: a request was journalled, and nothing has shown the flag since.
    -- external: pinned before any intent. unattributed: Aulora asked and the flag
    -- was then set, which does not say by whom. owned: only a synthetic adapter
    -- can prove that.
    state text NOT NULL CHECK (state IN ('intended','external','unattributed','owned')),
    reason text CHECK (reason IN ('acked-unproven','lost-ack','error-then-true')),
    -- What the last request got: nothing yet, no usable answer, or an error.
    answer text CHECK (answer IN ('lost','error')),
    link_id text NOT NULL REFERENCES drive_links,
    operation text,
    writer text,
    -- The flag as read before the intent.
    prior boolean NOT NULL,
    -- The pinned revisions counted before the intent, a lower bound.
    counted int,
    -- Requests journalled.
    asked int NOT NULL DEFAULT 0,
    at bigint NOT NULL,
    settled_at bigint,
    -- Drive no longer has the revision.
    gone_at bigint,
    -- A synthetic cleanup's intent to delete it.
    deleting_at bigint,
    PRIMARY KEY (drive_file_id, revision_id),
    CHECK ((state = 'unattributed') = (reason IS NOT NULL) OR state = 'owned')
);
-- No attribution improves by itself: a retry or an inference proves nothing.
CREATE FUNCTION refuse_pin_promotion() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' OR (OLD.state <> 'intended' AND NEW.state <> OLD.state
        AND NEW.state <> 'owned')
        OR (OLD.state = 'intended' AND NEW.state = 'external')
        OR (NEW.state = 'owned' AND OLD.state <> 'owned'
            AND current_setting('aulora.synthetic', true) IS DISTINCT FROM 'on') THEN
        RAISE EXCEPTION 'a pin''s attribution is never promoted';
    END IF;
    RETURN NEW;
END
$$;
CREATE TRIGGER drive_pins_kept BEFORE UPDATE OR DELETE ON drive_pins
    FOR EACH ROW EXECUTE FUNCTION refuse_pin_promotion();
-- What each cleanup decided about a pin, and why.
CREATE TABLE drive_pin_audit (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    drive_file_id text NOT NULL,
    revision_id text NOT NULL,
    what text NOT NULL,
    at bigint NOT NULL,
    UNIQUE (drive_file_id, revision_id, what)
);
-- Revisions recovered into the log beside its head, each once.
CREATE TABLE drive_captures (
    link_id text NOT NULL REFERENCES drive_links,
    revision_id text NOT NULL,
    -- The branch in the log, and where in it.
    branch text NOT NULL,
    base_revision bigint NOT NULL REFERENCES revisions,
    after_revision bigint REFERENCES revisions,
    captured bigint NOT NULL REFERENCES revisions,
    -- R14 and R15's answer and what it rests on, as JSON.
    placement text NOT NULL,
    -- Who Drive says last changed it, if anyone.
    last_user text,
    at bigint NOT NULL,
    PRIMARY KEY (link_id, revision_id)
);
-- What is still to be looked at, or left to a later slice (`delivery`).
CREATE TABLE drive_owed (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    link_id text NOT NULL REFERENCES drive_links,
    kind text NOT NULL CHECK (kind IN ('interval','inspection','retired_inspection',
        'contradiction','revision','delivery')),
    -- The operation, session or revision it belongs to.
    subject text NOT NULL,
    detail text NOT NULL,
    at bigint NOT NULL,
    closed_at bigint,
    -- For a revision that nothing accounts for (R12), opened with its first
    -- sighting: whether a pull has run since and left it behind. Until one has,
    -- no push sends.
    settled boolean NOT NULL DEFAULT false,
    -- For the others: whether an inspection has listed the file since, and what
    -- became of its attempts.
    inspected boolean NOT NULL DEFAULT false,
    tries int NOT NULL DEFAULT 0,
    look_at bigint NOT NULL DEFAULT 0,
    UNIQUE (link_id, kind, subject)
);
CREATE INDEX drive_owed_open ON drive_owed (link_id) WHERE closed_at IS NULL;

-- Both sides changed, or a conflicted copy was edited in Drive. The common pair
-- stays as it was until the explicit resolution has reached Drive.
CREATE TABLE drive_divergences (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    link_id text NOT NULL REFERENCES drive_links,
    -- The branch in the log that a person resolves.
    conflict_id bigint NOT NULL REFERENCES conflicts,
    -- Drive's side: the branch's tip, and the head it was read from.
    tip bigint NOT NULL REFERENCES revisions,
    drive_revision text NOT NULL,
    md5 text NOT NULL,
    size bigint NOT NULL,
    sha bytea NOT NULL,
    version bigint NOT NULL,
    -- The resolution's receipt, kept until the copy is dealt with too.
    delivered bigint REFERENCES revisions,
    delivered_drive text,
    delivered_md5 text,
    delivered_size bigint,
    delivered_sha bytea,
    delivered_version bigint,
    at bigint NOT NULL,
    reminded int NOT NULL DEFAULT 0,
    remind_at bigint NOT NULL,
    closed_at bigint
);
CREATE UNIQUE INDEX drive_divergences_open ON drive_divergences (link_id) WHERE closed_at IS NULL;
-- The one conflicted copy of a link, journalled before it is made.
CREATE TABLE drive_copies (
    link_id text PRIMARY KEY REFERENCES drive_links,
    -- Generated by Drive for this one creation.
    drive_file text NOT NULL UNIQUE,
    name text NOT NULL,
    -- What it is made with. Later content goes through ordinary pushes.
    revision bigint NOT NULL REFERENCES revisions,
    created_at bigint,
    copy_link text UNIQUE REFERENCES drive_links,
    -- Why it is not delivered, if it is not.
    withheld text,
    -- Who may see it is due for a look from then on. Nothing is sent to it before.
    look_at bigint NOT NULL DEFAULT 0,
    -- Changes seen of either file. A look that began before the last one is stale.
    stirred bigint NOT NULL DEFAULT 0,
    -- Looks in a row that did not end with equal access.
    tries int NOT NULL DEFAULT 0
);
-- Each permission Aulora made on a copy. Without an ID its answer never came.
CREATE TABLE drive_copy_grants (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    drive_file text NOT NULL,
    permission text,
    -- Who, with what role and until when, as JSON.
    access text NOT NULL,
    at bigint NOT NULL,
    removed_at bigint
);
CREATE INDEX drive_copy_grants_file ON drive_copy_grants (drive_file) WHERE removed_at IS NULL;
-- What people are told, once for each subject. What it says may grow.
CREATE TABLE drive_notices (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    link_id text NOT NULL REFERENCES drive_links,
    kind text NOT NULL,
    subject text NOT NULL,
    -- What it says, as JSON strings.
    lines text NOT NULL DEFAULT '[]',
    -- Nothing is delivered of version 0.
    version int NOT NULL DEFAULT 0,
    at bigint NOT NULL,
    UNIQUE (link_id, kind, subject)
);
-- Each capture and gap is told once, in one notice.
CREATE TABLE drive_notice_items (
    item text PRIMARY KEY,
    notice_id bigint NOT NULL REFERENCES drive_notices
);
-- One inbox entry for each member and notice, whatever roles they have in it.
CREATE TABLE drive_notice_entries (
    notice_id bigint NOT NULL REFERENCES drive_notices,
    member text NOT NULL REFERENCES members,
    -- The version of the notice that arrived.
    delivered int NOT NULL DEFAULT 0,
    tries int NOT NULL DEFAULT 0,
    look_at bigint NOT NULL DEFAULT 0,
    failed_at bigint,
    PRIMARY KEY (notice_id, member)
);
-- Whom a notice was meant for, whom it went to instead, why, and what came of it.
CREATE TABLE drive_notice_audit (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    notice_id bigint NOT NULL REFERENCES drive_notices,
    role text NOT NULL,
    intended text NOT NULL,
    actual text,
    reason text,
    outcome text NOT NULL,
    at bigint NOT NULL,
    UNIQUE (notice_id, role, intended, outcome)
);
-- What a person decided about a gap. The gap itself never changes.
CREATE TABLE drive_reviews (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    gap_id bigint NOT NULL REFERENCES drive_gaps,
    member text NOT NULL REFERENCES members,
    decision text NOT NULL CHECK (decision IN ('reviewed','supplied','acknowledged')),
    -- The revision that holds supplied bytes.
    revision bigint REFERENCES revisions,
    at bigint NOT NULL
);
CREATE INDEX drive_reviews_gap ON drive_reviews (gap_id);
CREATE TRIGGER drive_reviews_kept BEFORE UPDATE OR DELETE ON drive_reviews
    FOR EACH ROW EXECUTE FUNCTION refuse_gap_change();
