#!/usr/bin/env sh
# Configure `tailscale serve` mounts for the Linchpin staff PWA.
#
# Run this once per server after `tailscale up`.  It is idempotent.
#
# Usage:
#   LINCHPIN_APP_PORT=7000 AUTH_PORT=8080 sh tailscale-serve.sh
#
# Variables:
#   LINCHPIN_APP_PORT  Port linchpin-app listens on (loopback). Default: 7000.
#   AUTH_PORT       Port auth listens on (loopback).      Default: 8080.
#
# After running this, the tailnet host serves:
#   https://<host>/        → Auth (login, passkeys, admin, auth.js, auth.css)
#   https://<host>/app/    → linchpin-app (PWA shell, session guard)
#
# The internal Auth endpoint /internal/v1/* is NOT mounted; it stays on
# loopback and is only reachable by linchpin-app.
set -e

LINCHPIN_APP_PORT="${LINCHPIN_APP_PORT:-7000}"
AUTH_PORT="${AUTH_PORT:-8080}"

# linchpin-app owns /app/. serve strips the mount path, so the target keeps /app/.
tailscale serve --bg --set-path /app/ "http://127.0.0.1:${LINCHPIN_APP_PORT}/app/"

# Auth owns everything else at the root.
# /app/ is already claimed, so Auth at / serves login and admin.
tailscale serve --bg --set-path / "http://127.0.0.1:${AUTH_PORT}"

echo "Mounts registered. Run 'tailscale serve status' to verify."
