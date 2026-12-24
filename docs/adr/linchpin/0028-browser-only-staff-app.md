# ADR 0028: The browser application is the only staff app

**Status:** Accepted by the operator on 2026-12-24. The change to Auth (decision
3) needs operator review before its PR merges.

Amends [ADR 0009](0009-shared-native-ui-foundation.md),
[ADR 0012](0012-staff-sign-in-and-private-network.md) decision 2,
[ADR 0014](0014-staff-browser-access.md),
[ADR 0022](0022-local-meeting-capture.md) and
[ADR 0023](0023-single-admin-console.md) decision 7.

## Context

Staff use Linchpin in a browser over the firm's private network. The repository
also held three native apps: Sign, Share and Admin. No release and no firm image
contains them. The browser application does not depend on them.

They still had a cost. Every build and CI run compiled them. The Auth server
kept a second sign-in path for them, and the firm image contains the Auth
server.

## Decision

1. The browser application is the only staff app. Do not add another native app.
2. Delete `apps/sign`, `apps/share`, `apps/admin` and `crates/linchpin-workspace`,
   and the desktop half of `crates/auth-client`.
3. Delete the desktop sign-in from Auth: the `/native/*` paths, device approval
   and device credentials. End all existing desktop sign-ins. This is a separate
   security change.
4. The Firm Setup window stays until the setup that replaces it works.
   `crates/linchpin-theme` stays for it.
5. The command-line tools stay: `share-cli`, `convert-cli` and `capture-mcp`.
   They are not customer access paths. Share's enrolment codes and device
   credentials stay, because `share-cli` uses them.
6. Capture has no desktop panel.

## Consequences

- Native Admin goes before every capability has a page in the browser
  application. The missing ones are the AI activity, provider and model pages.
  In native Admin a normal start did not connect them to a service, so no
  working task is lost. They need their own work.
- Local signing preparation without a server is no longer possible.
- Older plans, designs and progress notes that describe native apps stay as
  history.
- The code stays in Git history. A future native app needs a new decision.
