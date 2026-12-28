-- New streams begin behind this. After a restore it is higher than any number that a client
-- can have seen, so that nobody goes on in a stream with other events.
ALTER TABLE installation ADD COLUMN streams_from bigint NOT NULL DEFAULT 0;
