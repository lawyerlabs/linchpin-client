# Manual Windows and macOS gates

The owner approved manual native checks rather than hosted jobs on every PR.
Repurposed the existing `printing.yml` workflow path as a manual-only matrix over
Windows and macOS. Its product choice selects Sign, Share's portable core, or
both. It runs formatting, clippy, tests and an executable/library build. Share's
Linux service and the Go adapter stay in their separate Linux gates.

The workflow pins the locally verified Rust 1.100.1 compiler and reuses compiled
dependencies through the official `actions/cache` v5 action at immutable revision
`caa296126883cff596d87d8935842f9db880ef25`. Its MIT licence is on the Craft licence
allowlist. Cache keys separate OS, architecture, compiler, product and lockfile;
same-lockfile restore keys support reuse across source commits.

The existing workflow is already registered and active on default `dev`, so after
separately authorized branch publication it can be dispatched against
`linchpin-apps-dev`. This preparation does not change default `dev`, publish the
branch or start hosted jobs. It proves neither platform qualification nor native
screen-reader, installer, signing or packaging behavior. Run native gates before
release candidates and after relevant platform-specific changes. Add packaging
qualification when product packaging exists; do not replace it with a placeholder.

Direct Cargo execution intentionally follows this extraction's earlier departure
from the shared WordCraft gate, which requires removed app-specific tooling.
