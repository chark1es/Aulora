-- The newest migration in the dump. A deployment that was asked for long ago can land while the
-- next attempt makes its backup, and then that one holds the database of the new version already.
-- So the way back from a version is one that is older than its migrations.
ALTER TABLE backup_runs ADD COLUMN dump_schema bigint;
