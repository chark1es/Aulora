-- Which version of one time of a series, or of an invitation, a change goes to. It is written down
-- before the first request, so that a retry never takes one that somebody else has made since.
ALTER TABLE calendar_writes ADD COLUMN target_version text;

-- What Google had of a copy after our last change, and what the change under way says. Both are
-- sealed. Only what still says one of them is changed: the rest is the person's own.
ALTER TABLE calendar_meetings ADD COLUMN known text;
ALTER TABLE calendar_meetings ADD COLUMN sent text;
