#!/bin/sh
# Build the Rust staff Share module and its compiler-generated JavaScript glue.
set -eu
repo=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$repo"
. "$repo/scripts/cargo-cache-env.sh"
command -v cargo >/dev/null 2>&1 || { echo 'cargo is required' >&2; exit 1; }
command -v wasm-bindgen >/dev/null 2>&1 || { echo 'Install wasm-bindgen-cli 0.2.129 before building the staff Share module.' >&2; exit 1; }
case "$(wasm-bindgen --version)" in
  'wasm-bindgen 0.2.129') ;;
  *) echo 'wasm-bindgen-cli must match the locked module version: 0.2.129.' >&2; exit 1 ;;
esac
output=${1:-target/staff-share-module}
build_target=$CARGO_TARGET_DIR
cargo build --locked --release -p linchpin-app-share-module --target wasm32-unknown-unknown
wasm-bindgen --target web --no-typescript --out-name share --out-dir "$output" "$build_target/wasm32-unknown-unknown/release/linchpin_app_share_module.wasm"
printf 'Staff Share module assets built in %s\n' "$output"
