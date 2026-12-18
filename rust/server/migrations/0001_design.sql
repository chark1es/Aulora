CREATE TABLE workspaces (id text PRIMARY KEY);
CREATE TABLE members (
    name text PRIMARY KEY, workspace text NOT NULL REFERENCES workspaces
);
CREATE TABLE sessions (
    token_hash bytea PRIMARY KEY CHECK (octet_length(token_hash)=32), member text NOT NULL REFERENCES members,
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

-- An in-flight write pins exactly the policy values it was authorized under.
-- No pooled connection or transaction survives across the socket write.
ALTER TABLE sessions ADD UNIQUE (token_hash, member, expires);
ALTER TABLE members ADD UNIQUE (name, workspace);
ALTER TABLE channels ADD UNIQUE (id, workspace);
CREATE TABLE deliveries (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    token_hash bytea NOT NULL, member text NOT NULL, expires timestamptz NOT NULL,
    workspace text NOT NULL, channel text NOT NULL,
    FOREIGN KEY (token_hash, member, expires) REFERENCES sessions(token_hash, member, expires),
    FOREIGN KEY (member, workspace) REFERENCES members(name, workspace),
    FOREIGN KEY (channel, workspace) REFERENCES channels(id, workspace),
    FOREIGN KEY (member, channel) REFERENCES grants(member, channel)
);
