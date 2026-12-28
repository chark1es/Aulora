-- Everything here belongs to one person's connection and goes with it.

CREATE TABLE github_syncs (
    connection_id text PRIMARY KEY REFERENCES connections ON DELETE CASCADE,
    due_at bigint NOT NULL,
    -- Null until the first complete answer.
    synced_at bigint
);
CREATE INDEX github_syncs_due ON github_syncs (due_at);

-- What waits for someone, for "For you".
CREATE TABLE github_queue (
    connection_id text NOT NULL REFERENCES connections ON DELETE CASCADE,
    -- Keyed fingerprint of connection, repository, number and reason. The names
    -- are private, and easy to guess.
    key text NOT NULL,
    -- Keyed fingerprint of the repository alone, to find the row for a webhook.
    repository text NOT NULL,
    reason text NOT NULL,
    -- The item, sealed.
    item text NOT NULL,
    updated_at bigint NOT NULL,
    PRIMARY KEY (connection_id, key)
);
CREATE INDEX github_queue_repository ON github_queue (repository);

-- Answers of GitHub with their ETag. GitHub is asked every time, and says only
-- whether this person would still get the same one.
CREATE TABLE github_cache (
    connection_id text NOT NULL REFERENCES connections ON DELETE CASCADE,
    -- Keyed fingerprint of reader and path.
    key text NOT NULL,
    etag text NOT NULL,
    more boolean NOT NULL,
    -- Sealed.
    body text NOT NULL,
    used_at bigint NOT NULL,
    PRIMARY KEY (connection_id, key)
);
CREATE INDEX github_cache_used ON github_cache (connection_id, used_at);

-- What someone was shown before sharing a link.
CREATE TABLE github_previews (
    id text PRIMARY KEY,
    user_id text NOT NULL,
    connection_id text NOT NULL REFERENCES connections ON DELETE CASCADE,
    -- Sealed.
    shared text NOT NULL,
    expires_at bigint NOT NULL
);
CREATE INDEX github_previews_age ON github_previews (expires_at);

CREATE TABLE github_comments (
    id text PRIMARY KEY,
    connection_id text NOT NULL REFERENCES connections ON DELETE CASCADE,
    user_id text NOT NULL,
    -- Repository, number and text, sealed. Cleared when it is done.
    letter text,
    -- `sending` means that GitHub may already have it.
    state text NOT NULL CHECK (state IN ('queued', 'sending', 'sent', 'failed')),
    sending_since bigint,
    -- GitHub's ID, so that one comment there never stands for two of ours.
    comment_id bigint,
    -- The address or the reason, sealed.
    outcome text,
    created_at bigint NOT NULL,
    UNIQUE (connection_id, comment_id)
);
CREATE INDEX github_comments_age ON github_comments (created_at);

-- Webhooks that were handled. GitHub repeats one under the same ID.
CREATE TABLE github_deliveries (
    id text PRIMARY KEY,
    received_at bigint NOT NULL
);
CREATE INDEX github_deliveries_age ON github_deliveries (received_at);
