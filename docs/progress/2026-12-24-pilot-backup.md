# Staff pilot backup and restore

Added `docker compose run --rm backup` and `restore` to the staff pilot. A backup is one encrypted
file of the stopped stack, and only the firm has the key. A restore needs an installation without
data, and the restored stack keeps its Tailscale name and passkeys. The pilot check in CI now
deletes the installation and restores it. See `deploy/compose/DESKTOP.md`.

Not included: a schedule, an off-site copy, Sign drafts, and Docker Desktop on Windows or Mac.
