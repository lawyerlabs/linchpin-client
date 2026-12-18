-- share-v1 service schema, version 6: the Auth device behind a staff publish (issue #284). One
-- Auth device maps to one Share device, globally: a device ID under another sender is refused.
ALTER TABLE devices ADD COLUMN auth_device_id TEXT;
CREATE UNIQUE INDEX devices_auth_device ON devices(auth_device_id) WHERE auth_device_id IS NOT NULL;
