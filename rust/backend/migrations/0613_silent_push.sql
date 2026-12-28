-- What was read or taken back elsewhere, for the phones that still show a notice about it.

-- The phone hears, or has heard, that this one is over.
ALTER TABLE wakes ADD COLUMN over boolean NOT NULL DEFAULT false;

ALTER TABLE devices
    -- When this device wants no silent push. See `Quiet` in the API.
    ADD COLUMN quiet jsonb,
    -- When to tell it that something is over. Empty if there is nothing to tell.
    ADD COLUMN hush_at bigint,
    -- A call stopped ringing, which can't wait.
    ADD COLUMN hush_ended boolean NOT NULL DEFAULT false,
    ADD COLUMN hushed_at bigint;
CREATE INDEX devices_hush ON devices (hush_at) WHERE hush_at IS NOT NULL;

-- A notice that was taken back is deleted, so what it was about stays here for a week.
CREATE TABLE gone_notices (
    device_id text NOT NULL REFERENCES devices ON DELETE CASCADE,
    kind text NOT NULL,
    subject text NOT NULL,
    at bigint NOT NULL,
    PRIMARY KEY (device_id, kind, subject)
);
CREATE INDEX gone_notices_at ON gone_notices (at);

-- An older relay doesn't know silent pushes. One row at most.
CREATE TABLE silent_relay (
    id boolean PRIMARY KEY DEFAULT true CHECK (id),
    off_until bigint NOT NULL
);
