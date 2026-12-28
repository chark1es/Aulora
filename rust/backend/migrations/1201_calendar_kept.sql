-- A calendar with very much in it keeps only the events nearest to today.
ALTER TABLE calendars
    -- Some were left out. It stays while everything is read again.
    ADD COLUMN limited boolean NOT NULL DEFAULT false,
    -- Between these two nothing is missing but series. Null as long as everything fits.
    ADD COLUMN kept_from bigint,
    ADD COLUMN kept_to bigint;
