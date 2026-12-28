-- What "For you" calls this notice. Older ones have none, and aren't on that list.
ALTER TABLE file_notices ADD COLUMN entry text UNIQUE;
