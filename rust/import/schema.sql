-- Private Identity-100 restore. No grant or session is issued by the importer.
CREATE TABLE IF NOT EXISTS restore_checkpoint (
    singleton boolean PRIMARY KEY CHECK(singleton),
    digest text NOT NULL,
    cursor integer NOT NULL CHECK(cursor BETWEEN 0 AND 250)
);
CREATE TABLE IF NOT EXISTS identities (
    id text PRIMARY KEY,
    uid text NOT NULL UNIQUE,
    email text NOT NULL UNIQUE,
    owner boolean NOT NULL,
    roles text[] NOT NULL,
    password_hash text,
    issuer text,
    subject text,
    factor_state text NOT NULL CHECK(factor_state IN ('disabled','verified','pending','recovery_required')),
    UNIQUE(issuer, subject),
    CHECK((password_hash IS NOT NULL AND issuer IS NULL AND subject IS NULL)
       OR (password_hash IS NULL AND issuer IS NOT NULL AND subject IS NOT NULL))
);
-- Updating a password cannot overwrite or remove a second factor.
CREATE TABLE IF NOT EXISTS factors (
    account text PRIMARY KEY REFERENCES identities,
    secret text NOT NULL,
    backup_codes text NOT NULL,
    recovery text NOT NULL CHECK(recovery='preserved'),
    failures bigint NOT NULL CHECK(failures >= 0),
    locked_until bigint
);
CREATE TABLE IF NOT EXISTS bans (
    source_id text PRIMARY KEY,
    account text NOT NULL REFERENCES identities,
    actor text NOT NULL,
    reason text,
    issued bigint NOT NULL,
    expires bigint
);
CREATE TABLE IF NOT EXISTS resource_policy (
    kind text NOT NULL CHECK(kind IN ('roles','categories','channels','channelMembers')),
    id text NOT NULL,
    data jsonb NOT NULL,
    PRIMARY KEY(kind,id)
);
CREATE UNIQUE INDEX IF NOT EXISTS private_members ON resource_policy
    ((data->>'channelId'),(data->>'userId')) WHERE kind='channelMembers';
CREATE TABLE IF NOT EXISTS sealed_records (
    id text PRIMARY KEY,
    source_id text NOT NULL UNIQUE,
    channel text NOT NULL REFERENCES channels(id),
    author text NOT NULL REFERENCES identities(uid),
    kind text NOT NULL CHECK(kind IN ('files','bodies')),
    envelope jsonb NOT NULL
);
