-- A typed invite code can be guessed, and a plain SHA-256 confirms a guess to
-- anyone with a copy of the database. The stored value is now
-- HMAC-SHA256(secret, SHA-256(normalized code)). The inner hash is what 1.x
-- stored, so an import can convert it without knowing the code.
--
-- The secret is random and stays the same for good, because an invite can
-- outlive a key version. Only its envelope changes, when it is sealed again.
CREATE TABLE invite_secret (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    sealed text NOT NULL CHECK (sealed LIKE 'aulora-sse-v1.%')
);
-- The new name makes code that still writes a plain hash fail.
ALTER TABLE invites RENAME COLUMN code_hash TO code_mac;
-- No server has invites yet. In a test database they end here, without the
-- hash, and stay in the list.
UPDATE invites SET code_mac = sha256(gen_random_uuid()::text::bytea);
