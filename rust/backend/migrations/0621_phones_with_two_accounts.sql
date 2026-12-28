-- Two accounts on one phone have the same address, and each has a device of its own. A browser
-- still belongs to whoever signed in there last.
ALTER TABLE devices
    DROP CONSTRAINT devices_address_hash_key,
    ADD CONSTRAINT devices_address UNIQUE (address_hash, user_id);
CREATE UNIQUE INDEX devices_browser ON devices (address_hash) WHERE kind = 'web';
