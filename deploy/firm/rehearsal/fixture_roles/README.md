# Offline synthetic role image

This is a disposable fixture experiment, not an installer, live backup, restore plan, quiescence check, or deployment readiness signal. The init role validates a newly generated empty layout; it does **not** run Auth bootstrap or create an installation. The backup role generates an ephemeral age identity in memory, encrypts the fixed literals from `deploy/firm/backup`, verifies an authenticated scratch restore, and deletes the entire temporary directory including the archive. It never examines live data. A success only describes that one synthetic exercise.

On a trusted disposable Linux Docker host, with Go 1.25+ and the exact Go modules already in its local module cache, run from this directory:

```sh
python3 launcher.py --build init
python3 launcher.py --build backup
python3 launcher.py --run-init sha256:<init-build-output-image-id>
python3 launcher.py --run-backup sha256:<backup-build-output-image-id>
```

Build produces a role-labelled local image. The two roles share a binary but
have distinct image configurations and manifest digests. It compiles offline with `GOPROXY=off` and builds `FROM scratch` using a clean context containing only the compiled static binary and Dockerfile; no image is pulled. Dependencies must already be cached; missing dependencies fail closed. Review and trust the source, Go toolchain, cache and local Docker daemon; an image ID identifies content but does not verify its provenance or signature. Run commands accept only the exact locally built and independently verified image ID, never a tag. The launcher checks the local ID and runs with no network, no host binds, read-only root, isolated bounded tmpfs, dropped capabilities and restricted resources. It reports only fixed outcomes and suppresses tool diagnostics. A daemon compromise or externally supplied untrusted image is outside this boundary. Forced termination or a host failure can interrupt cleanup; the container's tmpfs is disposable and no persistent backup is created.

The image has no shell and accepts exactly one argument: `--synthetic-init` or `--synthetic-backup`. Always use the launcher: invoking the image without its isolation is not a qualified rehearsal. No configuration, paths, credentials, network endpoints or live storage are accepted. Neither successful role establishes stack readiness.

Tests without Docker: `GOPROXY=off GOSUMDB=off go test ./...` and `python3 -m unittest test_launcher` in this directory.
