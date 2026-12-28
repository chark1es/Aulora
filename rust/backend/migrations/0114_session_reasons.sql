-- Why a session is over, for the device that had it. Whoever ends sessions says it.
-- Nothing means that nobody knows, and then a device keeps what somebody wrote there. A
-- restore ends sessions like that, because it can't tell what has happened since the backup.
ALTER TABLE sessions
    ADD COLUMN reason text CHECK (reason IN ('ended', 'password_changed', 'ran_out'));
