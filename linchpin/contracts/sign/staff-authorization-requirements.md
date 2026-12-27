# Sign requirements for shared staff authorization

> **Historical (2026-12-26).** This record refers to native apps, which are removed ([ADR 0028](../../../docs/adr/linchpin/0028-browser-only-staff-app.md)). Staff use Linchpin in a browser.

Status: consumer requirements, 2026-12-14; no production verification protocol is
implemented or selected here. The owner kept Auth #180–186 with its current
owner and asked Sign to prepare for integration. This records Sign's needs for
that interface without adding a second identity system or changing Auth's work.
Accepted ADR 0012 governs; the browser pilot alone does not qualify native Send.

## Boundary and ownership

Auth owns credential validation, active firm membership, device/session state,
expiry and revocation. Its later versioned internal verification interface must
return a verified active principal and credential/device identifier. Sign owns
product permission and resource authorization. Sign never reads Auth's SQLite
store or implements its own email-code, passkey, refresh or revocation logic.

Before adoption, Auth must qualify Gate A and Gate B and publish the exact
verification transport, audience, response validation and revocation contract.
Do not guess endpoint names or token formats, add a production bearer setting,
or treat a private-network header as that contract. Product permission is not
granted merely by successful sign-in or private-network access.

The current loopback-only `DevelopmentService` and `SIGNING_CALLER_TOKEN` remain
synthetic development tools. Their credential hash identifies a development
caller, not a staff member. Real-user Send remains unavailable until adoption is
implemented and verified. Keep development and real-user configurations distinct;
no fallback to the shared credential when staff authorization fails.

## Operation matrix

Every sensitive request, including recovery and direct-reference opens, must
verify the active caller and then check Sign permission and resource access.
Authorization failure or unavailability causes no provider or repository effects.

| Operation | Sign-owned authorization and invariants |
| --- | --- |
| Local preparation, preview, save, reopen and review | Remain local; never upload a draft merely for sign-in or to populate Requests. |
| Initial confirmed submission | Derive firm and sender from the verified principal. Require Sign send permission and an approved destination accessible to that sender. Bind immutable PDF/package/destination and request ID before provider effects. Never trust body-supplied sender/firm IDs. |
| Recover an existing submission by GET | Require the same stable firm/sender that owns the record, plus current Sign access. Credential rotation is not a new sender. Check existence only inside the authorized namespace; no foreign-reference existence leak. GET never redispatches. |
| Repeat a submission request | Preserve confirmed-result/unknown protections; neither a fresh credential nor a new app instance permits blind redispatch. Reject caller/body binding changes. |
| List Requests and open a direct reference | Filter by verified firm and sender in the service. Apply the same rule to direct opens, status, artifact metadata and links; hiding another request in the UI is insufficient. |
| Legacy draft/create/package/send routes | Apply the same current-principal checks and native/legacy uncertainty and allowance rules, or refuse the route in real-user mode. No development or legacy bypass. |
| Recipient invitation/completion | Staff authorization does not replace the provider-issued recipient credential. Public recipient routes stay separate from internal staff/Auth/Admin/API routes. Never infer email delivery or package completion from acceptance. |
| Signed PDF and audit filing/retrieval | Require sender ownership and authorized repository destination/access. Verify both artifacts and preserve partial-transfer recovery. Do not expose a shared provider bearer URL as a way around repository permission. |
| Administrative reconciliation or configuration | Requires explicit administrative authorization under its owned contract. Ordinary send permission never authorizes clearing unknowns, changing recorded acceptance or selecting another sender. |

Provider/team credentials remain server-side. No caller may choose an arbitrary
provider/team or use an identity header to change the deployment binding.

## Durable state and compatibility

The production record must bind a stable verified firm/sender to the request,
not a raw credential or its rotating hash. Preserve exact snapshot/PDF/reference
correlation, recorded acceptance and unknown-outcome protection. Device/account
revocation removes access; it does not erase history or reset the deployment's
accepted-send allowance. The UTC confirmation month and shared five-acceptance
policy remain independent of user, token or sign-in method.

Current development records cannot establish staff ownership. Adoption needs a
reviewed versioned migration/refusal path that preserves all accepted accounting
and uncertain markers without silently assigning those records to the first
person who signs in. Unknown/future/corrupt records still fail closed. Do not
implement destructive conversion or clear state to make production mode start.
The exact compatibility disposition belongs in the adoption change, with owner
approval for any irreversible decision.

An authorization failure after an attempt may not undo its effects. Preserve the
recorded request and require authorized recovery; never report a confirmed
pre-dispatch rejection for an ambiguous post-dispatch failure. Recheck current
permission at the operation boundary according to Auth's accepted revocation
contract; cached identity alone must not grant indefinite access.

## Required adoption proof

- Actual native system-browser sign-in with state/PKCE, one-use loopback return,
  supported OS credential storage and credential revocation, qualified by #186.
- Two senders in one firm and one sender in another firm: list, direct open,
  status, recovery and artifact-link denial, with zero denied provider/repository
  effects. Verify sender attribution is server-derived.
- Disabled member, revoked device, expired/invalid credential, wrong audience,
  malformed verification reply and Auth outage all fail closed; arbitrary network
  identity headers grant nothing. Distinguish service unavailable, sign-in refused
  and proven disabled account in the native UI as ADR 0012 requires.
- Credential rotation/restart can recover the same authorized request without
  upload/distribution/counting again. A different sender cannot recover it.
- Native and legacy paths retain Unknown, strict correlation and the shared
  allowance under concurrency, account changes and month rollover.
- Migration/refusal preserves historical acceptance and uncertainty; no implicit
  development-caller-to-staff grant. Production startup never falls back to the
  development credential.
- Inspect native screenshot/accessibility pairs for the actual sign-in and denied,
  unavailable and recovery states. Synthetic authentication stubs alone do not
  qualify the shared Auth or native desktop gates.

These requirements prepare #119/#121 adoption. They do not satisfy #180–186,
#107/#126 provider qualification, #122 custody, #203 operations or #123/#8 release
acceptance, and do not authorize using live credentials or publishing the branch.
