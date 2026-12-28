CREATE TABLE backup_runs (
    id text PRIMARY KEY,
    trigger text NOT NULL CHECK (trigger IN ('scheduled', 'manual', 'update')),
    state text NOT NULL
        CHECK (state IN ('requested', 'running', 'succeeded', 'incomplete', 'failed')),
    requested_by text REFERENCES users,
    requested_at bigint NOT NULL,
    -- The runner writes this while it works. A run that goes silent has failed.
    beat_at bigint,
    finished_at bigint,
    bytes bigint,
    name text,
    one_disk boolean NOT NULL DEFAULT true,
    message text,
    checked_at bigint,
    check_passed boolean
);
CREATE INDEX backup_runs_recent ON backup_runs (requested_at DESC);
-- One waits and one runs, at most.
CREATE UNIQUE INDEX backup_runs_waiting ON backup_runs (state) WHERE state = 'requested';
CREATE UNIQUE INDEX backup_runs_running ON backup_runs (state) WHERE state = 'running';

-- What the updater reported last, and what an owner asked for. One row.
CREATE TABLE host_updates (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    request text CHECK (request IN ('check', 'download', 'install')),
    phase text NOT NULL DEFAULT 'idle'
        CHECK (phase IN ('idle', 'checking', 'downloading', 'ready', 'installing')),
    step text,
    latest_version text,
    notes text,
    error text,
    automatic boolean NOT NULL DEFAULT false,
    checked_at bigint,
    seen_at bigint,
    -- Of a deployment that Coolify runs.
    deployment text,
    started_at bigint
);
INSERT INTO host_updates DEFAULT VALUES;
