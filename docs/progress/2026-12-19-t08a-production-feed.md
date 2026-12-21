# Production release feed and admission (T08a, wiring)

The production half of signed update selection: a feed bound to this build's
enrolment origin and this installation's protected credential, and a read-only
admission check that reuses the existing selection state. No new trust path and
no new state format.

- `HttpsReleaseFeed::for_this_installation` binds the origin compiled into the
  build (`enrolment::configured_origin`) and this installation's enrolled
  deployment from the protected credential store (`LocalCredentialStore`). It is
  the first production caller of `HttpsReleaseFeed::new`, which until now only
  tests used.
- `impl CredentialSource for LocalCredentialStore` is the production credential
  capability. It delegates to `load_enrolled` and fails closed wherever the
  protected store is absent (non-Windows, or no `protected-store` feature).
- `feed::check_for_update(feed, directory)` fetches the feed's current envelope
  and admits it with `release_state::select`, returning the `VerifiedRelease` or
  a `CheckError` naming whether the feed or the admission failed. It is
  read-only: selection reads the accepted-release record and never writes, and
  no image is pulled. This gives `release_state::select` its first production
  caller.

## Where the check runs

The Windows bootstrap runs its **Release** stage before **Enrolment**, so at
that point there is no enrolled credential and no deployment. A production feed
check therefore cannot run at Release; it belongs to a post-enrolment update
path, which does not exist yet. The capability is added here as library surface;
wiring it into an update command is deferred (see gaps).

## Verification (Linux, stable toolchain, `scripts/cargo-local.sh`, `--locked`)

- `fmt --all --check` and `git diff --check`: passed.
- `test -p linchpin-firm-setup --lib`: 227 passed (226 before; +1).
- `clippy -p linchpin-firm-setup --all-targets -- -D warnings`: passed for the
  default, `production` and `windows-pilot` feature sets.

Only synthetic fixtures and the deterministic test key are used. No production
key, secret, feed capture, origin or trust root was added or changed.

## Gaps and risks

- **No production caller.** `for_this_installation` and `check_for_update` are
  public library surface with no wired caller. Their success path needs a
  Windows build with the protected store and an enrolled deployment, so it can
  only be proven on staging hardware; the Linux test exercises the composition
  through the injected-verifier seam and the fail-closed store arm.
- `for_this_installation` cannot be proven on Linux: `configured_origin` may be
  `None` (no origin baked in) and the credential store always fails closed, so a
  Linux run returns `FeedError::InvalidOrigin`/`InvalidDeployment` truthfully.
- The check is not connected to the status window or the bootstrap; neither is
  the right home today (the window is contractually credential-free; the
  bootstrap checks release before it can enrol).
- Channel/installation binding is still absent, unchanged from the T08a
  selection record.
