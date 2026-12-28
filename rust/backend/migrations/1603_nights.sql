-- Set while an owner has turned the nightly backups off in the app. The runner reads it
-- before each night. A deployment with BACKUP_ENABLED=false makes none in either case.
ALTER TABLE installation ADD COLUMN nights_off_since bigint;
