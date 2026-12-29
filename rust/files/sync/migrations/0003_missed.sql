-- How often in a row Drive has said that it does not have a revision, and since when. Other
-- failures count as attempts too, but say nothing about whether it is gone.
ALTER TABLE drive_revisions
    ADD COLUMN missed int NOT NULL DEFAULT 0,
    ADD COLUMN missed_from bigint;
