-- How many files of those that the backup lacks were still whole at the one before it. Without a
-- number nobody has compared them.
ALTER TABLE backup_runs ADD COLUMN newly_lost bigint;
-- When the update for which the backup was made had proved itself. Coolify's updates set it, and
-- the backup from before the last one stays until the next one has done so too.
ALTER TABLE backup_runs ADD COLUMN accepted_at bigint;
