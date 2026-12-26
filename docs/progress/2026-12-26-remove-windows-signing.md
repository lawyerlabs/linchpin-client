# Windows signing workflow removed

Part of lawyerlabs/linchpin-ops#122.

- `release-signing.yml` built and signed the Windows setup program on each `v*` tag. ADR 0015 says that Linchpin has no Windows program.
- A `v*` tag now starts no workflow. A person starts `release-images.yml` on the tag.
- The Windows setup code and `windows-installer.yml` are not changed.
