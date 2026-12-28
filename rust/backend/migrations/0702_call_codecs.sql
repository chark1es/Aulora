-- What the client with this seat can show, for the common list of its call. An
-- empty one means that it didn't say. Then it gets VP8, which every client has.
ALTER TABLE call_seats ADD COLUMN decodes text[] NOT NULL DEFAULT '{}';
