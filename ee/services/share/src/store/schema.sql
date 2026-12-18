-- share-v1 service schema, version 1 (spec §6.7). Times are Unix seconds.
CREATE TABLE senders (
    id TEXT PRIMARY KEY,
    display_name TEXT NOT NULL,
    email TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    disabled_at INTEGER
);
CREATE TABLE enrol_codes (
    code_hash BLOB PRIMARY KEY,
    sender_id TEXT NOT NULL REFERENCES senders(id),
    expires_at INTEGER NOT NULL,
    used_at INTEGER
);
CREATE TABLE devices (
    id TEXT PRIMARY KEY,
    sender_id TEXT NOT NULL REFERENCES senders(id),
    name TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    revoked_at INTEGER,
    revoke_reason TEXT
);
CREATE TABLE tokens (
    hash BLOB PRIMARY KEY,
    device_id TEXT NOT NULL REFERENCES devices(id),
    kind TEXT NOT NULL CHECK (kind IN ('access', 'refresh')),
    family_id TEXT NOT NULL,
    family_expires_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    used_at INTEGER,
    successor_sha256 BLOB,
    successor_sealed BLOB
);
CREATE INDEX tokens_device ON tokens(device_id);
CREATE INDEX tokens_sealed ON tokens(used_at) WHERE successor_sealed IS NOT NULL;
CREATE TABLE shares (
    id TEXT PRIMARY KEY,
    sender_id TEXT NOT NULL REFERENCES senders(id),
    device_id TEXT NOT NULL REFERENCES devices(id),
    idempotency_key TEXT NOT NULL,
    request_hash BLOB NOT NULL,
    header_json TEXT NOT NULL,
    link_hash BLOB NOT NULL,
    open_hash BLOB NOT NULL,
    read_once INTEGER NOT NULL,
    has_password INTEGER NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('uploading', 'ready', 'claimed', 'consumed', 'locked', 'expired')),
    created_at INTEGER NOT NULL,
    expires_in_secs INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    claim_expires_at INTEGER,
    wrong_attempts INTEGER NOT NULL DEFAULT 0,
    total_size INTEGER NOT NULL
);
CREATE INDEX shares_sender ON shares(sender_id);
CREATE INDEX shares_device_state ON shares(device_id, state);
CREATE TABLE share_objects (
    share_id TEXT NOT NULL,
    idx INTEGER NOT NULL,
    declared_size INTEGER NOT NULL,
    received_size INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (share_id, idx)
);
CREATE TABLE share_parts (
    share_id TEXT NOT NULL,
    idx INTEGER NOT NULL,
    part INTEGER NOT NULL,
    size INTEGER NOT NULL,
    PRIMARY KEY (share_id, idx, part)
);
CREATE TABLE tombstones (
    share_id TEXT PRIMARY KEY,
    purged_at INTEGER NOT NULL
);
CREATE TABLE events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at INTEGER NOT NULL,
    kind TEXT NOT NULL,
    sender_id TEXT,
    device_id TEXT,
    share_id TEXT,
    client_ip TEXT,
    detail_json TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX events_at ON events(at);
CREATE INDEX events_share ON events(share_id, kind);
