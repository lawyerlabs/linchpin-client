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
