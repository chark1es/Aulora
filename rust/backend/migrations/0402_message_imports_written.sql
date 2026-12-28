-- Counts the messages that the import writes into their places. A sequence, because
-- other connections see it grow while the transaction that writes them still runs.
-- Each connection takes a thousand numbers at a time, so it costs next to nothing.
CREATE SEQUENCE message_imports_written CACHE 1000;
