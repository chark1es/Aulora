-- Counts the changes of a folder's name and place, so that nobody undoes one that they
-- haven't seen.
ALTER TABLE note_folders ADD COLUMN revision bigint NOT NULL DEFAULT 0;
