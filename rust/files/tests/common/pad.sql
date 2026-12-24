-- 10,000 files of one revision each, with a conflict and a hold apiece. Their
-- revisions date from the far future, so no retention rule ever touches them,
-- and their objects are never in the bucket.
INSERT INTO files SELECT md5('pad' || i), 'w', 'padding', 'pdf' FROM generate_series(1, 10000) i;
INSERT INTO file_grants SELECT id, 'mira', true, NULL FROM files WHERE name = 'padding';
INSERT INTO objects(key, file_id, member, payload, digest, length, state, lease_until)
    SELECT 'o/' || md5('key' || id), id, 'mira', '', decode(repeat('00', 32), 'hex'), 1, 'live', 9000000000000000000
    FROM files WHERE name = 'padding';
-- Stages in flight, so that index pages are not shared as they are in a database
-- holding one test's few rows.
INSERT INTO objects(key, file_id, payload, digest, length, state, lease_until)
    SELECT 'o/' || md5(state || i), md5('pad' || i), '', decode(repeat('00', 32), 'hex'), 1, state,
        9000000000000000000
    FROM generate_series(1, 5000) i, unnest(ARRAY['staged', 'verified']) AS state;
INSERT INTO revisions(file_id, author, save_id, object_key, digest, length, created_at)
    SELECT file_id, 'mira', 'pad', key, digest, length, 9000000000000000000
    FROM objects WHERE member = 'mira';
INSERT INTO object_refs SELECT id, file_id, object_key FROM revisions WHERE save_id = 'pad';
INSERT INTO file_heads(file_id, revision_id) SELECT file_id, id FROM revisions WHERE save_id = 'pad';
INSERT INTO conflicts(file_id, base, tip) SELECT file_id, id, id FROM revisions WHERE save_id = 'pad';
INSERT INTO holds SELECT id, 'open_gap', 'pad' FROM revisions WHERE save_id = 'pad';
ANALYZE;
