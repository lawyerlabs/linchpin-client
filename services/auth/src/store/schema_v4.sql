-- linchpin-auth-server identity schema, version 4: passkeys, their short-lived
-- ceremony state, and single-use administrator recovery authorizations (#185;
-- plan D5/D6). Library ceremony state is stored server-side only and is never
-- sent to a browser; credential and recovery secrets are stored as hashes/tags.

-- A WebAuthn credential bound to one user and the configured RP ID. The
-- library Passkey (public key, counter, flags) is JSON; the raw credential ID is
-- kept separately for lookup and global uniqueness. Removal marks revoked and
-- keeps the row; the live-credential unique index then allows the same
-- authenticator to be registered again by anyone.
CREATE TABLE passkeys (
    id TEXT PRIMARY KEY NOT NULL,
    firm_id TEXT NOT NULL REFERENCES firm(id),
    user_id TEXT NOT NULL REFERENCES users(id),
    credential_id BLOB NOT NULL,
    rp_id TEXT NOT NULL,
    passkey TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    revoked INTEGER NOT NULL DEFAULT 0 CHECK (revoked IN (0, 1))
);
CREATE UNIQUE INDEX passkeys_live_credential ON passkeys(credential_id) WHERE revoked = 0;
CREATE INDEX passkeys_user ON passkeys(user_id);

-- One in-progress WebAuthn ceremony: registration is bound to the authenticated
-- session that started it, authentication is browser-bound (plan D6 state row).
-- `user_id` is NULL for discoverable sign-in, which carries no user until the
-- credential is identified at finish. `binding_hash` is a keyed tag over the
-- ceremony id and its browser-held CSRF value (or the session id hash for
-- registration). `rp_id` is the RP ID the ceremony was issued under: an
-- assertion from a credential registered under an older RP ID fails the
-- library's own rpIdHash check and the passkey row's RP ID must match too.
-- Rows are one-use, expire after five minutes and are purged.
CREATE TABLE passkey_ceremonies (
    id TEXT PRIMARY KEY NOT NULL,
    firm_id TEXT NOT NULL REFERENCES firm(id),
    user_id TEXT REFERENCES users(id),
    kind TEXT NOT NULL CHECK (kind IN ('registration', 'authentication')),
    binding_hash BLOB NOT NULL,
    state TEXT NOT NULL,
    rp_id TEXT NOT NULL,
    origin TEXT NOT NULL,
    expires_at INTEGER NOT NULL,
    consumed INTEGER NOT NULL DEFAULT 0 CHECK (consumed IN (0, 1)),
    created_at INTEGER NOT NULL
);
CREATE INDEX passkey_ceremonies_expires_at ON passkey_ceremonies(expires_at);

-- A single-use administrator recovery authorization for one member (plan D6).
-- Only the keyed tag of the raw token is stored; the token is shown once to the
-- granting administrator. One live grant per user, consumed atomically inside
-- the sign-in transaction that also proves inbox control.
CREATE TABLE recovery_grants (
    id TEXT PRIMARY KEY NOT NULL,
    firm_id TEXT NOT NULL REFERENCES firm(id),
    user_id TEXT NOT NULL REFERENCES users(id),
    granted_by TEXT NOT NULL REFERENCES users(id),
    token_tag BLOB NOT NULL,
    expires_at INTEGER NOT NULL,
    consumed INTEGER NOT NULL DEFAULT 0 CHECK (consumed IN (0, 1)),
    revoked INTEGER NOT NULL DEFAULT 0 CHECK (revoked IN (0, 1)),
    created_at INTEGER NOT NULL
);
CREATE UNIQUE INDEX recovery_grants_live ON recovery_grants(user_id) WHERE consumed = 0 AND revoked = 0;
CREATE INDEX recovery_grants_user ON recovery_grants(user_id);
