-- Conversations that a bot has left, because it got another token or program from somebody who
-- isn't in there. Whoever writes to it again begins a new one.
CREATE TABLE bot_farewells (
    channel_id text NOT NULL REFERENCES channels ON DELETE CASCADE,
    bot_id text NOT NULL REFERENCES users,
    -- Who changed the bot, and what: `token`, `code` or `rights`.
    changed_by text NOT NULL,
    change text NOT NULL,
    -- Whether the conversation says so already.
    told boolean NOT NULL DEFAULT false,
    PRIMARY KEY (channel_id, bot_id)
);
CREATE INDEX bot_farewells_new ON bot_farewells (channel_id, bot_id) WHERE NOT told;
