CREATE TABLE workspaces (id text PRIMARY KEY);
CREATE TABLE members (
    name text PRIMARY KEY, workspace text NOT NULL REFERENCES workspaces
);
CREATE TABLE sessions (
    token text PRIMARY KEY, member text NOT NULL REFERENCES members,
    expires timestamptz NOT NULL DEFAULT now() + interval '14 days'
);
CREATE TABLE channels (
    id text PRIMARY KEY, workspace text NOT NULL REFERENCES workspaces
);
CREATE TABLE grants (
    member text REFERENCES members, channel text REFERENCES channels,
    PRIMARY KEY (member, channel)
);
CREATE TABLE streams (
    channel text PRIMARY KEY REFERENCES channels, head bigint NOT NULL DEFAULT 0
);
-- Receipts deliberately have no FK locks ahead of the policy locks.
-- Keep indefinitely for the slice (minimum retention 30 days).
CREATE TABLE receipts (
    author text, operation text, epoch bigint NOT NULL, body text NOT NULL,
    seq bigint, PRIMARY KEY (author, operation)
);
CREATE TABLE messages (
    seq bigint PRIMARY KEY, author text NOT NULL REFERENCES members,
    operation text NOT NULL, body text NOT NULL, UNIQUE (author, operation)
);
CREATE TABLE events (seq bigint PRIMARY KEY REFERENCES messages);
INSERT INTO workspaces VALUES ('synthetic');
INSERT INTO members VALUES ('mira','synthetic'), ('theo','synthetic'), ('observer','synthetic');
INSERT INTO sessions(token, member) SELECT 'fixture-' || name, name FROM members;
INSERT INTO channels VALUES ('design','synthetic');
INSERT INTO grants VALUES ('mira','design'),('theo','design');
INSERT INTO streams(channel) VALUES ('design');
