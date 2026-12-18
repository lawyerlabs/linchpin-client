-- Preserve checkpoint databases while representing emergency override severity.
ALTER TABLE audit_events ADD COLUMN severity TEXT NOT NULL DEFAULT 'info'
    CHECK (severity IN ('info', 'high'));
UPDATE audit_events SET severity = 'high' WHERE event = 'public_bind_override';
