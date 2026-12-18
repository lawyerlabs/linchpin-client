-- Schema version 8 as released by 9c2f61e7f, before audit link attribution.
ALTER TABLE audit_events ADD COLUMN related_id TEXT;
