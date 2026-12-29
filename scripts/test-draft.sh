#!/usr/bin/env bash
# Every Draft test that needs no person: the contract, documents, service, pages and a real browser.
# All data is synthetic. Usage:
#
#   scripts/test-draft.sh EDITOR_DIR CHROMIUM EVIDENCE_DIR [options of test-draft-browser.py]
#
# EDITOR_DIR is the bundle of linchpin-draft (docs/operations/dev-images.md). PYTHON names a Python that
# has Playwright and pypdf. The full-disk test needs `unshare`, as in CI.
set -euo pipefail
if [ $# -lt 3 ]; then sed -n '2,9s/^# \{0,1\}//p' "$0" >&2; exit 2; fi
editor=$(realpath "$1") chromium=$(realpath "$2") evidence=$(realpath -m "$3")
shift 3
cd "$(dirname "$0")/.."
packages=(-p linchpin-draft-contract -p linchpin-draft-document -p linchpin-draft-service -p linchpin-app)

cargo build --locked -p linchpin-draft-service
cargo test --locked "${packages[@]}" --lib --test it

# The program that cargo just made, also with another target directory.
app=$(cargo test --locked -p linchpin-app --test it --no-run --message-format=json 2>/dev/null |
  sed -n 's/.*"name":"it".*"executable":"\([^"]*\)".*/\1/p' | tail -n 1)
target=$(cargo metadata --locked --no-deps --format-version 1 | sed 's/.*"target_directory":"\([^"]*\)".*/\1/')
"${PYTHON:-python3}" scripts/test-draft-browser.py --app-tests "$app" --draft-service "$target/debug/linchpin-draft-service" \
  --editor-dir "$editor" --chromium "$chromium" --evidence "$evidence" "$@"
echo "All Draft tests PASSED"
