ALTER TABLE sessions ADD COLUMN revoked_at timestamptz;
ALTER TABLE grants ADD COLUMN revoked_at timestamptz;
ALTER TABLE members ADD COLUMN revoked_at timestamptz;

-- Upgrade with old servers stopped. Their outstanding writes cannot resume.
DELETE FROM deliveries;
ALTER TABLE deliveries ADD COLUMN instance_id text NOT NULL,
    ADD COLUMN lease_until timestamptz NOT NULL DEFAULT clock_timestamp() + interval '5 seconds';

-- Invoke as a top-level CALL. A failed drain can be retried without reopening access.
CREATE PROCEDURE revoke_access(principal text, scope text, credential_hash bytea DEFAULT NULL)
LANGUAGE plpgsql AS $$
DECLARE
    deadline timestamptz := clock_timestamp() + interval '8 seconds';
BEGIN
    SET LOCAL lock_timeout = '2s';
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
    COMMIT;
    SET LOCAL lock_timeout = '1s';
    LOOP
        IF clock_timestamp() >= deadline THEN
            RAISE EXCEPTION 'revocation drain timed out, retry revoke_access';
        END IF;
        EXIT WHEN NOT EXISTS (
            SELECT FROM deliveries WHERE member = principal
            AND (scope <> 'session' OR token_hash = credential_hash)
            AND (scope <> 'grant' OR channel = 'design')
            AND lease_until > clock_timestamp()
        );
        PERFORM pg_sleep(0.02);
    END LOOP;
    DELETE FROM deliveries WHERE member = principal AND lease_until <= clock_timestamp();
END
$$;
