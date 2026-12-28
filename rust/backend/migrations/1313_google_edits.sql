-- Edits of Google documents. A row is there before Google hears of the edit.
CREATE TABLE google_edits (
    google_id text NOT NULL REFERENCES google_files ON DELETE CASCADE,
    save_id text NOT NULL,
    -- Keyed, so that it says nothing about what was typed.
    digest bytea NOT NULL CHECK (octet_length(digest) = 32),
    -- Google's name for the revision that it was sent for, and when.
    base text NOT NULL,
    sent_at bigint NOT NULL,
    -- Sealed. Null while nobody knows what came of it.
    answer text,
    PRIMARY KEY (google_id, save_id)
);
CREATE INDEX google_edits_age ON google_edits (sent_at);
