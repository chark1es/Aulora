-- How long the last check and the end of an upload lie apart (D16): an edit that somebody makes in
-- Drive in between can lose its place as head. In milliseconds, by kind of drive and by size.
-- Without the time of an answer, that answer was lost, or Drive held only a part of the last chunk.
--
-- psql "$DATABASE_URL" -f upload-windows.sql
SELECT drive, up_to_mib, count(*) AS sent, count(*) - count(took) AS missing,
    percentile_disc(0.5) WITHIN GROUP (ORDER BY took) AS median, max(took) AS longest,
    array_agg(took ORDER BY took) FILTER (WHERE took IS NOT NULL) AS every_one
FROM (
    SELECT CASE WHEN l.drive_id IS NULL THEN 'My Drive' ELSE 'shared drive' END AS drive,
        -- Nothing for what is larger than that.
        CASE WHEN p.queued_size <= 1048576 THEN 1
             WHEN p.queued_size <= 8388608 THEN 8
             WHEN p.queued_size <= 67108864 THEN 64 END AS up_to_mib,
        w.answered_at - w.checked_at AS took
    FROM drive_windows w
    JOIN drive_pushes p USING (operation)
    JOIN drive_links l ON l.id = p.link_id
    -- The others were checked and never sent.
    WHERE w.sent_at IS NOT NULL
) AS windows
GROUP BY drive, up_to_mib
ORDER BY drive, up_to_mib
