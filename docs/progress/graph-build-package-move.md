# Graph build package move

The development `graph-build` binary and its integration tests now belong to
`linchpin-graph-attachments`, retaining their existing behavior and using the
same synthetic fixtures. This prepares a separate conversion integration without
a cyclic dependency. The package-qualified invocation is now
`cargo run -p linchpin-graph-attachments --bin graph-build -- <input> <output>`.
No attachment conversion is enabled by this move.
