# Sourced by local build entry points. CI supplies its runner-local override.
if [ -z "${CARGO_TARGET_DIR:-}" ]; then
    CARGO_TARGET_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/linchpin-apps/target"
fi
export CARGO_TARGET_DIR
