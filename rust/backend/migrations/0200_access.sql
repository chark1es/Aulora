-- Who may do what. Every change of these rows happens under the policy lock
-- in src/access/store.rs, so a command that has checked access can rely on it.
-- Only addresses and channel_preferences decide nothing for a member.
CREATE TABLE workspace (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    -- Null until the first owner claims the server.
    id text,
    claimed_at bigint,
    name text NOT NULL DEFAULT 'Aulora',
    description text NOT NULL DEFAULT '',
    icon_seed text NOT NULL DEFAULT 'aulora:server:default',
    logo text,
    settings jsonb NOT NULL DEFAULT '{}',
    CHECK ((id IS NULL) = (claimed_at IS NULL))
);
INSERT INTO workspace DEFAULT VALUES;

CREATE TABLE roles (
    id text PRIMARY KEY,
    name text NOT NULL,
    color text,
    position integer NOT NULL CHECK (position >= 0),
    -- The 64 bits of a mask, unchanged from 1.x.
    permissions bigint NOT NULL,
    hoisted boolean NOT NULL DEFAULT false,
    mentionable boolean NOT NULL DEFAULT false,
    CHECK (id <> 'everyone' OR position = 0)
);

CREATE TABLE members (
    user_id text PRIMARY KEY REFERENCES users,
    owner boolean NOT NULL DEFAULT false,
    nickname text,
    joined_at bigint NOT NULL,
    timeout_until bigint,
    -- Only for a bot, which holds exactly this and never the everyone role.
    bot_grants bigint,
    -- The bot sees only the channels in bot_channels.
    bot_scoped boolean NOT NULL DEFAULT false,
    CHECK (bot_grants IS NULL OR NOT owner),
    CHECK (bot_grants IS NOT NULL OR NOT bot_scoped)
);
CREATE INDEX members_joined ON members (joined_at, user_id);
CREATE INDEX members_owner ON members (user_id) WHERE owner;

CREATE TABLE member_roles (
    user_id text NOT NULL REFERENCES members ON DELETE CASCADE,
    -- Everyone holds the everyone role, so it has no rows.
    role_id text NOT NULL REFERENCES roles ON DELETE CASCADE CHECK (role_id <> 'everyone'),
    PRIMARY KEY (user_id, role_id)
);
CREATE INDEX member_roles_role ON member_roles (role_id);

-- A ban ends by itself when the clock passes expires_at. Old rows are swept later.
CREATE TABLE bans (
    user_id text PRIMARY KEY REFERENCES users,
    actor text,
    reason text,
    at bigint NOT NULL,
    expires_at bigint
);
CREATE INDEX bans_at ON bans (at, user_id);

CREATE TABLE categories (
    id text PRIMARY KEY,
    name text NOT NULL,
    position integer NOT NULL
);

CREATE TABLE channels (
    id text PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('text', 'announcement', 'voice', 'dm', 'group_dm')),
    category_id text REFERENCES categories ON DELETE SET NULL,
    -- Sealed, as in 1.x.
    name text,
    topic text,
    position integer NOT NULL DEFAULT 0,
    private boolean NOT NULL DEFAULT false,
    archived boolean NOT NULL DEFAULT false,
    -- The kind and the sorted people of a conversation, in the form of 1.x.
    dm_key text UNIQUE,
    created_at bigint NOT NULL,
    CHECK ((kind IN ('dm', 'group_dm')) = (dm_key IS NOT NULL)),
    CHECK (dm_key IS NULL OR (category_id IS NULL AND NOT private))
);
CREATE INDEX channels_category ON channels (category_id);

-- Decides who sees a private channel or a conversation. In a public channel it
-- only says who has joined.
CREATE TABLE channel_members (
    channel_id text NOT NULL REFERENCES channels ON DELETE CASCADE,
    user_id text NOT NULL REFERENCES users,
    joined_at bigint NOT NULL,
    PRIMARY KEY (channel_id, user_id)
);
CREATE INDEX channel_members_user ON channel_members (user_id, joined_at);

CREATE TABLE bot_channels (
    user_id text NOT NULL REFERENCES members ON DELETE CASCADE,
    channel_id text NOT NULL REFERENCES channels ON DELETE CASCADE,
    PRIMARY KEY (user_id, channel_id)
);

CREATE TABLE overrides (
    category_id text REFERENCES categories ON DELETE CASCADE,
    channel_id text REFERENCES channels ON DELETE CASCADE,
    role_id text REFERENCES roles ON DELETE CASCADE,
    user_id text REFERENCES users,
    allow bigint NOT NULL,
    deny bigint NOT NULL,
    CHECK (num_nonnulls(category_id, channel_id) = 1),
    CHECK (num_nonnulls(role_id, user_id) = 1),
    CHECK (allow & deny = 0),
    UNIQUE NULLS NOT DISTINCT (category_id, channel_id, role_id, user_id)
);
CREATE INDEX overrides_channel ON overrides (channel_id);
CREATE INDEX overrides_role ON overrides (role_id);
CREATE INDEX overrides_user ON overrides (user_id);

-- Personal, and never shown to anyone else.
CREATE TABLE channel_preferences (
    user_id text NOT NULL REFERENCES users,
    channel_id text NOT NULL REFERENCES channels ON DELETE CASCADE,
    pinned_at bigint,
    hidden boolean NOT NULL DEFAULT false,
    PRIMARY KEY (user_id, channel_id)
);

-- What identity last said about an account's address.
CREATE TABLE addresses (
    user_id text PRIMARY KEY REFERENCES users,
    email text NOT NULL,
    verified boolean NOT NULL
);

CREATE TABLE invites (
    id text PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('link', 'email', 'code')),
    -- SHA-256 of the normalized code. The code itself is never stored.
    code_hash bytea NOT NULL CHECK (octet_length(code_hash) = 32),
    hint text NOT NULL,
    created_by text NOT NULL,
    created_at bigint NOT NULL,
    max_uses integer NOT NULL CHECK (max_uses >= 0),
    uses integer NOT NULL DEFAULT 0,
    expires_at bigint,
    revoked_at bigint,
    email text,
    note text,
    CHECK (uses >= 0 AND (max_uses = 0 OR uses <= max_uses)),
    CHECK (kind <> 'email' OR (email IS NOT NULL AND max_uses = 1))
);
-- Not unique: a code can be used again once its older invite has ended.
CREATE INDEX invites_code ON invites (code_hash);
CREATE INDEX invites_age ON invites (created_at, id);
CREATE INDEX invites_creator ON invites (created_by);

CREATE TABLE invite_redemptions (
    invite_id text NOT NULL REFERENCES invites ON DELETE CASCADE,
    user_id text NOT NULL,
    at bigint NOT NULL
);
CREATE INDEX invite_redemptions_invite ON invite_redemptions (invite_id, at);

CREATE TABLE allowlist (
    id text PRIMARY KEY,
    pattern text NOT NULL UNIQUE,
    note text,
    added_by text NOT NULL,
    added_at bigint NOT NULL
);

-- No foreign keys: the log outlives what it speaks of.
CREATE TABLE audit_log (
    id text PRIMARY KEY,
    actor text,
    action text NOT NULL,
    target text,
    metadata jsonb NOT NULL,
    at bigint NOT NULL
);
CREATE INDEX audit_log_at ON audit_log (at, id);
CREATE INDEX audit_log_actor ON audit_log (actor, at, id);
CREATE INDEX audit_log_action ON audit_log (action text_pattern_ops, at, id);
