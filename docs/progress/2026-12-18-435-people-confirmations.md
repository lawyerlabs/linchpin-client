# #435 destructive People confirmations

Destructive People actions now render the verified member name/email, target and
old-to-new state before mutation. Forms use the existing `data-guard` review
affordance and destructive button treatment. Last-admin demotion and Sign-link
loss explain their consequences.

Confirmation POSTs require a random, in-memory, one-use token bound to the admin
session, action, member and target. Handlers re-read target ownership and state
before mutation; direct, replayed, mismatched and currently stale requests are
refused. Where an action has an old-to-new state, the POST must still observe that
exact transition. Share sender add distinguishes an absent sender from a disabled
sender, and a supplied token is spent before any state-dependent refusal. This is
not a cross-service state-version or ABA protocol: a target that changes away and
back can present the same transition again in a new confirmation. The token store
expires entries after five minutes and caps live entries at 1,024. Member
disable/re-enable, admin demotion, passkey removal, Auth device sign-out, Sign-link
revocation, Share sender add/enable/disable and Share device revocation are covered.

Post-rebase validation at `4c507a6e5` on target `682eeca52` passed strict workspace
Clippy, all workspace tests (including 171 web integration tests), both required
WASM checks, formatting and `git diff --check`.

Final review fixes at `8871199d8` passed:

- `cargo fmt --all --check` and `git diff --check`
- `scripts/cargo-local.sh clippy -p linchpin-web --all-targets --locked -- -D warnings`
- `scripts/cargo-local.sh test -p linchpin-web --locked` — 54 unit and 172
  integration tests passed, including all 33 focused People tests and the Sign-relay
  invitation and malformed-reply tests.
- `share_add_confirm_binds_absent_or_disabled_starting_state` failed red with 303
  instead of 403 before the transition binding and passed green afterward.
- The refused-token retry in `share_sender_confirm_rejects_stale_and_unknown_state`
  failed red with 303 instead of 403 before token spending moved ahead of the
  state-dependent return and passed green afterward.
- Independent correctness/security re-review explicitly approved both fixes and
  found no remaining finding in the scoped diff.

Final automated Chromium validation exercised direct Admin confirmation URLs,
last-admin refusal, member disable/cancel/keyboard-confirm/replay/re-enable and
second-admin demotion. It also checked the Share-add invalid-target refusal. All
seven captured pages had zero axe violations.

Automated Chromium and axe are not a human screen-reader session. No Windows-only
bootstrap compilation, physical-device check or native-window inspection was
performed. Firm-wide policy, promotion, link granting and recovery/enrolment-code
issuance remain outside this issue.
