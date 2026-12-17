-- linchpin-auth-server identity schema, version 5: the desktop loopback flow
-- (#186; draft "Desktop authorization flow", plan D2). Bearer values are stored
-- only as SHA-256 hex; the one-use authorization code likewise. A rotated
-- refresh row may hold its successor pair sealed under a key derived from the
-- old refresh token (never plaintext) for the 30-second retry grace only.

-- One browser-issued authorization code: bound to the member and browser
-- session that approved it, the hashed client state, the exact loopback
-- return URI and the S256 challenge. Single use, 120 seconds.
CREATE TABLE native_codes (
    code_hash TEXT PRIMARY KEY NOT NULL,
    firm_id TEXT NOT NULL REFERENCES firm(id),
    user_id TEXT NOT NULL REFERENCES users(id),
    session_id TEXT NOT NULL,
    state_hash TEXT NOT NULL,
    redirect_uri TEXT NOT NULL,
    code_challenge TEXT NOT NULL,
    expires_at INTEGER NOT NULL,
    consumed INTEGER NOT NULL DEFAULT 0 CHECK (consumed IN (0, 1)),
    created_at INTEGER NOT NULL
);
CREATE INDEX native_codes_user ON native_codes(user_id);
CREATE INDEX native_codes_expires_at ON native_codes(expires_at);

-- A named desktop installation of one member. The credential family lives no
-- longer than `family_expires_at` (90 days). Revocation is retained state and
-- kills every access and refresh token of the device at once.
CREATE TABLE devices (
    id TEXT PRIMARY KEY NOT NULL,
    firm_id TEXT NOT NULL REFERENCES firm(id),
    user_id TEXT NOT NULL REFERENCES users(id),
    name TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    family_expires_at INTEGER NOT NULL,
    revoked INTEGER NOT NULL DEFAULT 0 CHECK (revoked IN (0, 1)),
    revoked_at INTEGER
);
CREATE INDEX devices_user ON devices(user_id);

CREATE TABLE device_tokens (
    hash TEXT PRIMARY KEY NOT NULL,
    device_id TEXT NOT NULL REFERENCES devices(id),
    kind TEXT NOT NULL CHECK (kind IN ('access', 'refresh')),
    expires_at INTEGER NOT NULL,
    used_at INTEGER,
    successor TEXT,
    successor_sealed BLOB,
    created_at INTEGER NOT NULL
);
CREATE INDEX device_tokens_device ON device_tokens(device_id);

-- New-device notices name the device the member chose (NULL for browsers).
ALTER TABLE notices ADD COLUMN device_label TEXT;
