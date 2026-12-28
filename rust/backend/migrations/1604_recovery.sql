-- How many files the storage had lost when the backup was made, also those of which it holds a
-- copy from an earlier one.
ALTER TABLE backup_runs ADD COLUMN lost_files bigint NOT NULL DEFAULT 0;
-- What all backups on the server's machine took together after this one, what was free on their
-- disk, and how much more they will take until the oldest ones go.
ALTER TABLE backup_runs ADD COLUMN kept_bytes bigint;
ALTER TABLE backup_runs ADD COLUMN free_bytes bigint;
ALTER TABLE backup_runs ADD COLUMN growing_bytes bigint;
-- New streams begin behind this. After a restore it is higher than any number that a client
-- can have seen, so that nobody goes on in a stream with other events.
ALTER TABLE installation ADD COLUMN streams_from bigint NOT NULL DEFAULT 0;
