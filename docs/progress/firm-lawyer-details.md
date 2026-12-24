# Firm address and lawyer roster

Added to the existing Firm details page (`GET /app/admin/firm`): firm address
and a lawyer roster (name, LSO number, telephone, email) stored in the
encrypted `FirmSettingsStore` record with `#[serde(default)]` fields and an
append-only actor/time history. Validation uses the shared
`linchpin-draft-contract` proceeding fields; review-and-confirm with one-use
session-bound tokens, stale-edit 409s, and unavailable (not empty) handling
for a missing or corrupt store. Routes: `POST /app/admin/firm/address[/confirm]`,
`/app/admin/firm/lawyer/add[/confirm]`, `.../lawyer/edit[/confirm]`,
`.../lawyer/remove[/confirm]`.

An older Linchpin version can read a file written by this version, but its
first save deletes the address, lawyers, and details history (the new fields
are unknown to it and dropped on rewrite). Firm settings exist only when Sign
is configured; a store without Sign is separate later work.
