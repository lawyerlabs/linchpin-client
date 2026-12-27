#!/usr/bin/env bash
# Serves the live catalog of the staff app's shared parts on http://127.0.0.1:4173 (or the port that you give).
# It is for development only. It has synthetic data and needs no other service.
set -euo pipefail
cd "$(dirname "$0")/.."
exec cargo run --locked -p linchpin-app --example catalog --features catalog -- "$@"
