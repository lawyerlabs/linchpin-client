#!/bin/sh
set -eu
. "$(dirname -- "$0")/cargo-cache-env.sh"
exec cargo "$@"
