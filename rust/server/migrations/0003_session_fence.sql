ALTER TABLE sessions ADD UNIQUE (token_hash, member);
ALTER TABLE deliveries DROP CONSTRAINT deliveries_token_hash_member_expires_fkey,
    ADD FOREIGN KEY (token_hash, member) REFERENCES sessions(token_hash, member);
ALTER TABLE sessions DROP CONSTRAINT sessions_token_hash_member_expires_key;

-- The row lock already excludes new FOR SHARE admissions. A fresh snapshot
-- must include leases committed by admissions that we just waited for.
CREATE FUNCTION drain_session() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    deadline timestamptz := clock_timestamp() + interval '8 seconds';
BEGIN
    IF current_setting('transaction_isolation') NOT IN ('read committed', 'read uncommitted') THEN
        RAISE EXCEPTION 'change sessions at READ COMMITTED to drain deliveries';
    END IF;
    WHILE EXISTS (SELECT FROM deliveries WHERE token_hash = OLD.token_hash
                  AND lease_until > clock_timestamp()) LOOP
        IF clock_timestamp() >= deadline THEN
            RAISE EXCEPTION 'session drain timed out';
        END IF;
        PERFORM pg_sleep(0.02);
    END LOOP;
    DELETE FROM deliveries WHERE token_hash = OLD.token_hash AND lease_until <= clock_timestamp();
    IF TG_OP = 'DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END
$$;

CREATE TRIGGER session_fence BEFORE UPDATE OF expires OR DELETE ON sessions
    FOR EACH ROW EXECUTE FUNCTION drain_session();

-- Keep the transaction boundary outside the retry subtransaction.
CREATE OR REPLACE PROCEDURE revoke_access(principal text, scope text, credential_hash bytea DEFAULT NULL)
LANGUAGE plpgsql AS $$
DECLARE
    deadline timestamptz;
BEGIN
    SET LOCAL lock_timeout = '2s';
    FOR attempt IN 1..3 LOOP
        BEGIN
            CASE scope
                WHEN 'session' THEN
                    UPDATE sessions SET revoked_at = clock_timestamp()
                    WHERE member = principal AND token_hash = credential_hash;
                WHEN 'grant' THEN
                    UPDATE grants SET revoked_at = clock_timestamp()
                    WHERE member = principal AND channel = 'design';
                WHEN 'member' THEN
                    UPDATE members SET revoked_at = clock_timestamp() WHERE name = principal;
                ELSE RAISE EXCEPTION 'unknown revocation scope';
            END CASE;
            IF NOT FOUND THEN RAISE EXCEPTION 'unknown revocation principal'; END IF;
            EXIT;
        EXCEPTION WHEN lock_not_available THEN
            IF attempt = 3 THEN RAISE; END IF;
            PERFORM pg_sleep(0.05 * attempt);
        END;
    END LOOP;
    COMMIT;
    SET LOCAL lock_timeout = '1s';
    deadline := clock_timestamp() + interval '8 seconds';
    WHILE EXISTS (
        SELECT FROM deliveries WHERE member = principal
        AND (scope <> 'session' OR token_hash = credential_hash)
        AND (scope <> 'grant' OR channel = 'design')
        AND lease_until > clock_timestamp()
    ) LOOP
        IF clock_timestamp() >= deadline THEN
            RAISE EXCEPTION 'revocation drain timed out, retry revoke_access';
        END IF;
        PERFORM pg_sleep(0.02);
    END LOOP;
    DELETE FROM deliveries WHERE member = principal AND lease_until <= clock_timestamp();
END
$$;
