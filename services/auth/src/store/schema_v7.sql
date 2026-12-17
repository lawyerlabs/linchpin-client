-- linchpin-auth-server schema, version 7: session-based delegation for the
-- staff browser PWA (ADR 0014, issue #275).
--
-- delegated_tokens previously required a non-null device_id.  Session-issued
-- tokens have no device row, so device_id becomes nullable and session_id is
-- added.  Exactly one of (device_id, session_id) must be non-null.

-- SQLite cannot ALTER NOT NULL constraints; we re-create the table with the
-- relaxed constraint and migrate existing rows in one transaction.

CREATE TABLE delegated_tokens_v7 (
    hash       TEXT    PRIMARY KEY NOT NULL,
    device_id  TEXT    REFERENCES devices(id),
    session_id TEXT    REFERENCES sessions(id),
    user_id    TEXT    NOT NULL REFERENCES users(id),
    audience   TEXT    NOT NULL,
    expires_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    -- Exactly one source must be set.
    CHECK ((device_id IS NOT NULL) != (session_id IS NOT NULL))
);

INSERT INTO delegated_tokens_v7
    (hash, device_id, session_id, user_id, audience, expires_at, created_at)
SELECT hash, device_id,  NULL,       user_id, audience, expires_at, created_at
FROM   delegated_tokens;

DROP TABLE delegated_tokens;
ALTER TABLE delegated_tokens_v7 RENAME TO delegated_tokens;

CREATE INDEX delegated_tokens_device   ON delegated_tokens(device_id)   WHERE device_id  IS NOT NULL;
CREATE INDEX delegated_tokens_session  ON delegated_tokens(session_id)  WHERE session_id IS NOT NULL;
CREATE INDEX delegated_tokens_expires_at ON delegated_tokens(expires_at);
