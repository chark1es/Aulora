-- What became of the mail with an invite. Null if none was sent for it.
ALTER TABLE invites
    ADD COLUMN mail_state text CHECK (mail_state IN ('waiting', 'sent', 'failed')),
    -- In words for people, never the relay's own.
    ADD COLUMN mail_error text;
