-- Of a calendar that only says when somebody is busy. Nothing else is known of these times.
CREATE TABLE calendar_busy (
    calendar_id text NOT NULL REFERENCES calendars ON DELETE CASCADE,
    starts_at bigint NOT NULL,
    ends_at bigint NOT NULL,
    PRIMARY KEY (calendar_id, starts_at)
);
-- Later times weren't asked for.
ALTER TABLE calendars ADD COLUMN busy_until bigint;

-- `series` changes one time of a series or all from one on, and `respond` answers an
-- invitation.
ALTER TABLE calendar_writes DROP CONSTRAINT calendar_writes_kind_check;
ALTER TABLE calendar_writes ADD CONSTRAINT calendar_writes_kind_check
    CHECK (kind IN ('create', 'update', 'delete', 'series', 'respond'));
