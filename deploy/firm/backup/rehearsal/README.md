# Synthetic backup rehearsal

`rehearsal.Run() (Result, error)` is a Go library API, not a CLI or readiness
probe. It takes no inputs and does not persist or publish evidence. On success,
`Result` contains a random 128-bit attempt identifier, the SHA-256 digest of the
exact encrypted in-memory archive authenticated by that attempt, and the three
fixed fixture SHA-256 digests in auth/share/stack order. The identity is generated
in memory and never returned. An error returns the zero result. A consumer must
bind the returned value to the invocation it initiated; a stored or caller-supplied
result alone does not prove a current attempt succeeded.

The harness creates a private disposable temporary root and fixed synthetic files,
closes writes before sealing, restores the same ciphertext into fresh scratch,
checks the restored bytes and removes scratch and the root before success. The
snapshot package enforces its existing input bounds and format. No archive is
published. OS filesystem or entropy operations have no hard deadline; this is not
a 60-second gate. Temporary-directory placement follows the Go runtime's normal
temporary directory selection and requires a trusted local execution environment.

`NewRetained()` is a separate, fixture-only capability. It retains the exact
ciphertext and ephemeral identity from its verified creation in memory, under
an opaque handle. `Inspect` returns that attempt's evidence while active;
`Restore` authenticates that same ciphertext into new scratch, checks the fixed
fixture bytes and cleanup, and returns the same evidence only on success. Restore
consumes the handle even on failure; `Close` discards it without restoring.
After either, neither operation returns evidence. Calls are serialized. The
lifetime is bounded by the handle's restore, close, or process exit, not by a
wall-clock deadline. This is not secure erasure or persistence across restart or
power loss; restore does not restore actual service data.

For an offline child-process integration seam, compile the package's Go test
binary (`go test -c`) and run it with `LINCHPIN_FIXTURE_CHILD=1` and
`-test.run=^TestFixtureChild$`. Its stdin accepts only exact newline-terminated
`inspect`, `restore`, and `close` commands (at most eight lines, each bounded by
32 bytes). Successful `inspect` and `restore` reply `inspected <attempt-hex>
<archive-sha256-hex>` and `restored <attempt-hex> <archive-sha256-hex>`
respectively, one line per reply. Failures reply `error`, and close replies
`closed` and exits. Malformed, oversized or incomplete commands terminate the
child. No paths, keys, archive bytes, credentials or caller input files cross
this protocol; it uses no network. The parent owns process lifetime and must
close stdin or terminate the child if it abandons the exchange. This seam is only
in the test binary, not a production CLI.

This is not production quiescence, a production restore or backup, custody,
restart or power-loss qualification, secure deletion, or cutover evidence. Cleanup
failure fails the invocation; it cannot guarantee deletion after an OS failure.
