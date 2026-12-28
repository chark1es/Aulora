-- When owners were last told that a restore's old database still keeps deleted
-- files in the storage. Null while there is none.
ALTER TABLE checkup ADD COLUMN old_database_mailed_at bigint;
