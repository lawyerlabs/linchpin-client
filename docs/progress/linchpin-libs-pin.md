# linchpin-libs pinned in workspace

`lawyerlabs/linchpin-libs` rev `ff74a16623151019307b189576c1cb3162036f2d` added to
`[workspace.dependencies]` as `doc-convert`. No workspace member uses it yet;
`apps/convert-cli` will add the first consumer as its own PR.

`cargo fetch` succeeds. Cargo emits one expected warning: unused workspace dependency.
The entry will not appear in `Cargo.lock` until a member declares
`doc-convert = { workspace = true }`.
