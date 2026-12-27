-- linchpin-auth-server schema, version 12: no desktop sign-in (ADR 0028).
--
-- The browser application is the only staff app. This ends every desktop
-- sign-in for good: it deletes the codes, devices and device tokens, and every
-- delegated token that a device obtained. Browser sessions and the tokens they
-- obtained stay valid.

-- One audit row for each device that this migration signs out.
INSERT INTO audit_events (at, event, outcome, subject_id)
SELECT CAST(strftime('%s', 'now') AS INTEGER), 'device_revoked', 'succeeded', id
FROM   devices
WHERE  revoked = 0;

-- SQLite makes a counter row for audit_events even when the statement above adds
-- no row. fresh-init refuses a database that has any row, so remove that one.
-- A counter that was in use is not 0 and stays.
DELETE FROM sqlite_sequence WHERE name = 'audit_events' AND seq = 0;

-- A notice that still waits must reach the member. It uses the browser text,
-- which names the time of the sign-in.
UPDATE notices SET event = 'new_session' WHERE event = 'new_device';
ALTER TABLE notices DROP COLUMN device_label;

-- A delegated token now always comes from a browser session.
CREATE TABLE delegated_tokens_v12 (
    hash       TEXT    PRIMARY KEY NOT NULL,
    session_id TEXT    NOT NULL REFERENCES sessions(id),
    user_id    TEXT    NOT NULL REFERENCES users(id),
    audience   TEXT    NOT NULL,
    expires_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);

INSERT INTO delegated_tokens_v12 (hash, session_id, user_id, audience, expires_at, created_at)
SELECT hash, session_id, user_id, audience, expires_at, created_at
FROM   delegated_tokens
WHERE  session_id IS NOT NULL
ORDER  BY rowid;

DROP TABLE delegated_tokens;
ALTER TABLE delegated_tokens_v12 RENAME TO delegated_tokens;

CREATE INDEX delegated_tokens_session    ON delegated_tokens(session_id);
CREATE INDEX delegated_tokens_expires_at ON delegated_tokens(expires_at);

DROP TABLE device_tokens;
DROP TABLE devices;
DROP TABLE native_codes;
