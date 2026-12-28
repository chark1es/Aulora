-- The shared notes. Names, titles, bodies and revisions are sealed under the
-- scopes and IDs that 1.x used, so its rows move over as they are. People are
-- named without foreign keys, because what they wrote outlives their accounts.
CREATE TABLE note_folders (
    id text PRIMARY KEY,
    -- Deferrable, so that an import can store a child before its parent.
    parent_id text REFERENCES note_folders DEFERRABLE,
    name text NOT NULL,
    position integer NOT NULL,
    creator text NOT NULL,
    created_at bigint NOT NULL,
    updated_at bigint NOT NULL,
    CHECK (parent_id <> id)
);
CREATE INDEX note_folders_parent ON note_folders (parent_id);

CREATE TABLE note_tags (
    id text PRIMARY KEY,
    name text NOT NULL,
    color text NOT NULL,
    creator text NOT NULL,
    created_at bigint NOT NULL
);

CREATE TABLE notes (
    id text PRIMARY KEY,
    folder_id text REFERENCES note_folders,
    title text NOT NULL,
    body text NOT NULL,
    -- The start of the body, sealed too. The library would otherwise have to
    -- open every body to list the notes.
    preview text NOT NULL,
    tag_ids text[] NOT NULL DEFAULT '{}',
    creator text NOT NULL,
    last_editor text NOT NULL,
    archived boolean NOT NULL DEFAULT false,
    created_at bigint NOT NULL,
    updated_at bigint NOT NULL,
    revision bigint NOT NULL DEFAULT 0
);
CREATE INDEX notes_folder ON notes (folder_id);
CREATE INDEX notes_updated ON notes (updated_at, id);

-- No foreign key to notes: a job removes these after the note is gone.
CREATE TABLE note_revisions (
    id text PRIMARY KEY,
    note_id text NOT NULL,
    -- The note's revision after the change.
    number bigint NOT NULL,
    actor text NOT NULL,
    action text NOT NULL CHECK (action IN ('created', 'updated', 'renamed', 'moved', 'tagged',
        'archived', 'restored', 'deleted')),
    -- Sealed JSON: title, body, folderId and tagIds. The record is this row's ID.
    before text,
    after text,
    at bigint NOT NULL,
    UNIQUE (note_id, number)
);
