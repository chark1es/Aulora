-- A digest of all migrations in the dump. The highest number, as in `dump_schema`, says too little:
-- a version can bring one with a lower number than those that are there. That column stays, because
-- the runner of the version before can still write to it while this one takes over.
ALTER TABLE backup_runs ADD COLUMN dump_shape text;
