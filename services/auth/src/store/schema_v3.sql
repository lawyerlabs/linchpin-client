-- linchpin-auth-server identity schema, version 3: the browser email-code
-- challenge, its sessions, issuance limits and the new-device notice queue
-- (#183; plan D1-D3, D6). Hash columns hold raw digests, never plaintext:
-- session identifiers are the SHA-256 of a 32-byte random bearer token, and
-- code/CSRF bindings are HMAC tags keyed by the protected key file.

-- One pre-auth email-code transaction: a random browser-bound identifier that
-- carries its own short-lived CSRF value, the claimed address, and the keyed
-- hash of the current code. `user_id` stays NULL when the claimed address does
-- not belong to an active member ("dummy state"); rows are uniform so storage
-- does not disclose membership. Consumption is a conditional update, scoped to
-- this row: single use per transaction, never per code value.
-- Persistent policy marker; registration in #185 will set it, never clear it.
ALTER TABLE users ADD COLUMN ever_registered_passkey INTEGER NOT NULL DEFAULT 0 CHECK (ever_registered_passkey IN (0, 1));

CREATE TABLE login_transactions (
    id TEXT PRIMARY KEY NOT NULL,
    firm_id TEXT NOT NULL REFERENCES firm(id),
    -- The normalized address as claimed. Re-sending needs it again; it is
    -- internal state, never copied to audit events.
    email TEXT NOT NULL,
    user_id TEXT REFERENCES users(id),
    csrf_hash BLOB NOT NULL,
    code_hash BLOB NOT NULL,
    issued_count INTEGER NOT NULL CHECK (issued_count BETWEEN 1 AND 3),
    last_sent_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    failed_attempts INTEGER NOT NULL DEFAULT 0 CHECK (failed_attempts BETWEEN 0 AND 5),
    consumed INTEGER NOT NULL DEFAULT 0 CHECK (consumed IN (0, 1)),
    created_at INTEGER NOT NULL
);
CREATE INDEX login_transactions_expires_at ON login_transactions(expires_at);

-- Browser sessions. The bearer token is stored only as its SHA-256; the CSRF
-- token is independent of it and also stored hashed. The idle window slides on
-- use, the absolute expiry never does; revocation is server-side state.
CREATE TABLE sessions (
    id TEXT PRIMARY KEY NOT NULL,
    firm_id TEXT NOT NULL REFERENCES firm(id),
    user_id TEXT NOT NULL REFERENCES users(id),
    csrf_hash BLOB NOT NULL,
    created_at INTEGER NOT NULL,
    absolute_expires_at INTEGER NOT NULL,
    last_used_at INTEGER NOT NULL,
    idle_expires_at INTEGER NOT NULL,
    revoked INTEGER NOT NULL DEFAULT 0 CHECK (revoked IN (0, 1))
);
CREATE INDEX sessions_user ON sessions(user_id);

-- Sliding-window issuance counters: one row per allowed issuance, keyed by an
-- HMAC-normalized limiter key (`email:`/`ip:`/`subnet:` plus the value), so a
-- copied database does not enumerate attempted addresses or peers. Unknown and
-- disabled addresses draw down the same windows.
CREATE TABLE issuance_events (
    key BLOB NOT NULL,
    at INTEGER NOT NULL
);
CREATE INDEX issuance_events_key_at ON issuance_events(key, at);

-- New-device notices (plan D6): queued in the same transaction that creates
-- the session, delivered by a later worker. `event_id` is the audit row the
-- sign-in produced; notices carry no credentials.
CREATE TABLE notices (
    id TEXT PRIMARY KEY NOT NULL,
    firm_id TEXT NOT NULL REFERENCES firm(id),
    user_id TEXT NOT NULL REFERENCES users(id),
    event_id INTEGER NOT NULL REFERENCES audit_events(id),
    event TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    delivered INTEGER NOT NULL DEFAULT 0 CHECK (delivered IN (0, 1)),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    deliver_after INTEGER NOT NULL
);
CREATE INDEX notices_pending ON notices(delivered, deliver_after);
