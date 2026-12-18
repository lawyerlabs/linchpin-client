# Plan and usage native and recovery acceptance

Local verification for #249 and #250 used `ad7153c41` plus the acceptance
changes in this branch. All accounts, receipts, storage and provider responses
were synthetic.

- The native Share UI connected to the real local service after five successful
  CLI publications. Its sixth reviewed upload reported the monthly allowance
  refusal, retained the note and exposed the retry action. The service's usage
  remained five. The native Linux screenshot and matching AT-SPI tree are
  `/tmp/linchpin-share-250-native.YRXI0S/sixth-refusal.png` and
  `/tmp/linchpin-share-250-native.YRXI0S/sixth-refusal.atspi.txt`.
- A transport proxy forwarded an accepted Sign submission and dropped the
  response. The native submission client checked the same intent and recovered
  acceptance. The synthetic provider saw one dispatch.
- The test-only Share server and Sign handler used the same file-driven clock.
  Both exhausted their independent Free limits, refused simultaneous sixth
  operations, advanced over UTC midnight on the first of the next month, and
  reported five remaining. Each then accepted one operation and reported one
  used; Admin's authorized reads matched both.
- The existing full rehearsal also passed Paid use during an Auth outage,
  restart, uncertain-send protection, role denial, revocation, invalid bindings,
  and preservation of existing content.

Additional local checks: the existing Share client retry test simulates a lost
commit response and now checks that the original commit and retry use one
allowance. The combined rehearsal's new Admin check withheld observations
during an Auth outage and recovered after Auth restarted. That run later failed
to restart Sign in its invalid-configuration scenario. A rerun using a rebuilt
Sign binary timed out at the synthetic Admin sign-in callback. A subsequent
full rehearsal with that rebuilt binary passed, including outage recovery and
invalid-configuration protection.

Run the regular rehearsal as documented in
[the merged acceptance record](2026-12-14-plan-usage-merged-acceptance.md).
For the controlled-clock pass, compile the Go signing test binary with
`go test -c` in `services/signing` and build the Share example with
`cargo build -p linchpin-share-server --example plan_clock_server`. Pass that
test binary as `--sign-fixtures` and the Share example as `--clock-share`,
along with the normal binary arguments including `--share-cli`,
`--sign-probe` and `--admin`. The clock test binaries are local synthetic
fixtures and do not change production service clocks.

Linux visual evidence and automated tree inspection are separate from human
screen-reader qualification. Windows and macOS builds and human screen-reader
checks were not run. The decision on counting a genuinely uncertain Sign send
later reconciled as accepted remains with #79.
