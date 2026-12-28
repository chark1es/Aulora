-- What an author agreed to show about a GitHub link in their message. It stays
-- with the message, whatever becomes of their connection.
CREATE TABLE github_cards (
    id text PRIMARY KEY,
    message_id text NOT NULL REFERENCES messages ON DELETE CASCADE,
    -- Address, title and state, sealed.
    shared text NOT NULL,
    created_at bigint NOT NULL
);
CREATE INDEX github_cards_message ON github_cards (message_id);
