# #341 Windows credential store: qualification and review fixes

- Qualified on Windows 11 Pro build 26300 / NTFS with `deploy/firm/windows/qualify/run-over-ssh.sh` at `ab75ebdf7`:
  125 passed, 0 failed, 1 blocked (null DACL, not constructible by the driver), 7 not run. A manual restart check
  passed: same digests after restart, same-name replacement refused with `AnchorMismatch`.
- Bugs found on Windows and fixed: the drive-root open under `OBJ_DONT_REPARSE` failed with os error 4395; the
  TrustedInstaller SID constant was wrong, so every default drive root was refused; an administrator-made junction gave
  the user access denied, reported as an unexpected error.
- Independent security review (read-only, Codex) fixes: publish through the handle that wrote the staged file; reject
  specific write rights for the anchor reader; reject components over 255 UTF-16 units; require a raw SID given to the
  provisioner to be a user; flush provisioned entries and parents; aligned SID storage; rename name written from the
  allocation base; SAFETY comments on every unsafe block.
- Contract: checklist results, the authority's answers to the two open questions, and the deferred dedicated-account
  limitation (#446).
- Checks: `cargo fmt --all --check`; Windows type-check and `cargo clippy -p linchpin-windows-store --target
  x86_64-pc-windows-msvc --all-targets -D warnings` with stub linkers; `cargo test -p linchpin-windows-store` on the
  Windows host (27 passed). Windows clippy of `linchpin-firm-setup` still fails on the existing `prepare.rs`
  too-many-arguments lint, unchanged here.
