-- Somebody who is banned can delete their account, and their name and address go with it.
-- What stays with the ban is a digest of each way in that the account had: its address,
-- and each account at a provider. So nobody comes back by registering again.
--
-- HMAC-SHA256 under a key that comes from `invite_secret`, so a copy of the database shows
-- no address and confirms no guess. They go with the ban, when it is lifted or has ended.
CREATE TABLE ban_marks (
    user_id text NOT NULL REFERENCES bans ON DELETE CASCADE,
    mark bytea NOT NULL CHECK (octet_length(mark) = 32),
    PRIMARY KEY (user_id, mark)
);
CREATE INDEX ban_marks_mark ON ban_marks (mark);
