-- linchpin-auth-server identity schema, version 1 (ADR 0012; auth pilot plan, #182).
-- Times are Unix UTC seconds. Audit rows carry fixed event/outcome labels and opaque
-- internal identifiers only: never emails, names, codes, tokens or credentials.
CREATE TABLE firm (
    -- Singleton deployment: the checked primary key admits exactly one row, so the
    -- schema itself, not only the application check, refuses a second firm.
    id TEXT PRIMARY KEY NOT NULL CHECK (id = 'firm'),
    -- Firm setting for the new-device passkey policy (plan D6). Default off.
    strict_new_device INTEGER NOT NULL DEFAULT 0 CHECK (strict_new_device IN (0, 1)),
    created_at INTEGER NOT NULL
);
CREATE TABLE users (
    id TEXT PRIMARY KEY NOT NULL,
    firm_id TEXT NOT NULL REFERENCES firm(id),
    -- Stored already normalized (trimmed, ASCII, lowercase); the unique index makes
    -- normalized-email uniqueness a schema constraint, not check-then-insert logic.
    email TEXT NOT NULL UNIQUE,
    display_name TEXT NOT NULL,
    active INTEGER NOT NULL CHECK (active IN (0, 1)),
    is_admin INTEGER NOT NULL CHECK (is_admin IN (0, 1)),
    created_at INTEGER NOT NULL
);
CREATE TABLE audit_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at INTEGER NOT NULL,
    event TEXT NOT NULL,
    outcome TEXT NOT NULL,
    -- Opaque internal identifiers; a NULL actor_id means the local operator.
    actor_id TEXT,
    subject_id TEXT
);
CREATE INDEX audit_events_at ON audit_events(at);
