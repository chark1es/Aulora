-- The old server ran its program, and nothing does since the move. It ends once a person
-- deploys the bot here, or a program elsewhere signs in with its token.
ALTER TABLE bots ADD COLUMN stands_still boolean NOT NULL DEFAULT false;
