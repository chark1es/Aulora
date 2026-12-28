-- Counts the edits of a comment, so that nobody writes over one that they haven't seen.
ALTER TABLE card_comments ADD COLUMN revision bigint NOT NULL DEFAULT 0;
