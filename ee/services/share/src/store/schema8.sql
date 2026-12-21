-- share-v1 service schema, version 8: per-module LM1 grants (ADR 0019).
-- One row per (deployment, module). The legacy `plan` row is untouched: LP2
-- grants keep their existing semantics, and a module grant only adds
-- coverage for its own module. `receipt` is a signed LM1 artifact bound to
-- `deployment_id`; it is publicly verifiable and not a secret. `digest` is
-- the SHA-256 of the receipt bytes, so a tampered row is detectable on
-- re-verification. `clock_high_water` records the latest accepted
-- observation of this grant, so moving time backward cannot restore
-- expired coverage for the module.
CREATE TABLE module_grants (
    deployment_id TEXT NOT NULL,
    module TEXT NOT NULL,
    receipt TEXT NOT NULL CHECK (length(CAST(receipt AS BLOB)) <= 4096),
    revision INTEGER NOT NULL CHECK (revision > 0),
    expires_at INTEGER NOT NULL CHECK (expires_at > 0),
    monthly_limit INTEGER CHECK (monthly_limit IS NULL OR monthly_limit > 0),
    digest BLOB NOT NULL CHECK (length(digest) = 32),
    clock_high_water INTEGER NOT NULL CHECK (clock_high_water > 0),
    PRIMARY KEY (deployment_id, module)
);
