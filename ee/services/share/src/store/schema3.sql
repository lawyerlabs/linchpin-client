-- share-v1 service schema, version 3: the Share installation, sender Auth links and code
-- invalidation (share-admin-proposed §Identity and binding, §Enrolment codes).
CREATE TABLE installation (
    id TEXT PRIMARY KEY,
    auth_installation_id TEXT NOT NULL,
    firm_key TEXT NOT NULL
);
ALTER TABLE senders ADD COLUMN auth_installation_id TEXT;
ALTER TABLE senders ADD COLUMN auth_user_id TEXT;
CREATE UNIQUE INDEX senders_auth_link ON senders(auth_installation_id, auth_user_id)
    WHERE auth_installation_id IS NOT NULL AND auth_user_id IS NOT NULL;
ALTER TABLE enrol_codes ADD COLUMN invalidated_at INTEGER;
-- v2 let a sender hold several pending codes. Keep only the newest per sender, so the index below
-- can build; retire the rest at migration time.
UPDATE enrol_codes SET invalidated_at = CAST(strftime('%s', 'now') AS INTEGER)
    WHERE used_at IS NULL AND invalidated_at IS NULL
      AND rowid NOT IN (SELECT MAX(rowid) FROM enrol_codes WHERE used_at IS NULL GROUP BY sender_id);
CREATE UNIQUE INDEX enrol_codes_pending ON enrol_codes(sender_id)
    WHERE used_at IS NULL AND invalidated_at IS NULL;
