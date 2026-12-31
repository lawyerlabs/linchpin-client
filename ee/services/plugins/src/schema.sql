CREATE TABLE IF NOT EXISTS packages (
    package TEXT NOT NULL,
    digest TEXT NOT NULL,
    manifest BLOB NOT NULL,
    PRIMARY KEY (package, digest)
);
CREATE TABLE IF NOT EXISTS approvals (
    package TEXT NOT NULL,
    digest TEXT NOT NULL,
    approval BLOB NOT NULL,
    PRIMARY KEY (package, digest),
    FOREIGN KEY (package, digest) REFERENCES packages
);
CREATE TABLE IF NOT EXISTS installs (
    package TEXT PRIMARY KEY,
    digest TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('ready', 'disabled', 'removed')),
    epoch INTEGER NOT NULL CHECK (epoch > 0),
    FOREIGN KEY (package, digest) REFERENCES approvals
);
CREATE TABLE IF NOT EXISTS key_changes (
    package TEXT NOT NULL REFERENCES installs (package),
    secret TEXT NOT NULL, -- empty for an uninstall
    PRIMARY KEY (package, secret)
);
CREATE TABLE IF NOT EXISTS access_grants (
    package TEXT NOT NULL REFERENCES installs (package),
    staff TEXT NOT NULL,
    PRIMARY KEY (package, staff)
);
-- Staff who may publish firm templates (Draft). Always a subset of access_grants.
CREATE TABLE IF NOT EXISTS template_publishers (
    package TEXT NOT NULL REFERENCES installs (package),
    staff TEXT NOT NULL,
    PRIMARY KEY (package, staff)
);
-- The database also clears the grant when an older service revokes access.
CREATE TRIGGER IF NOT EXISTS revoke_template_publisher AFTER DELETE ON access_grants
BEGIN
    DELETE FROM template_publishers WHERE package = OLD.package AND staff = OLD.staff;
END;
CREATE TABLE IF NOT EXISTS audit_events (
    id INTEGER PRIMARY KEY,
    at INTEGER NOT NULL,
    actor TEXT NOT NULL,
    package TEXT NOT NULL,
    digest TEXT,
    decision TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS confirmations (
    token_hash TEXT PRIMARY KEY,
    staff TEXT NOT NULL,
    package TEXT NOT NULL REFERENCES installs (package),
    epoch INTEGER NOT NULL,
    action TEXT NOT NULL,
    request_hash TEXT NOT NULL,
    expires_at INTEGER NOT NULL
);
