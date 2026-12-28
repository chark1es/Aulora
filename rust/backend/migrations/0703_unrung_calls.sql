-- Whoever started it had called too often, so it rang nobody.
ALTER TABLE calls ADD COLUMN unrung boolean NOT NULL DEFAULT false;
