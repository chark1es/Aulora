-- Counts everything that would be lost with a card, also what makes no new revision, such as a
-- comment. So a yes to deleting it is only about what the person saw.
ALTER TABLE cards ADD COLUMN changes bigint NOT NULL DEFAULT 0;
