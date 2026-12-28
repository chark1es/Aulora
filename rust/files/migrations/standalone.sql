-- The host's side for the log on its own, beside the benchmark server's tables.
CREATE TABLE file_grants (
    file_id text REFERENCES files,
    member text REFERENCES members,
    editor boolean NOT NULL,
    revoked_at timestamptz,
    PRIMARY KEY (file_id, member)
);
ALTER TABLE files ADD FOREIGN KEY (workspace) REFERENCES workspaces;
ALTER TABLE file_revisions ADD FOREIGN KEY (author) REFERENCES members;
