-- One row. Removing the key keeps what was counted and must be reported.
CREATE TABLE license (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    -- Sealed. 1.x kept it in the open.
    key_sealed text,
    -- SHA-256 in hexadecimal. The licensing server signs it into its answers.
    key_hash text,
    -- The last answer about this key, with the names of 1.x. Its times and
    -- `seats` are whole numbers.
    verdict jsonb,
    attempted_at bigint,
    -- Why the last try got no answer.
    problem text,
    CHECK ((key_sealed IS NULL) = (key_hash IS NULL)),
    CHECK (key_hash IS NOT NULL OR verdict IS NULL)
);
INSERT INTO license DEFAULT VALUES;

-- Who was active, once for each month, only to count nobody twice. The rows go
-- once the licensing server has accepted the month's last report. No foreign
-- key: someone who left still counts for the month.
CREATE TABLE license_activity (
    license_id text NOT NULL,
    month text NOT NULL,
    user_id text NOT NULL,
    at bigint NOT NULL,
    PRIMARY KEY (license_id, month, user_id)
);

CREATE TABLE license_months (
    id text NOT NULL UNIQUE,
    license_id text NOT NULL,
    month text NOT NULL CHECK (month ~ '^[0-9]{4}-[0-9]{2}$'),
    -- As of the last report or the import. While the month is open the rows
    -- above can be more.
    active_users bigint NOT NULL DEFAULT 0 CHECK (active_users >= 0),
    reported_at bigint,
    reported_users bigint,
    final_reported boolean NOT NULL DEFAULT false,
    created_at bigint NOT NULL,
    PRIMARY KEY (license_id, month)
);

-- The key that each license's reports are sent with, sealed. It outlives the
-- key above, so that the last report can still be delivered.
CREATE TABLE license_report_keys (
    id text NOT NULL UNIQUE,
    license_id text PRIMARY KEY,
    key_hash text NOT NULL,
    sealed text NOT NULL,
    -- The installation that the license belongs to.
    instance_id text NOT NULL,
    created_at bigint NOT NULL
);
