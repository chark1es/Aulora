-- When a report was last tried, so that months which are refused every time don't keep
-- the others from their turn.
ALTER TABLE license_months ADD COLUMN tried_at bigint;
