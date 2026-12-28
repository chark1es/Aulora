-- Set while a new version has to prove itself after an update. Until it is
-- accepted, the server runs no jobs and answers nobody. `auloractl` sets it
-- after the backup, so a database that comes back from there never has it.
ALTER TABLE installation ADD COLUMN trial_since bigint;
