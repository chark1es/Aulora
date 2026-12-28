-- Second factors and the guard that keeps them. Run as the migration role. The
-- server must connect as another role, because an owner can drop a trigger.
CREATE TABLE factors (
    account text PRIMARY KEY,
    -- 'pending' is an enrollment that was never confirmed and protects nothing.
    -- 'recovery_required' blocks sign-in until a verified recovery.
    state text NOT NULL CHECK (state IN ('pending', 'verified', 'recovery_required')),
    totp_secret text CHECK (totp_secret LIKE 'aulora-sse-v1.%'),
    backup_codes text CHECK (backup_codes LIKE 'aulora-sse-v1.%'),
    failures bigint NOT NULL DEFAULT 0 CHECK (failures >= 0),
    locked_until timestamptz,
    CHECK (state = 'recovery_required' OR (totp_secret IS NOT NULL AND backup_codes IS NOT NULL))
);

-- One use of the right to weaken one account's factor.
CREATE TABLE factor_removals (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    account text NOT NULL,
    reason text NOT NULL CHECK (reason IN ('authorized_removal', 'verified_recovery')),
    -- Who asked, and the verification that allowed it.
    actor text NOT NULL CHECK (actor <> ''),
    proof text NOT NULL CHECK (proof <> ''),
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL DEFAULT now() + interval '10 minutes',
    used_at timestamptz
);

-- The inserting role can't choose a grant's times.
CREATE FUNCTION factor_removal_times() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.created_at := clock_timestamp();
    NEW.expires_at := NEW.created_at + interval '10 minutes';
    NEW.used_at := NULL;
    RETURN NEW;
END $$;
CREATE TRIGGER factor_removal_times BEFORE INSERT ON factor_removals
    FOR EACH ROW EXECUTE FUNCTION factor_removal_times();

-- SECURITY DEFINER, because the server's role can't update a grant itself.
CREATE FUNCTION guard_factor() RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER AS $$
DECLARE
    weakened boolean;
    reasons text[] := ARRAY['authorized_removal', 'verified_recovery'];
BEGIN
    IF TG_OP = 'TRUNCATE' THEN
        RAISE EXCEPTION 'factors cannot be truncated' USING ERRCODE = 'insufficient_privilege';
    END IF;
    IF TG_OP = 'DELETE' THEN
        weakened := OLD.state <> 'pending';
    ELSE
        IF NEW.account <> OLD.account THEN
            RAISE EXCEPTION 'a factor cannot move to another account'
                USING ERRCODE = 'insufficient_privilege';
        END IF;
        IF OLD.state = 'recovery_required' AND NEW.state <> OLD.state THEN
            weakened := true;
            reasons := ARRAY['verified_recovery'];
        ELSE
            weakened := OLD.state <> 'pending' AND (
                NEW.state = 'pending'
                OR (OLD.totp_secret IS NOT NULL AND NEW.totp_secret IS NULL)
                OR (OLD.backup_codes IS NOT NULL AND NEW.backup_codes IS NULL)
                -- A re-seal always changes the key version. The same version
                -- with another envelope is a replaced secret.
                OR (NEW.totp_secret IS DISTINCT FROM OLD.totp_secret
                    AND split_part(NEW.totp_secret, '.', 2) = split_part(OLD.totp_secret, '.', 2))
            );
        END IF;
    END IF;
    IF weakened THEN
        UPDATE factor_removals SET used_at = clock_timestamp()
        WHERE id::text = current_setting('aulora.factor_removal', true)
            AND account = OLD.account
            AND reason = ANY (reasons)
            AND used_at IS NULL
            AND expires_at > clock_timestamp();
        IF NOT FOUND THEN
            RAISE EXCEPTION 'removing a second factor needs an unused grant'
                USING ERRCODE = 'insufficient_privilege';
        END IF;
    END IF;
    IF TG_OP = 'DELETE' THEN
        RETURN OLD;
    END IF;
    RETURN NEW;
END $$;
-- Resolve names in the schema this was installed in, not the caller's.
DO $$
BEGIN
    EXECUTE format('ALTER FUNCTION guard_factor() SET search_path = pg_catalog, %I, pg_temp',
        current_schema());
END $$;
REVOKE ALL ON FUNCTION guard_factor() FROM PUBLIC;

CREATE TRIGGER guard_factor BEFORE UPDATE OR DELETE ON factors
    FOR EACH ROW EXECUTE FUNCTION guard_factor();
CREATE TRIGGER guard_factor_truncate BEFORE TRUNCATE ON factors
    FOR EACH STATEMENT EXECUTE FUNCTION guard_factor();
-- ALWAYS also fires when session_replication_role is 'replica'.
ALTER TABLE factors ENABLE ALWAYS TRIGGER guard_factor;
ALTER TABLE factors ENABLE ALWAYS TRIGGER guard_factor_truncate;
