-- linchpin-auth-server identity schema, version 6: online admission for product
-- management (ADR 0013, contract "Share administration contract"). Bearer
-- values are stored only as SHA-256 hex.

-- One row: the stable random installation identity (`lpa_` + 32 lowercase hex).
-- It is minted once by an explicit server-local command, never derived from
-- the origin, RP ID, host name or the local firm key.
CREATE TABLE installation (
    id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
    auth_installation_id TEXT NOT NULL UNIQUE
        CHECK (length(auth_installation_id) = 36 AND substr(auth_installation_id, 1, 4) = 'lpa_'),
    created_at INTEGER NOT NULL
);

-- A short-lived bearer for exactly one audience, issued to a signed-in native
-- device. Validity is always re-derived from the device and user rows.
CREATE TABLE delegated_tokens (
    hash TEXT PRIMARY KEY NOT NULL,
    device_id TEXT NOT NULL REFERENCES devices(id),
    user_id TEXT NOT NULL REFERENCES users(id),
    audience TEXT NOT NULL,
    expires_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX delegated_tokens_device ON delegated_tokens(device_id);
CREATE INDEX delegated_tokens_expires_at ON delegated_tokens(expires_at);

-- The secret one product installation uses to call the check API. Bound to
-- one audience and one product installation; grants no staff authority.
CREATE TABLE service_credentials (
    id TEXT PRIMARY KEY NOT NULL,
    hash TEXT NOT NULL UNIQUE,
    audience TEXT NOT NULL,
    product_installation_id TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    revoked_at INTEGER
);
CREATE INDEX service_credentials_binding ON service_credentials(audience, product_installation_id);
