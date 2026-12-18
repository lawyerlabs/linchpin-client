# #360: synthetic driver rollback and separate-host key exercise

The fixture-only firm-setup driver was exercised against synthetic real Auth and
Share state in a disposable, network-disabled Docker container. The previous
synthetic stack was stopped before snapshot. The fixture verified its retained
archive, started Auth and a Share candidate with an invalid public URL, and
observed Share fail with its configuration diagnostic while Auth stayed live.
The driver then restored the retained archive into a fresh directory and
reported rollback only after a fresh Auth login and retrieval of the original
synthetic Share attachment succeeded.

The recovery identity was generated and retained on a separate Linux host in an
owner-only root directory. The public recipient was copied to the rehearsal
host. A bounded local relay used host-key-verified SSH to send the exact retained
ciphertext and fixed corruptions to the remote helper. On successful decryption,
the plaintext archive returned over SSH to the fixture; the identity did not
leave that host. Remote wrong-key, missing-key, modified and truncated cases
were distinguished from transport failures. The local fixture and remote
helper were synthetic; no client data or production credentials were used.

In a second fixture the test process exited immediately after apply. A new
container recomputed the retained archive hash, checked it against the pending
journal's target, generation and release references, observed interruption,
and confirmed the driver refused replay without invoking effects.

The rollback and interrupted-attempt archive SHA-256 values were respectively
`3ad951461d9481f0a235b4e342577f598101943858a4e06a8e2397f331c49b54`
and `cd0e3e5062d56d2dcfb213fcd5ca248967c14de3da6990bdc51877f2cf48aade`.
The local base image was
`ubuntu@sha256:a8417def3fc37c2d8cf513fe69ef871d415a45a27847779fae461c5047710edd`.
Auth, Share and Share CLI were the dedicated-build binaries recorded in the
preceding retained-service experiment; they were bind-mounted rather than
qualified release images. The fixture driver test and a new process observing
interruption passed. The firm-setup feature-enabled library suite passed 110
tests, with opt-in tests requiring their own explicit runs; Go helper tests,
Go vet, Python launcher tests, formatting and Clippy also passed. The WordCraft
`cargo xtask` checks are unavailable on this apps branch because it has no
`xtask` workspace package.

Terra Pi reviewed the fixture and the launcher. Findings about archive binding,
remote failure classification, cleanup, exact candidate failure, and bounded
waits were addressed; the final read-only review found no concrete blocker
subject to its trusted-environment assumptions. Synthetic plaintext roots are
intentionally retained owner-only and reported by the launcher. The remote
account was operator-approved, but this same operator can SSH to it; separation
of machines does not establish independent administrative control.

This is a fixture-driver rehearsal, not an installed operator installer, a
release-image transition, an in-place production rollback, automatic recovery
after interruption, or power-loss qualification. The exact prior and candidate
identities here are synthetic labels, not approved image digests. #360 remains
open for the real runtime adapter, independently protected operational custody,
and the remaining qualification gates. See
[`SERVICE-STATE.md`](../../deploy/firm/rehearsal/SERVICE-STATE.md).
