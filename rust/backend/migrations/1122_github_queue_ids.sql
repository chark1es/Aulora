-- A name for an entry that stays when another encryption key gives it a new
-- fingerprint. It says nothing about the entry, so a notice can carry it.
ALTER TABLE github_queue ADD COLUMN id text;
UPDATE github_queue SET id = gen_random_uuid()::text;
ALTER TABLE github_queue ALTER COLUMN id SET NOT NULL;
