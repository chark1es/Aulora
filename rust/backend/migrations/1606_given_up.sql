-- Stored files that somebody went on without, with `restore --force`. No backup and no check
-- misses them any more. Files with a history aren't here, because they have file_losses.
CREATE TABLE objects_given_up (
    key text PRIMARY KEY,
    at bigint NOT NULL
);
