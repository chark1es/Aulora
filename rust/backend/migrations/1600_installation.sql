-- What this installation is. One row.
CREATE TABLE installation (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    -- The public address that this database belongs to.
    origin text,
    -- While set, the server sends no mail, push, webhook or licence report. A
    -- restore sets it, because the copy could repeat what the original sent.
    held_since bigint,
    held_reason text,
    CHECK ((held_since IS NULL) = (held_reason IS NULL))
);
INSERT INTO installation DEFAULT VALUES;
