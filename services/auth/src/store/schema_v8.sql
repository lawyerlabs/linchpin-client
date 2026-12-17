-- linchpin-auth-server schema, version 8: member-to-member auth links (#278).
--
-- An administrator grants a named caller (the linked user) permission to act
-- for a named owner on the sign:staff audience. One row per link; a revoked
-- link leaves the row with a non-null revoked_at and is never re-used.
-- Re-granting inserts a new row; the unique index covers only live links
-- (WHERE revoked_at IS NULL via a partial index).
--
-- Self-links are refused by the CHECK constraint. caller_id and owner_id are
-- opaque internal user IDs, not emails. created_by is the administrator's
-- internal user ID.

CREATE TABLE member_links (
    id          TEXT    PRIMARY KEY NOT NULL,
    caller_id   TEXT    NOT NULL REFERENCES users(id),
    owner_id    TEXT    NOT NULL REFERENCES users(id),
    firm_id     TEXT    NOT NULL REFERENCES firm(id),
    created_by  TEXT    NOT NULL REFERENCES users(id),
    created_at  INTEGER NOT NULL,
    revoked_at  INTEGER,
    CHECK (caller_id != owner_id)
);

-- Only one live link per (caller, owner) pair. A revoked link does not block
-- a fresh grant; revoked_at IS NOT NULL rows are excluded.
CREATE UNIQUE INDEX member_links_live ON member_links(caller_id, owner_id) WHERE revoked_at IS NULL;

-- Lookup by owner at admission time.
CREATE INDEX member_links_owner ON member_links(owner_id) WHERE revoked_at IS NULL;

-- Link audit rows name three parties: actor_id is the acting administrator (or
-- the caller, for a linked decision), subject_id is the owner, and related_id
-- is the caller of a grant/revoke, or the granting administrator for a used
-- link. link_id is the member_links row that was used (member_link_used only).
ALTER TABLE audit_events ADD COLUMN related_id TEXT;
