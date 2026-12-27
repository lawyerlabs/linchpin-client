# Draft licence module (2026-12-23)

Added `ModuleId::Draft` (wire name `draft`, display name "Draft") as the last
module, following ADR 0019 decision 1 and ADR 0026 decision 3. Draft shares
the unmetered rules with `external_plugins` via `ModuleId::is_unmetered`:
no `monthly_limit` in an LM1 receipt and no Free/AllowanceUsed row. LP2 and
the legacy plan do not grant Draft, and a `draft` receipt does not activate
the plugins service, which still accepts only `external_plugins`.

No Draft activation screen was added and no receipts are issued by this
change. Issuance and the Draft service are separate, separately approved
work.
