-- The digest of a command is keyed now, because a plain one let anyone with a
-- copy of the database confirm a guess of a short message. It names the version
-- of the key that made it. A plain digest from before matches nothing any more:
-- its operation is refused, and never applied a second time.
ALTER TABLE receipts DROP CONSTRAINT receipts_digest_check;
ALTER TABLE receipts ALTER COLUMN digest TYPE text USING encode(digest, 'hex');
ALTER TABLE receipts ADD CHECK (digest LIKE 'aulora-mac-v1.%') NOT VALID;
