-- Internal synthetic verification identities. No client can create a row through the public API.
CREATE TABLE verification_runs (
    share_id TEXT PRIMARY KEY,
    sender_id TEXT NOT NULL UNIQUE,
    device_id TEXT NOT NULL UNIQUE,
    created_at INTEGER NOT NULL
);
