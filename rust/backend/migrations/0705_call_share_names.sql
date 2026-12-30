-- The newest share that this seat began, as its client named it. It stays once that share is over,
-- so that saying it again never takes the screen back from somebody else.
ALTER TABLE call_seats DROP COLUMN shares;
ALTER TABLE call_seats ADD COLUMN share text;
