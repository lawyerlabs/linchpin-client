# Administrator recovery and offboarding (ops 264)

The first administrator link closes after any sign-in; an administrator-issued
recovery grant still needs an emailed code. The host recovery command adds a
separate, high-severity audited link for exactly one active administrator. It
revokes that administrator's sessions and passkeys and cancels pending sign-in
and recovery state in the same transaction as issuance. A new passkey and
session commit with link consumption. The host has administrator authority;
the link is a bearer credential and the protected Auth state is its trust boundary.
See `deploy/compose/README.md` for use and offboarding boundaries.

Synthetic Auth tests cover recovery without email, a wrong token, link replacement
and replay, competing administrator state, old session revocation, audit failure
rollback and the existing disablement and admission checks. Share's sender
disablement and re-enablement checks cover the separate device boundary. A real
host, tailnet membership removal and resulting network denial remain unverified.
Schema version 13 is a one-way migration for older binaries; keep a verified
compatible backup before upgrade and follow the stack rollback procedure.
