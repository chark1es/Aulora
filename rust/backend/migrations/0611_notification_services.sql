-- News of the services that someone has connected: a review that GitHub waits for,
-- and an account that has to be connected again.
ALTER TABLE notices
    DROP CONSTRAINT notices_kind_check,
    ADD CONSTRAINT notices_kind_check CHECK (kind IN
        ('message', 'ring', 'missed_call', 'meeting', 'card', 'review', 'connection'));
ALTER TABLE notification_preferences
    -- Whether each of them is left out. Only for the whole workspace.
    ADD COLUMN no_reviews boolean NOT NULL DEFAULT false,
    ADD COLUMN no_connections boolean NOT NULL DEFAULT false,
    ADD CHECK (channel_id IS NULL OR NOT (no_reviews OR no_connections));
