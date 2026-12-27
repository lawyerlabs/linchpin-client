# Auth #186 — native staff identity

Completed locally on 2026-12-14 after the apps-dev integration at `ffd8e739f`.
Initial backend, native client, Sign panel and proof host/harness were authored
through the operator-authorized `omnirouter/combo-opus#low` route in OpenCode.
Parent review fixed verified findings and added their regressions. Independent
spec and standards re-reviews found no remaining actionable defects; a further
standards review covered the final keyboard/test/documentation changes.

The service implements system-browser approval, exact loopback/state/S256 PKCE
code exchange, device credential families, 600-second access tokens, rolling
30-day refresh capped at 90 days, a 30-second retry only for an unused successor,
and device revocation. Bearers are hashed; retry material uses AES-GCM/HKDF.
Browser mutations retain exact Origin and session CSRF protection. Disablement
revokes devices and pending codes transactionally. Device-labelled notices use
the existing sendmail queue. Retained rows preserve the SQLite journal model.

The native client verifies HTTPS and uses the system browser, literal-loopback
callbacks, memory-only access/proof material and OS-protected refresh storage.
Linux Secret Service is the qualified implementation; unsupported platforms and
unavailable storage fail visibly. A non-secret OS lock serializes credential
rotation. Sign performs network/storage work off its event loop, announces
changes, shows cached identity as **Last verified as**, and provides a fresh
check. Send remains unavailable. The client stays outside Sign WASM.

Parent fixes covered family expiry within retry grace; disabled-account error
precedence after proof; canonical continuation/restart links; unrelated callback
rejection without consuming the flow; cancellation and timeout listener closure;
staged exchange/cleanup errors; replacement/save failure compensation; scalar
credential validation; vetted constant-time comparison; cancellable lock waits
and remaining-budget exchange timeouts; first-sign-in reachability; callback
feedback; collapsed-pane polling; and bounded proof-host stdin reads.

Verification of the final source:

- `cargo test --workspace --locked`: 410 tests passed, none failed or ignored.
  Auth contributed 142 integration and 3 unit tests, the client 8 integration
  and 4 unit tests, and Sign 75 integration and 8 unit tests.
- Workspace Clippy with `--all-targets --locked -- -D warnings`, workspace
  formatting, and `git diff --check` passed.
- Locked wasm32 checks passed for `linchpin-share-workflow` and `linchpin-sign --lib`.
- [Native Linux rehearsal](auth-186-native.json): 52 checks passed, including
  actual browser email sign-in, loopback/PKCE exchange, protected keyring
  persistence across an owned daemon restart and fresh client, refresh rotation,
  remote device revocation, account disablement, sign-out, stray callbacks,
  first-sign-in outage, cancellation and the real 300-second timeout.
- [Browser regressions](auth-186-browser-regressions.json): 69 membership/email
  and 62 virtual-authenticator passkey/recovery/RP-change checks passed against
  the #186 service. A first passkey rerun timed out during fixture restart; the
  complete rerun passed without product-code changes.
- All 12 native capture pairs had their finalized AccessKit trees inspected;
  representative screenshots were visually reviewed. Control names, enabled
  states, real focus and live statuses were present; Send stayed disabled.
  The account-panel regression exercises Tab/Enter activation and its live
  announcement. Native rehearsal actions use production APIs through stdin.

The initial native run reached its final capture but failed during portal
cleanup/report serialization; it was not counted as passing. Cleanup/reporting
was repaired before the successful 52-check run. The final keyboard regression
was adjusted to observe the live announcement on its actual frame, preserving
its assertion. The final Clippy regression now rejects unexpected client
initialization failures instead of asserting a compile-time constant.

Gate B evidence: the native rehearsal proves a supported client obtains and
revokes device identity; native store/router/client regressions cover URI,
state, verifier, replay, expiry, concurrent exchange and revocation races;
protected keyring restart/sign-out checks prove persistence and deletion;
rehearsal and UI checks distinguish network outage, disabled account, remote
revocation, invalid callback, timeout and cancellation.

The locked Linux native-client graph contains 150 normal/build packages with
permitted licence expressions, recorded in `docs/dependencies/auth-native.json`.
No external package version changed for #186; the lockfile adds workspace and
dependency edges and normalizes ordering from the preceding merge. Notices and
attribution were retained. No GPL/LGPL/AGPL source was read or imported.

Qualification is limited to Linux under owned Xvfb, an isolated GNOME keyring,
synthetic TLS and fake mail. The native client verified its owned CA; only the
browser used a certificate-error bypass. Captures are ephemeral; their hashes
are archived with the report. Hardware passkeys, a real desktop/screen reader,
operator TLS, live mail, deployment, Windows/macOS and Sign/Share product
authorization remain unqualified. This issue's local commit does not authorize
pushing #186 or deploying it. The usage guide was removed with the desktop sign-in (ADR 0028).
