-- How often this seat has begun to share a screen. Whoever was replaced at once learns from it
-- that the server had taken their share, although no state ever showed them as the sharer.
ALTER TABLE call_seats ADD COLUMN shares bigint NOT NULL DEFAULT 0;
