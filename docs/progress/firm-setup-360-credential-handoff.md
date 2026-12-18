# Firm credential handoff — implementation and partial qualification

Setup now reads the exact promoted enrolment credential through the protected Windows store and sends its canonical base64url representation to the existing fixture importer over stdin. Web strictly loads `licence.credential_file`; runtime callers no longer create or replace an absent credential. The generated Web configuration binds the same licensing origin and deployment ID to the imported credential and configures separate fresh-only Sign and Share `plan.admission` credentials.

The importer atomically publishes an owner-only (`0600`, UID/GID `10001`) credential, accepts an identical retry, and rejects malformed, noncanonical, different, unsafe or configuration-mismatched state. Saved partial Setup state fails closed instead of regenerating credentials. Product origins satisfy Web's existing HTTPS `Server::parse` contract.

Local evidence:

- 140 default and 140 `protected-store` firm-setup tests passed before the final fixture-only origin fix; final combined firm-setup/Web Clippy with warnings denied and formatting/diff checks passed.
- Web's 54 unit, 3 binary and 174 integration tests passed after the fix; the complete synthetic Docker credential-handoff suite also passed.
- The Docker suite exercised a real `docker create --interactive` followed by `docker start --attach --interactive`, identical and newline retries, different/malformed/noncanonical credential rejection, private ownership/mode, configuration binding and marker-free output.
- Independent security review initially rejected HTTP product origins that Web could not start with. The origins and parser regression were fixed and the re-review approved.

This is not Windows or production qualification. MSVC compilation, Windows process/stdin behavior, protected-store access by a second account, live Auth admission creation, service restart, staging authority correlation, and owner/staff/recipient journeys remain unverified. The Auth dependency's complete serial suite passed (236 integration tests plus unit tests), but a filtered parallel run produced one `fresh_init` isolation failure that passed alone and in the serial full run; its cause is unresolved and no Auth source was changed here.
