-- Whoever reserves room under a quota changes this row. So two of them can't pass the
-- quota together, also if one runs on an older snapshot: it fails and starts again.
ALTER TABLE storage_limits ADD COLUMN reservations bigint NOT NULL DEFAULT 0;
