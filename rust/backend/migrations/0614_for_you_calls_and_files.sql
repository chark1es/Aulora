-- Repeated calls of one person in one place are one entry, so that they can't push everything
-- else off the list.
ALTER TABLE for_you ADD COLUMN count integer NOT NULL DEFAULT 1;
UPDATE for_you f SET count = (SELECT count(*) FROM for_you o WHERE o.kind = 'missed_call'
        AND o.user_id = f.user_id AND o.seen_at IS NULL AND o.actor IS NOT DISTINCT FROM f.actor
        AND o.channel_id IS NOT DISTINCT FROM f.channel_id)
    WHERE f.kind = 'missed_call' AND f.seen_at IS NULL;
DELETE FROM for_you f USING for_you n
    WHERE f.kind = 'missed_call' AND n.kind = 'missed_call' AND n.user_id = f.user_id
        AND n.actor IS NOT DISTINCT FROM f.actor
        AND n.channel_id IS NOT DISTINCT FROM f.channel_id AND (n.at, n.id) > (f.at, f.id);
CREATE UNIQUE INDEX for_you_callers ON for_you (user_id, actor, channel_id)
    NULLS NOT DISTINCT WHERE kind = 'missed_call';

-- What the file side tells someone is on the list, too.
ALTER TABLE for_you DROP CONSTRAINT for_you_kind_check,
    ADD CONSTRAINT for_you_kind_check CHECK (kind IN
        ('missed_call', 'meeting', 'card', 'review', 'connection', 'file'));
