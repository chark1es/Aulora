-- `put_out` means that whoever let the guest in lost their own place in the call. Nobody decided
-- anything about the guest, so they may ask again.
ALTER TABLE guests DROP CONSTRAINT guests_status_check;
ALTER TABLE guests ADD CONSTRAINT guests_status_check
    CHECK (status IN ('pending', 'admitted', 'denied', 'removed', 'left', 'displaced',
        'expired', 'put_out'));
