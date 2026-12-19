# Per-module entitlements — ADR 0019 proposed

ADR 0019 proposes per-module entitlements for `ee/` modules (Sign, Share, redaction, batch conversion, firm MCP gateway) through a new `LP3` receipt that lists modules with their own expiry and optional monthly limit. It amends ADR 0016 decisions 1, 4 and 8 and leaves the rest unchanged; `LP2` stays valid for Sign and Share.

Rollout ships clients that tolerate an optional `modules` field first, because `PlanSnapshot` rejects unknown fields; the service sends it only after. Limits stay server-side in `ee/` services, and clients show truthful plan states.

Nothing is implemented. The ADR needs owner approval because it changes the external licensing service and shipped clients. Open: whether Share's counter generalises, firm-mode Sign, the supported-minimum-client gate, redaction counting across restore, and module terms and names.
