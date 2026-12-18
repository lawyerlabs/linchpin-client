# Plan & usage acceptance on the merged branch

Verified `linchpin-apps-dev` at `e7f0d469fd2560978dc4224ffe162e1bcf427a2c`.
The source tree matches the head of #266 and includes #261, #262 and #264.
The Linux rehearsal used newly built Auth, Sign, Share, Admin and Share CLI
binaries and the Sign submission probe from that checkout. It used the existing
viewer assets, the schema-2 Share binary for migration, synthetic identities and
receipts, temporary stores, stub mail and a synthetic signing provider.

| Issue | Evidence on the merged revision |
| --- | --- |
| #246 | The [Plan & usage contract](../../linchpin/contracts/firm-apps/workflows/plan-usage-proposed.md) records the approved seven-day receipt, offline and downgrade policy, installation recovery, and separate permission decisions. |
| #247 | The rehearsal exercised authorized activation, wrong-installation rejection, active Paid operations during an Auth outage, restart persistence, and invalid configuration refusing new operations while existing reads stayed available. |
| #248 | The Share CLI published five Free shares and reported a sixth refusal independently of Sign. The migration rehearsal preserved existing access, counted the first use of an unused installation, required reconciliation for historical usage and refused an incompatible schema rollback. |
| #249 | Admin used shared Auth consent and an isolated Linux credential store for headless reads and activation. With one product unavailable, it retained the other product's verified observation. The Sign submission client and Share CLI showed the authoritative refusal. |
| #250 | The same local deployment exercised both independent allowances, Paid use and accounting across restart, role denial, audience rejection, revocation and the durable uncertain-send block. |

Formatting, the six-package Rust suite, the Go race suite and the full
rehearsal passed. The service tests exercise receipt expiry, UTC rollover,
concurrent admission, restart, and usage preservation across qualified restore.

```sh
cargo fmt --all --check
cargo test --locked -p linchpin-sign -p linchpin-admin -p linchpin-workspace \
  -p linchpin-auth-client -p linchpin-auth-server -p linchpin-share-server
(cd services/signing && go test -race ./...)
python3 scripts/test-plan-usage.py --help
```

Run the rehearsal with all binary arguments, including Admin, Share CLI,
the legacy Share server, the Sign submission probe and the Go test binary.
The rehearsal passed after using a short private temporary path for the
isolated D-Bus socket.

Prior [Linux screenshots and accessibility-tree evidence](2026-12-14-plan-usage-local-integration.md)
apply to the earlier integration revision. Fresh visual and accessibility-tree
capture for the polished shell, Windows/macOS builds, human screen-reader
qualification and the Docker deployment rehearsal were unrun for this check.
Later reconciliation accounting remains with Sign #79. An uncertain Sign
send stays uncounted and blocked against redispatch.
