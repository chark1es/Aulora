-- The newest row of the ledger when a last chunk was recorded as sent: all that could be known then.
-- An upload that goes on after an interruption has a send of its own.
ALTER TABLE drive_windows ADD COLUMN sent_seq bigint;
-- When to say next, in a conflicted copy's name, that its conflict is over. Null if that is said, or
-- if there is nothing to say.
ALTER TABLE drive_copies ADD COLUMN name_at bigint;
