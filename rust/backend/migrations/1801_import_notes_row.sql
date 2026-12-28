-- The verification asks for each batch of messages what the import noted about them.
-- Without this it would read every note each time.
CREATE INDEX import_notes_row ON import_notes (feature, source, row_id);
