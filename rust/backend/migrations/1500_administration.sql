-- What owners change while the server runs, and what it found out about itself.

-- An owner's value for a variable, sealed. It wins over the deployment's.
-- Sign-in settings have a table of their own in 0111.
CREATE TABLE instance_overrides (
    key text PRIMARY KEY,
    sealed text NOT NULL,
    updated_at bigint NOT NULL,
    updated_by text NOT NULL REFERENCES users
);

-- One row. Empty until an owner saves the limits for the first time.
CREATE TABLE storage_limits (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    -- 0 means no limit.
    quota_bytes bigint CHECK (quota_bytes >= 0),
    max_upload_bytes bigint CHECK (max_upload_bytes >= 1024),
    CHECK ((quota_bytes IS NULL) = (max_upload_bytes IS NULL)),
    CHECK (quota_bytes = 0 OR max_upload_bytes <= quota_bytes)
);
INSERT INTO storage_limits DEFAULT VALUES;

-- Tables that are too large to count whenever an owner looks.
CREATE TABLE instance_counts (
    name text PRIMARY KEY,
    value bigint NOT NULL,
    bytes bigint NOT NULL,
    at bigint NOT NULL
);

-- One row: the server's last look at everything that it depends on.
CREATE TABLE checkup (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    -- When this server began to look. A new one has no backup yet.
    first_at bigint,
    at bigint,
    findings jsonb NOT NULL DEFAULT '[]',
    -- When the mail relay last took a sign-in. Null after any failure.
    mail_signed_in_at bigint,
    -- Which relay and account that was: a sealed digest.
    mail_sealed text,
    -- What came of the last real try of the call relay, when, and with which
    -- settings, as a digest.
    call_relay jsonb,
    -- When owners were last told that backups fail. Null while they work.
    backups_mailed_at bigint
);
INSERT INTO checkup DEFAULT VALUES;

-- 0300 has indexes for the other two states.
CREATE INDEX jobs_dead ON jobs (kind, created_at) WHERE state = 'dead';
