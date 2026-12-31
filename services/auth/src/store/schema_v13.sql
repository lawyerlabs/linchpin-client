-- Distinguish host recovery from first sign-in without reopening bootstrap.
ALTER TABLE bootstrap_links ADD COLUMN host_recovery INTEGER NOT NULL DEFAULT 0 CHECK (host_recovery IN (0, 1));
