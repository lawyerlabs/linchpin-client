# Linux 0.1.0 bundle

The Linux x86-64 packager combines the guided Compose files, the release envelope and
`linchpin-stack`. It verifies the release-workflow attestations and checks the exact bytes
embedded by the release signer. Operators verify a detached signature before extracting.
The stack tool checks the image manifest digests again before starting services. The archive
uses the existing pinned official dependencies and needs registry access. The setup path
checks Docker access, the Engine version and the containerd store before preparing the release.
The same `data/`, `backups/` and `.release/` paths are used for backup and recovery.

The packaging tests exercise the archive contents, mismatch rejection and signed setup's
refusal of a classic Docker image store. Release publication and distribution require owner
approval and a separate production trust root. See [firm release](../operations/firm-release.md).

A disposable Ed25519 release key and a separate distribution key signed the local
`v0.1.0` rehearsal. The bundle verified before extraction. A changed archive failed its
checksum and a changed release envelope failed the stack verifier. A fresh extraction
installed on Docker 29.9.3 and Compose 5.7.0 and passed `linchpin-stack check`, staff and
Share route probes, and a synthetic CanLII proxy probe. Auth reported schema 13 and
issued a recovery link through the installed image.

The rehearsal used locally built client code, pinned Ubuntu for the host-built native
binaries, and synthetic Tailscale and CanLII endpoints. It proves the local bundle path.
The workflow-built image set, GitHub attestations and real tailnet access are separate
production qualification gates.

The integrated candidate includes Auth's host recovery, mandatory pre-update backup, and
backup space checks. The signed update from the prior rehearsal upgraded Auth from schema
12 to 13. The recovery key opened the archive created by that exact update. A failing
candidate damaged synthetic state and rollback restored it. An interrupted candidate start
recovered the previous release. An in-place downgrade was refused. A fresh installation
of the compatible signed earlier release restored the encrypted pre-update archive and
ran healthy on schema 12. Both installations used the same Docker host.

The restore drill also caught missing bind directories for app packages and installer
working state, which backups intentionally omit. The bundle now includes these empty private
directories so signed install can validate the mount sources after restore.
