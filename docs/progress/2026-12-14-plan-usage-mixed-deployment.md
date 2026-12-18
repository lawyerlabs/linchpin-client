# Mixed-deployment Plan & usage proof

The combined rehearsal at `022f35a2e` used the Sign integration and test
fixture at `160f5b42d`. This extends the
[local integration evidence](2026-12-14-plan-usage-local-integration.md) with
both native product clients in the same deployment.

- The real Share CLI and Rust Sign submission probe used independently
  provisioned stores on one commercial deployment UUID. The first five
  operations per product succeeded. Each sixth Free operation was refused.
  Share's usage left the full Sign allowance available. The refused Sign
  request made no provider dispatch.
- Admin used real Auth consent, delegation and an isolated credential store to
  activate the same synthetic LP1 receipt at each service. Both products
  recorded a sixth usage event while their Paid operations ran concurrently
  with Auth stopped. Each product reported six after restart. The Go and Rust
  service suites exercise the UTC boundary, expiry and qualified restores
  with controlled clocks and temporary state.
- A later ambiguous Sign dispatch did not increment accepted usage. The
  native probe recovered the uncertain state after restart and its resend
  attempt made no additional provider call.
- Authorized reads matched both product stores. Wrong-installation receipts,
  missing credentials, crossed audiences, regular staff and revoked sessions
  were refused. After Share service-credential revocation, Admin kept its
  verified Sign observation and reported Share unavailable.

The complete probe takes the local Auth, Share and Sign server binaries, the
Share viewer, Admin, the Share CLI, the Sign `native_submit_probe` example and
a `go test -c` binary from the Sign candidate's `services/signing` directory.
Run `python3 scripts/test-plan-usage.py --help` for the binary arguments. The
probe uses synthetic users and credentials, ephemeral TLS trust, temporary
storage, stub mail and the existing in-process synthetic provider. The Go
race suite also passed with the Rust Sign probe required, and vet passed.

The remaining landing dependencies are the Auth admission and Sign journal
owner branches, the Share management composition and the production onboarding
procedure for older installations. The Windows, macOS and human
screen-reader gates remain unrun.
