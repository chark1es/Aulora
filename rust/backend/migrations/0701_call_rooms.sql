-- What meetings add to calls: guests, rooms of their own, and transcription.
ALTER TABLE calls
    -- The transcript that is being written of it. Everyone in the call sees it.
    ADD COLUMN transcript text;
ALTER TABLE call_seats
    -- Names the seat in LiveKit, where everyone in the room sees it. An account's
    -- ID is nothing for a guest.
    ADD COLUMN key text,
    -- Sealed, and only for a guest, whose session is the user_id.
    ADD COLUMN guest_name text;
UPDATE call_seats SET key = gen_random_uuid()::text;
ALTER TABLE call_seats ALTER COLUMN key SET NOT NULL;
ALTER TABLE call_limits
    -- An invite-only meeting took the room over, and they weren't on its list.
    -- They may come back as soon as somebody lets them in.
    ADD COLUMN displaced boolean NOT NULL DEFAULT false;
