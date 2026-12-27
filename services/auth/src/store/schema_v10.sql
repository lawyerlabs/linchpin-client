-- linchpin-auth-server identity schema, version 10: one-time sign-in links for
-- the first administrator (ADR 0012 amendment). Only the keyed tag of the raw
-- token is stored. At most one link is live; a new one revokes the earlier one.
CREATE TABLE bootstrap_links (
    id TEXT PRIMARY KEY NOT NULL,
    firm_id TEXT NOT NULL REFERENCES firm(id),
    user_id TEXT NOT NULL REFERENCES users(id),
    token_tag BLOB NOT NULL,
    expires_at INTEGER NOT NULL,
    consumed INTEGER NOT NULL DEFAULT 0 CHECK (consumed IN (0, 1)),
    revoked INTEGER NOT NULL DEFAULT 0 CHECK (revoked IN (0, 1)),
    created_at INTEGER NOT NULL
);
CREATE UNIQUE INDEX bootstrap_links_live ON bootstrap_links(firm_id) WHERE consumed = 0 AND revoked = 0;

-- A registration ceremony started from a link instead of a session names it, so
-- replacing or spending the link also ends the ceremony.
ALTER TABLE passkey_ceremonies ADD COLUMN bootstrap_link_id TEXT REFERENCES bootstrap_links(id);
