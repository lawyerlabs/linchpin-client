# Client integration for lawyerlabs/linchpin-ops#290

Local branch `integration/ops-290` started at `773e1ef36da234f4021e8870b714921cff3611a3`.
It merged `origin/dev` at `c2cfc9d3acab6d3b3ea3b88479f883ff62faf3dd` in
`c6ba5ab68a737299b8b2a8c0d5879631d3d29d09`. Both installer fixture paths and
both sets of backup and migration instructions were kept during conflict resolution.

Capture's retry now checks the current status under one lock. Its tests exercise
a manual model recheck, the ready-state no-op, and the optional playback offset.
The missing-model route test checks the administrator’s recovery steps and retry form.
The MCP admission HTTP transport is a test dependency because only its integration
tests use it.

The known C5 test `a_copy_without_its_filed_record_is_shown_and_not_sent` still
fails on the assertion that active submissions are empty. Its fix and the
post-fix rerun belong to lawyerlabs/linchpin-ops#294.

Initial qualification compiled the full Rust workspace. App integration passed
434 tests with six existing ignores. Rustfmt, the Share workflow WASM check,
109 Compose tests and the Go backup suite passed. The first Clippy run found
two nested registration conditions, which are collapsed here.

The first full test launcher passed its lock descriptor into child processes.
Convert and Draft deliberately refuse inherited descriptors. Both targeted
failures reproduced with an inherited descriptor and passed with it closed.
Use `flock --close` to keep the lock in the parent and the test processes clean.
