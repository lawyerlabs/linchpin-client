# CanLII card backend

The CanLII backend uses the approved wire v2 contract. Its three read-only
identifier lookups return typed cards with a CanLII source and fetch time.
CanLII publishes short links on canlii.ca. The adapter upgrades only documented
HTTP short links on that host to HTTPS and strips URL queries and fragments.

Run `scripts/cargo-local.sh test --locked -p linchpin-canlii-plugin`.
The operation tests use original synthetic cases and legislation and a local
HTTP fixture server. No live provider key is used.

Build the image from repository root with
`docker build -f crates/canlii-plugin/Dockerfile -t linchpin-canlii:local .`.
Start it on a private network behind the approved HTTPS endpoint, with separate
read-only secret mounts and the following environment variables.

- `CANLII_BACKEND_TOKEN_FILE` points to the dedicated service bearer used by the
  plugin host. Supply at least 32 bytes and keep this file separate from the
  provider key. Restart the backend to rotate the service bearer.
- `CANLII_API_KEY_FILE` points to the installation's CanLII key. Mount the
  containing directory so atomic key replacement is visible to the running
  process. A missing file reports setup required.
- `CANLII_LISTEN` is the private bind address. The image defaults to
  `0.0.0.0:8443` inside the container and the standalone binary defaults to
  `127.0.0.1:8443`. The listener is HTTP, so terminate TLS at the private ingress.

Allow at least 25 seconds at the host for a single dispatch. The backend
shares one 20-second provider deadline across all lookups in an operation.

Use authenticated GET `/healthz` and POST `/v2/action`. Staff identity,
admission, confirmation and plugin approval are enforced by the host.
The backend accepts only the dedicated bearer and does not accept staff
credentials or identity in its request body.
