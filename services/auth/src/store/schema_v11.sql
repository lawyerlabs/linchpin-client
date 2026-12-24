-- linchpin-auth-server schema, version 11: Draft member links (#83).
--
-- A separate table, not a product column on member_links: a column would
-- rewrite the Sign table's unique index and risk mixing the two products;
-- a separate table leaves every existing Sign link untouched and makes
-- product separation structural. Same shape and rules as member_links:
-- one-way, non-transitive, revocable, both members active, no implicit
-- administrator access. A Draft link satisfies only linchpin:draft:staff.

CREATE TABLE draft_links (
    id          TEXT    PRIMARY KEY NOT NULL,
    caller_id   TEXT    NOT NULL REFERENCES users(id),
    owner_id    TEXT    NOT NULL REFERENCES users(id),
    firm_id     TEXT    NOT NULL REFERENCES firm(id),
    created_by  TEXT    NOT NULL REFERENCES users(id),
    created_at  INTEGER NOT NULL,
    revoked_at  INTEGER,
    CHECK (caller_id != owner_id)
);

CREATE UNIQUE INDEX draft_links_live ON draft_links(caller_id, owner_id) WHERE revoked_at IS NULL;
CREATE INDEX draft_links_owner ON draft_links(owner_id) WHERE revoked_at IS NULL;
