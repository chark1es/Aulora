-- What a save was asked for whose bytes came from an upload or from another version. Those can be
-- gone when the request comes again. What came of it is the log's receipt for the same save. A row
-- is written together with that, so there is none for a save that came to nothing.
CREATE TABLE file_asked (
    file_id text NOT NULL REFERENCES files,
    save_id text NOT NULL,
    -- Keyed, so that it says nothing about names or people.
    digest bytea NOT NULL CHECK (octet_length(digest) = 32),
    PRIMARY KEY (file_id, save_id)
);
