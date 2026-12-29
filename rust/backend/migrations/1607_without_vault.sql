-- Whether the backup lacks the storage of the bundled Vault although a key of this server is in
-- there. One from before this column says nothing, and so does a server without that Vault.
ALTER TABLE backup_runs ADD COLUMN without_vault boolean NOT NULL DEFAULT false;
