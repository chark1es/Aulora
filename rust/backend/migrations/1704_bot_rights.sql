-- In each channel the server now also compares ViewScheduledCalls (49), ManageMessages (19),
-- ManageChannels (1), PinMessages (20), MuteMembers (27), MoveMembers (29) and ModerateAudio (50),
-- and in each category ManageChannels.
--
-- What was noted in `beyond` doesn't say anything about these. Whoever let a bot into a channel
-- decided about all that it may do there, so they are added to every channel that is noted. The
-- server compares the rest once. A right that somebody gave the bot over its holder's head is in
-- `above`, and that stops nothing.
UPDATE bot_holders SET looked = false, beyond = ARRAY(
        SELECT CASE WHEN one LIKE 'channel:%' THEN 'channel:'
            || (split_part(one, ':', 2)::bigint
                | (1::bigint << 1) | (1::bigint << 19) | (1::bigint << 20) | (1::bigint << 27)
                | (1::bigint << 29) | (1::bigint << 49) | (1::bigint << 50))::text
            || ':' || split_part(one, ':', 3)
        ELSE one END
        FROM unnest(beyond) AS one)
    WHERE beyond IS NOT NULL;
