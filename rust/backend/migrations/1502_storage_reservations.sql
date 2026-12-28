-- Whoever reserves room under a quota changes this row. So two of them can't pass the
-- quota together, also if one runs on an older snapshot: it fails and starts again.
ALTER TABLE storage_limits ADD COLUMN reservations bigint NOT NULL DEFAULT 0;

-- What is stored or promised, in bytes before sealing. An open upload counts with its
-- whole size and its preview from the start, and a version from before it is stored.
-- Copies of an attachment share their bytes.
CREATE VIEW storage_used AS
    SELECT o.size AS bytes FROM attachment_objects o
        WHERE o.state = 'stored' AND NOT EXISTS (SELECT FROM attachment_parts p
            JOIN attachments a ON a.id = p.attachment_id
            WHERE p.key = o.key AND a.state = 'open')
    UNION ALL
    SELECT size + coalesce(thumbnail_size, 0) FROM attachments WHERE state = 'open'
    UNION ALL
    SELECT coalesce(o.length, 0) FROM file_objects o
        WHERE o.state IN ('staged', 'verified') OR (o.state = 'live'
            AND (o.unreferenced_at IS NULL
                OR EXISTS (SELECT FROM file_object_refs r WHERE r.object_key = o.key)));

-- What nobody can reach any more and the bucket still has, and since when. Null if it
-- goes with the next run. Parts that an upload never got to use are among it.
CREATE VIEW storage_deleted AS
    SELECT o.size AS bytes, o.changed_at AS since FROM attachment_objects o
        WHERE o.state = 'doomed' OR (o.state = 'staged' AND NOT EXISTS (
            SELECT FROM attachments a
            WHERE a.id = split_part(o.record, ':', 1) AND a.state = 'open'))
    UNION ALL
    SELECT coalesce(o.length, 0), CASE WHEN o.state = 'live' THEN o.unreferenced_at END
        FROM file_objects o
        WHERE o.state IN ('void', 'claimed') OR (o.state = 'live'
            AND o.unreferenced_at IS NOT NULL
            AND NOT EXISTS (SELECT FROM file_object_refs r WHERE r.object_key = o.key));
