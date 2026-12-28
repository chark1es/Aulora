-- What was asked of the server's editors, so that a repeat of it gets the same answer.
-- The version it was made to can be a later one than the client named, so its bytes don't
-- say that. What came of it is the log's receipt for the same save.
CREATE TABLE file_edits (
    file_id text NOT NULL REFERENCES files,
    save_id text NOT NULL,
    -- Keyed, so that it says nothing about what was typed.
    digest bytea NOT NULL CHECK (octet_length(digest) = 32),
    merged boolean NOT NULL,
    stale_charts boolean NOT NULL,
    PRIMARY KEY (file_id, save_id)
);
