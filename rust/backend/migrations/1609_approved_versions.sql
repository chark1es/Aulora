-- Which version an owner has read about and wants to have installed. The host installs that one or
-- none, whatever is offered by then.
ALTER TABLE host_updates ADD COLUMN approved_version text;
-- For which version Coolify was asked after this backup. Once that one runs, the backup is the way
-- back from it, also if nobody heard how the deployment ended.
ALTER TABLE backup_runs ADD COLUMN update_to text;
