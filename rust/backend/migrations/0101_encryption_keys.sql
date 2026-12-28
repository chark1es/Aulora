-- Key versions and who guards them. Never key material: key_check is a sealed
-- constant that proves a key without revealing it.
CREATE TABLE encryption_keys (
    version text PRIMARY KEY CHECK (version <> '' AND position('.' IN version) = 0),
    provider text NOT NULL CHECK (provider IN ('local', 'vault', 'aws-kms', 'gcp-kms', 'http')),
    kek_id text NOT NULL,
    status text NOT NULL CHECK (status IN ('pending', 'active', 'retired')),
    -- Empty only for versions imported from 1.x, until their key is proven.
    key_check text CHECK (key_check LIKE 'aulora-sse-v1.%'),
    created_at timestamptz NOT NULL DEFAULT now(),
    retired_at timestamptz,
    CHECK (status <> 'pending' OR key_check IS NOT NULL),
    CHECK ((status = 'retired') = (retired_at IS NOT NULL))
);
CREATE UNIQUE INDEX encryption_keys_active ON encryption_keys (status) WHERE status = 'active';

-- Where each re-seal sweep towards a version stopped.
CREATE TABLE reseal_cursors (
    sweep text NOT NULL,
    version text NOT NULL REFERENCES encryption_keys,
    last_id text NOT NULL,
    PRIMARY KEY (sweep, version)
);
