# linchpin-libs pin moved to 4c64d03

`lawyerlabs/linchpin-libs` rev moved from `51e2b0f` to
`4c64d032a3dc6d284cdca4a1fc29f4730abd1916`, the `main` merge of
linchpin-libs PR #26. That release carries linchpin-libs PR #24, which adds
`linchpin_guard::Role::Tool` so guard stages can treat tool output as
untrusted data. The Rust assistant (M1) needs it to guard tool follow-up
turns.

`doc-convert` has no changes between the two revs. No Client crate depends
on `linchpin-guard` yet; the assistant crate under `ee/` adds it in its own PR.
