-- Google Docs, Sheets and Slides that somebody keeps in their list, and copies of them.
-- They stay in Drive: nothing here is ever written back.
CREATE TABLE google_files (
    id text PRIMARY KEY,
    -- Only this person sees it, with their own access to Google.
    user_id text NOT NULL REFERENCES users,
    -- Null after they disconnected. Picking it again sets it.
    connection_id text REFERENCES connections ON DELETE SET NULL,
    drive_file text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('document', 'spreadsheet', 'presentation')),
    -- Sealed under the scope `file.google.name` and this ID.
    name text NOT NULL,
    -- When it last changed in Drive, as far as was seen.
    modified_at bigint NOT NULL,
    added_at bigint NOT NULL,
    UNIQUE (user_id, drive_file)
);
CREATE INDEX google_files_connection ON google_files (connection_id);

-- A file here that Google wrote as a copy.
CREATE TABLE google_copies (
    file_id text PRIMARY KEY REFERENCES files,
    -- Null once the document has left the list. The copy then stays as it is.
    google_file text REFERENCES google_files ON DELETE SET NULL,
    -- The version that Google wrote last, and how old the document was then.
    revision bigint NOT NULL REFERENCES file_revisions,
    modified_at bigint NOT NULL,
    fetched_at bigint NOT NULL
);
CREATE INDEX google_copies_source ON google_copies (google_file);
