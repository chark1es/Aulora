-- Who can act as a bot: whoever made its API token, and whoever deployed the code that the
-- server runs. If they aren't a member any more, or lose a channel or a right that the bot has,
-- what they hold stops.
CREATE TABLE bot_holders (
    bot_id text NOT NULL REFERENCES bots,
    held text NOT NULL CHECK (held IN ('token', 'code')),
    user_id text NOT NULL,
    -- Channels that the bot reads and this person doesn't, and rights that only the bot has,
    -- because somebody gave them to the bot later. Null until the server has looked once.
    beyond text[],
    above bigint,
    -- When it stopped. Somebody else has to make a new token or deploy the code again.
    lost_at bigint,
    PRIMARY KEY (bot_id, held)
);
CREATE INDEX bot_holders_user ON bot_holders (user_id);
INSERT INTO bot_holders (bot_id, held, user_id)
    SELECT b.id, h.held, coalesce((SELECT actor FROM audit_log
        WHERE action = h.action AND target = b.id ORDER BY at DESC, id DESC LIMIT 1), b.created_by)
    FROM bots b JOIN (VALUES ('token', 'bot.token.rotate'), ('code', 'bot.deploy'))
        AS h (held, action)
        ON CASE h.held WHEN 'token' THEN b.token_hash IS NOT NULL ELSE b.deployed IS NOT NULL END;
