-- share-v1 service schema, version 4: the deployment's plan (plan-usage-proposed.md).
-- Exactly one row, written only by explicit provisioning, never by a migration.
-- `receipt` is a signed LP1 artifact bound to `deployment_id`; it is publicly
-- verifiable and not a secret. `revision` is the highest accepted receipt
-- revision. `clock_high_water` records the latest accepted observation.
CREATE TABLE plan (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    deployment_id TEXT NOT NULL,
    receipt TEXT CHECK (length(CAST(receipt AS BLOB)) <= 4096),
    revision INTEGER NOT NULL CHECK (revision >= 0),
    clock_high_water INTEGER NOT NULL CHECK (clock_high_water > 0),
    CHECK ((receipt IS NULL AND revision = 0) OR (receipt IS NOT NULL AND revision > 0))
);
