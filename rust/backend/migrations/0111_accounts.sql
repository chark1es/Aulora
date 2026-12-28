-- Every account that can sign in. A deleted account loses this row and keeps
-- its row in users, because shared history still names it.
CREATE TABLE accounts (
    user_id text PRIMARY KEY REFERENCES users,
    -- Trimmed and in lower case.
    email text NOT NULL UNIQUE,
    -- Null only for addresses from 1.x and the first owner, until proven.
    email_verified_at bigint,
    name text NOT NULL,
    -- Null for people who only use a provider.
    password_hash text,
    created_at bigint NOT NULL
);
-- One identity at one provider. The issuer is part of the key, because two
-- issuers can use the same subject for different people.
CREATE TABLE logins (
    issuer text NOT NULL,
    subject text NOT NULL,
    provider text NOT NULL,
    user_id text NOT NULL REFERENCES accounts ON DELETE CASCADE,
    created_at bigint NOT NULL,
    PRIMARY KEY (issuer, subject)
);
CREATE INDEX logins_user ON logins (user_id);

-- The guard is in 0110, as the crypto crate ships it. A factor has no cascade
-- from accounts: deleting an account needs a grant like any other removal.
ALTER TABLE factors
    ADD CONSTRAINT factors_account FOREIGN KEY (account) REFERENCES users,
    -- The last TOTP step that was accepted. A code never works twice.
    ADD COLUMN used_step bigint NOT NULL DEFAULT 0,
    ADD COLUMN created_at bigint NOT NULL;
CREATE FUNCTION keep_used_step() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.used_step < OLD.used_step THEN
        RAISE EXCEPTION 'a used code cannot become new again'
            USING ERRCODE = 'insufficient_privilege';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER keep_used_step BEFORE UPDATE ON factors
    FOR EACH ROW EXECUTE FUNCTION keep_used_step();

-- What proved that a factor may be removed. Never changed or deleted.
CREATE TABLE factor_verifications (
    id text PRIMARY KEY,
    account text NOT NULL REFERENCES users,
    kind text NOT NULL CHECK (kind IN ('code', 'session', 'owner', 'operator')),
    created_at bigint NOT NULL
);
ALTER TABLE factor_removals
    ADD CONSTRAINT factor_removals_proof FOREIGN KEY (proof) REFERENCES factor_verifications;

-- Everything below is short-lived. IDs are SHA-256 digests of random secrets
-- that only the client holds, and each row works once.

-- The password or provider was right, and the second factor is still missing.
CREATE TABLE factor_challenges (
    id bytea PRIMARY KEY CHECK (octet_length(id) = 32),
    user_id text NOT NULL REFERENCES users,
    attempts integer NOT NULL DEFAULT 0,
    expires_at bigint NOT NULL
);
CREATE INDEX factor_challenges_user ON factor_challenges (user_id);

-- Someone must type the code that was mailed to `email`. The ID stays with the
-- client that asked, so the code is useless to anyone else.
CREATE TABLE email_proofs (
    id bytea PRIMARY KEY CHECK (octet_length(id) = 32),
    email text NOT NULL,
    -- Registration has a name and a password hash, a provider sign-in has an
    -- identity, and an account that confirms its own address has a user.
    name text,
    password_hash text,
    identity jsonb,
    user_id text REFERENCES users,
    -- Null if the address already has an account. No code works then.
    code_hash bytea,
    attempts integer NOT NULL DEFAULT 0,
    sent integer NOT NULL DEFAULT 1,
    expires_at bigint NOT NULL,
    CHECK (num_nonnulls(password_hash, identity, user_id) = 1)
);

CREATE TABLE password_resets (
    token_hash bytea PRIMARY KEY CHECK (octet_length(token_hash) = 32),
    user_id text NOT NULL REFERENCES users,
    expires_at bigint NOT NULL
);
CREATE INDEX password_resets_user ON password_resets (user_id);

-- A browser that was sent to a provider. The cookie's digest ties the way back
-- to the same browser.
CREATE TABLE provider_visits (
    state_hash bytea PRIMARY KEY CHECK (octet_length(state_hash) = 32),
    cookie_hash bytea NOT NULL CHECK (octet_length(cookie_hash) = 32),
    provider text NOT NULL,
    return_to text NOT NULL,
    -- SHA-256 of the client's verifier, and the client's own name for this try.
    challenge bytea NOT NULL CHECK (octet_length(challenge) = 32),
    tx text NOT NULL,
    expires_at bigint NOT NULL
);

-- What the provider said, waiting for the client that started the visit.
CREATE TABLE handoffs (
    code_hash bytea PRIMARY KEY CHECK (octet_length(code_hash) = 32),
    challenge bytea NOT NULL,
    identity jsonb NOT NULL,
    expires_at bigint NOT NULL
);

-- One row. The first owner claims the server with the token.
CREATE TABLE setup (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    token_hash bytea,
    token_expires_at bigint,
    workspace text,
    owner_id text REFERENCES users,
    claimed_at bigint,
    -- When a relay first accepted a test mail. Nobody else can join before.
    mail_accepted_at bigint,
    CHECK ((token_hash IS NULL) = (token_expires_at IS NULL)),
    CHECK ((claimed_at IS NULL) = (owner_id IS NULL)),
    CHECK (claimed_at IS NULL OR token_hash IS NULL)
);
INSERT INTO setup DEFAULT VALUES;

-- An owner's value for a variable. It wins over the environment.
CREATE TABLE setting_overrides (
    key text PRIMARY KEY,
    sealed text NOT NULL,
    updated_at bigint NOT NULL,
    updated_by text NOT NULL REFERENCES users
);
-- A sign-in method that an owner switched on or off.
CREATE TABLE sign_in_methods (
    method text PRIMARY KEY,
    enabled boolean NOT NULL
);
CREATE TABLE mail_settings (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    provider text NOT NULL CHECK (provider IN ('smtp', 'resend')),
    sender text NOT NULL,
    host text NOT NULL,
    port integer NOT NULL CHECK (port BETWEEN 1 AND 65535),
    tls text NOT NULL CHECK (tls IN ('implicit', 'starttls', 'none')),
    username text NOT NULL,
    password_sealed text,
    resend_key_sealed text,
    -- Changes with every save, so that a test counts only for what it tested.
    revision text NOT NULL,
    tested_at bigint,
    updated_at bigint NOT NULL,
    updated_by text NOT NULL REFERENCES users
);
