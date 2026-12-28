-- The note that people made for a meeting. It is an ordinary one: if it is deleted, the
-- meeting has none again.
ALTER TABLE meetings ADD COLUMN note_id text REFERENCES notes ON DELETE SET NULL;
CREATE UNIQUE INDEX meetings_note ON meetings (note_id) WHERE note_id IS NOT NULL;
