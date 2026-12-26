# Release schema 4 has no payloads

Part of lawyerlabs/linchpin-ops#122.

- Schema 4 needs a signed channel and refuses each payload. Schema 3 keeps its three payloads.
- The payloads were the Windows setup files. Linchpin has no Windows program (ADR 0015).
- No schema 4 release was distributed, so the schema number stays 4.
- The synthetic schema 4 fixture has a new signature. The licensing authority must use this fixture.
