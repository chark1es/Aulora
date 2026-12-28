-- The one move from 1.x. While this row exists without `verified_at`, the
-- server refuses to start.
CREATE TABLE imports (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    -- SHA-256 of the export's manifest. Only the same export can continue.
    digest text NOT NULL,
    source_version text NOT NULL,
    source_revision text,
    rehearsal boolean NOT NULL,
    started_at bigint NOT NULL,
    finished_at bigint,
    verified_at bigint,
    -- From here on people may have written, so the export is no longer the truth.
    opened_at bigint,
    CHECK (verified_at IS NULL OR finished_at IS NOT NULL),
    CHECK (opened_at IS NULL OR verified_at IS NOT NULL)
);

-- How far each feature has read each table. Written with the rows themselves.
CREATE TABLE import_steps (
    feature text NOT NULL,
    source text NOT NULL,
    position bigint NOT NULL DEFAULT 0,
    finished boolean NOT NULL DEFAULT false,
    PRIMARY KEY (feature, source)
);

-- What became of every row, so that none can go missing unnoticed.
CREATE TABLE import_rows (
    feature text NOT NULL,
    source text NOT NULL,
    id text NOT NULL,
    outcome text NOT NULL CHECK (outcome IN ('stored', 'passed', 'left', 'rejected')),
    PRIMARY KEY (feature, source, id)
);

-- What the operator should know. Holds IDs and reasons, never content.
CREATE TABLE import_notes (
    feature text NOT NULL,
    source text NOT NULL,
    row_id text NOT NULL,
    kind text NOT NULL CHECK (kind IN
        ('left', 'rejected', 'unresolved', 'noted', 'difference', 'changed', 'expected')),
    message text NOT NULL
);
CREATE INDEX import_notes_kind ON import_notes (kind);
