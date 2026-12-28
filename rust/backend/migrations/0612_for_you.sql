-- What waits for someone beside the messages, which have marks of their own. IDs only.
CREATE TABLE for_you (
    id text PRIMARY KEY,
    user_id text NOT NULL REFERENCES users,
    kind text NOT NULL CHECK (kind IN ('missed_call', 'meeting', 'card', 'review', 'connection')),
    -- The call, meeting, card, entry of the GitHub queue or connection.
    subject text NOT NULL,
    channel_id text REFERENCES channels ON DELETE CASCADE,
    -- What happened last, and who did it.
    deed text NOT NULL,
    actor text,
    at bigint NOT NULL,
    seen_at bigint,
    -- One entry for each thing. Something new about it takes the place of the old.
    UNIQUE (user_id, kind, subject)
);
CREATE INDEX for_you_newest ON for_you (user_id, at DESC, id DESC);
CREATE INDEX for_you_subject ON for_you (subject);
CREATE INDEX for_you_at ON for_you (at);
