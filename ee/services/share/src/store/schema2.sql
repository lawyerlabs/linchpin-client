-- share-v1 service schema, version 2: recipient claims (spec §6.5) and firm settings (spec §6.10).
CREATE TABLE claims (
    token_hash BLOB PRIMARY KEY,
    id TEXT NOT NULL,
    share_id TEXT NOT NULL,
    expires_at INTEGER NOT NULL,
    completed_at INTEGER
);
CREATE INDEX claims_share ON claims(share_id, expires_at);
CREATE TABLE settings (
    key TEXT PRIMARY KEY,
    value INTEGER NOT NULL
);
