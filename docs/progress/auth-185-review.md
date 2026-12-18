# Auth #185 — passkeys and strict recovery completed locally

Implements the #185 private browser passkey and strict-recovery slice. This
fragment records local synthetic qualification; it does not authorize rollout.
The initial implementation writers used `opencode/deepseek-v4.1-flash-free`; the parent
reviewed the code and made the fixes below. The initial store writer reached its
tool-step limit, so UI and tests were assigned bounded tasks in fresh sessions
on the same free model. The provider subsequently returned `provider.free-limit`
(HTTP 429). The operator subsequently authorized `omnirouter/combo-opus` in
OpenCode for the remaining implementation and acceptance harness.

The store implements authenticated registration, discoverable passkey sign-in,
self/administrator removal, strict new-device policy and single-use administrator
recovery. Email and passkey authentication share atomic session/notice/audit
creation. Registered-key removal retains the ever-registered marker. Disablement
retains registered passkeys, cancels pending registration and unbound sign-in
ceremonies, and revokes recovery grants for the target or issued by a disabled
administrator. Re-enablement restores no old authentication state.

Parent review fixed ceremony origin/current-RP binding, discoverable user-handle
ownership, live-only credential lookup, required resident-key options, and
second-administrator recovery readiness (a current session and an eligible method
for the current RP). Recovery-grant issuance invalidates older pending email
transactions, enforcing grant-before-fresh-login ordering without requiring a
clock tick. Passkey sign-in starts share the established 10/hour socket-peer and
160/hour subnet budgets, without using forwarding headers. The browser refactor
also needed restoration of ordinary-form navigation and correction of hostname
versus RP-domain wording. Audit failure tests use triggers rather than dropping
foreign-key-referenced tables. A further review regression reproduced the admin
role parser accepting arbitrary present values; it now accepts absent/0 as staff,
1 as administrator, and rejects malformed or duplicate role values.
Independent spec review found failed passkey finishes cleared the page's
pre-auth cookie while offering retry. The parent reproduced it with a failing
HTTP regression and now clears that cookie only on success, retaining retry and
email fallback after failure. The regression passes and narrow independent
re-review found the fix sound. Standards review found no blocking defect.

## Dependency qualification

The private `linchpin-auth-server` uses unmodified, pinned `webauthn-rs =0.6.3`
with defaults disabled and only `danger-allow-state-serialisation` and
`conditional-ui` enabled. Serialized ceremony state stays in SQLite, expires in
five minutes and is consumed once; it is never sent to the browser. The latter
feature supplies discoverable authentication APIs; the UI uses explicit buttons,
not conditional autofill. `webauthn-rs-proto =0.6.3` is a direct dependency for
its resident-key option type; it was already in the same resolved graph. No
attestation trust-chain feature or user-presence-only mode is enabled.

`cargo metadata --locked --offline --format-version 1 --filter-platform
x86_64-unknown-linux-gnu`, traversing normal/build dependencies from Auth,
qualified 237 runtime/build packages. Their exact versions and declared licence
expressions are recorded in `auth-185-licenses.json`. Expressions use permitted
MIT, Apache-2.0 (including LLVM exception), Unicode-3.0, BSD-2-Clause,
BSD-3-Clause, Zlib, Unlicense and unmodified MPL-2.0 terms; legacy MIT/Apache-2.0
means alternative licensing. No GPL/LGPL/AGPL source was read or imported.
The five MPL packages and source availability are recorded in ATTRIBUTION/NOTICE.
This qualification covers the recorded Linux graph, not other targets or future
versions; distribution packaging and its retained licence files remain a release
gate, not a claim made by this local pilot.

AES 0.9.4 is required by crypto-glue 0.2.3, and the new crypto-bigint dependency
requires ctutils >=0.4.8 (resolved 0.4.9). Unrelated changes to existing Windows
dependency edges and tempfile's randomness backend were reverted; locked offline
metadata validation passed. Share workflow/service compatibility tests passed
89 tests after these required cryptographic dependency updates.

## Verification and review

The final Auth tree passed 123 integration tests and 3 unit tests, scoped
clippy with warnings denied, formatting, JavaScript syntax and diff checks.
Existing email and administrator browser regressions also passed 35 and 69
checks against the new UI/service, respectively. Parent review added a secret-free
`configuration_loaded` audit before listening, with a fail-closed regression,
so an RP/origin configuration restart is auditable without logging its values.

The dedicated Chrome virtual-authenticator proof passed 62 checks with real
`navigator.credentials` registration/assertions and the actual server script.
Three fresh fixture stores exercised registration and sign-in, strict email-only
refusal and single-use administrator recovery, removal of the last key with the
persistent marker retained, disabled/re-enabled membership with a retained key
and a revoked old session, and same-origin RP change with old-RP rejection,
recovery, re-registration and new-RP sign-in. The old-RP negative uses a real
signature over the new server challenge with the previous RP; positive flows
have no substitute credential implementation. All submitted controls were
reached with Tab and activated with Enter. Thirteen screenshots have paired
accessibility snapshots. No page errors or unexpected console errors occurred;
expected HTTP rejection diagnostics were checked. Actual issuance limits stayed
enabled: combined starts per fixture were 6, 4 and 6, with at most three email
starts per address. No private keys were exported; proof inputs were removed
before screenshots and fixture databases/mail were deleted on owned cleanup.

The harness was written by the operator-authorized Combo Opus low-thinking
route in OpenCode. Parent review replaced its generic marker inference with
explicit durable-marker and retained-key assertions, tightened rejection and
shared-budget assertions, prevented code capture and repaired startup cleanup.
Independent standards/spec reviews found no remaining blocking application
finding after the retry repair; the harness received a separate read-only
coverage review. A sanitized result is recorded in `auth-185-browser.json`;
local screenshots/accessibility evidence remains ephemeral under
`/tmp/linchpin-auth-185-browser-proof`.

Qualification limits: throwaway self-signed HTTPS with browser certificate-error
bypass, virtual authenticator rather than hardware/platform passkeys, synthetic
identities and fake sendmail. No operator certificate trust, live mail,
screen-reader usability, penetration test or production readiness is claimed.
The existing English-only translation SHOULD departure and unavailable xtask
checks remain documented. No push, merge or deployment occurred. Desktop #186
and Sign/Share adoption are separate work.

The small server-served JavaScript remains the explicit ADR 0012 exception to
the Rust-only app guideline; no frontend framework or native webview was added.
