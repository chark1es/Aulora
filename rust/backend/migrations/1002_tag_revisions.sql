-- Counts the changes of a tag's name and color, so that nobody undoes one that they haven't
-- seen.
ALTER TABLE note_tags ADD COLUMN revision bigint NOT NULL DEFAULT 0;
