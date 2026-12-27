# Encrypted plugin keys

Issue: lawyerlabs/linchpin-ops#102.

- The plugin service encrypts saved plugin keys with `crates/sealed-store` (AES-256-GCM). The vault key is a separate file. See [external-plugins-service.md](external-plugins-service.md).
- The plain-text CanLII copy for the container is in memory only: a tmpfs volume in the test stack, and `/run` in the [operator steps](canlii-operator-steps.md).
- Full-disk encryption is a recommendation, not a requirement. The operator decided this on 2026-12-23.
- This does not protect against a stolen full disk, or root on the running server. If a disk is stolen, replace the CanLII key at the provider.

Not done: a run on Windows, and the ignored CanLII container test.
