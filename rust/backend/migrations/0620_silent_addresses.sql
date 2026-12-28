-- How often in a row the address of a browser didn't answer, and until when it gets no wake
-- because of that.
ALTER TABLE devices
    ADD COLUMN unanswered integer NOT NULL DEFAULT 0,
    ADD COLUMN silent_until bigint NOT NULL DEFAULT 0;
