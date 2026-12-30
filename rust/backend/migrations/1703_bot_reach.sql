-- `beyond` in bot_holders named the channels where only the bot could read. Now it also says what
-- the bot opens there, and names boards and files: 'channel:<rights>:<id>', 'board:<id>' and
-- 'file:<id>'. The rights are bits: 1 to see it with its files, 1 << 21 to read, and 1 << 23 to
-- join calls.
--
-- What was noted stays accepted. Everything else was never compared, so the server looks once
-- more, and what a holder doesn't have stops.
ALTER TABLE bot_holders ADD COLUMN looked boolean NOT NULL DEFAULT true;
UPDATE bot_holders SET looked = false,
    beyond = ARRAY(SELECT 'channel:10485761:' || channel FROM unnest(beyond) AS channel)
    WHERE beyond IS NOT NULL;
