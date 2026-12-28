-- Uploaded files. Names and the like are sealed under the scopes of 1.x, so its
-- rows fit as they are, with their IDs and times.
CREATE TABLE attachments (
    id text PRIMARY KEY,
    uploader text NOT NULL REFERENCES users,
    -- Who may read it: whoever may read this.
    place text NOT NULL CHECK (place IN ('own', 'channel', 'board', 'profile', 'workspace')),
    place_id text,
    state text NOT NULL CHECK (state IN ('open', 'ready')),
    size bigint NOT NULL CHECK (size >= 0),
    -- Null without a thumbnail.
    thumbnail_size bigint CHECK (thumbnail_size > 0),
    name text,
    mime text,
    -- What the first bytes are, sealed like `mime`. Null if they say nothing.
    detected text,
    dimensions text,
    blurhash text,
    created_at bigint NOT NULL,
    -- Since when nothing uses it. Null while something does.
    idle_since bigint,
    CHECK ((place IN ('channel', 'board', 'profile')) = (place_id IS NOT NULL))
);
CREATE INDEX attachments_uploader ON attachments (uploader);
CREATE INDEX attachments_place ON attachments (place, place_id);
CREATE INDEX attachments_idle ON attachments (idle_since) WHERE idle_since IS NOT NULL;

-- One object in the bucket. A key is random and never used twice.
CREATE TABLE attachment_objects (
    key text PRIMARY KEY,
    -- What the seal is bound to. The original upload's ID in 1.x.
    record text NOT NULL,
    size bigint NOT NULL,
    state text NOT NULL CHECK (state IN ('staged', 'stored', 'doomed')),
    -- Of the sealed bytes. Backups check these.
    sha256 bytea CHECK (octet_length(sha256) = 32),
    bytes bigint,
    changed_at bigint NOT NULL,
    CHECK (state <> 'stored' OR (sha256 IS NOT NULL AND bytes IS NOT NULL))
);
CREATE INDEX attachment_objects_left ON attachment_objects (state, changed_at)
    WHERE state <> 'stored';

-- A copy of an attachment names the same objects.
CREATE TABLE attachment_parts (
    attachment_id text NOT NULL REFERENCES attachments ON DELETE CASCADE,
    variant text NOT NULL CHECK (variant IN ('original', 'thumbnail')),
    idx integer NOT NULL CHECK (idx >= 0),
    key text NOT NULL REFERENCES attachment_objects,
    PRIMARY KEY (attachment_id, variant, idx)
);
CREATE INDEX attachment_parts_key ON attachment_parts (key);

-- What holds an attachment: a message, a card, a profile, the logo.
CREATE TABLE attachment_uses (
    feature text NOT NULL,
    holder text NOT NULL,
    attachment_id text NOT NULL REFERENCES attachments,
    position integer NOT NULL,
    PRIMARY KEY (feature, holder, attachment_id)
);
CREATE INDEX attachment_uses_attachment ON attachment_uses (attachment_id);

-- What an owner set. Null means the server's own setting.
CREATE TABLE attachment_limits (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    max_bytes bigint CHECK (max_bytes >= 1024)
);
INSERT INTO attachment_limits DEFAULT VALUES;

CREATE VIEW stored_objects_attachments AS
    SELECT o.key, o.sha256, o.bytes FROM attachment_objects o
    WHERE o.state = 'stored' AND EXISTS (SELECT FROM attachment_parts p WHERE p.key = o.key);
