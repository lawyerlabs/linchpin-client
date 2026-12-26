#!/usr/bin/env bash
# Non-invasive regression checks for deploy/linux/install.sh upgrade guards.
#
# Runs the installer only against stubbed commands and a fake filesystem
# root, inside a private mount namespace for the /run lock file. No real
# installation, services, containers, bootstrap or live data is touched.
# Usage: bash deploy/linux/tests/install-upgrade-guards.sh
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../../.." && pwd)"
INSTALLER="$REPO_ROOT/deploy/linux/install.sh"

WORK="$(mktemp -d)"
trap 'rm -rf -- "$WORK"' EXIT
STUBS="$WORK/stubs"
mkdir -p "$STUBS" "$WORK/home"
export FAKE_ROOT="$WORK/fake"
export STUB_LOG="$WORK/stub.log"
: > "$STUB_LOG"

# --- command stubs -----------------------------------------------------------
cat > "$STUBS/sudo" <<'STUB'
#!/usr/bin/env bash
# Fake sudo: maps install paths into $FAKE_ROOT and never touches real state.
map_path() {
  case "$1" in
    /etc/linchpin/*|/var/lib/linchpin/*|/opt/linchpin/*|/run/linchpin-install/*)
      printf '%s%s\n' "$FAKE_ROOT" "$1" ;;
    *) printf '%s\n' "$1" ;;
  esac
}
case "${1:-}" in
  -v) exit 0 ;;
  -u)
    shift 2
    if [[ "${1:-}" == /opt/linchpin/bin/* ]]; then
      shift; exec "${1##*/}" "${@:2}"
    fi
    exec "$@"
    ;;
  test)
    shift
    args=()
    for a in "$@"; do args+=("$(map_path "$a")"); done
    test "${args[@]}"
    ;;
  cat)
    shift; exec cat "$(map_path "$1")"
    ;;
  head)
    shift; exec head -c "$2" "$(map_path "$3")"
    ;;
  python3)
    shift
    args=()
    for a in "$@"; do args+=("$(map_path "$a")"); done
    exec python3 "${args[@]}"
    ;;
  install)
    shift
    mode=d
    while [ $# -gt 0 ]; do
      case "$1" in
        -d) mode=d ;;
        -m|-o|-g) shift ;;
        *) break ;;
      esac
      shift
    done
    dest="$(map_path "$1")"
    if [ "$mode" = d ]; then mkdir -p "$dest"; else mkdir -p "$(dirname "$dest")"; : > "$dest"; fi
    exit 0
    ;;
  touch)
    shift; dest="$(map_path "$1")"; mkdir -p "$(dirname "$dest")"; touch "$dest"; exit 0 ;;
  chmod|chown|rm|useradd)
    exit 0 ;;
  mv)
    shift 2; dest="$(map_path "$1")"; mkdir -p "$(dirname "$dest")"; : > "$dest"; exit 0 ;;
  *) exit 0 ;;
esac
STUB

for cmd in openssl cargo curl cc systemctl tailscale; do
  cat > "$STUBS/$cmd" <<STUB
#!/usr/bin/env bash
printf '%s %s\n' "$cmd" "\$*" >> "\$STUB_LOG"
exit 0
STUB
done
cat > "$STUBS/flock" <<'STUB'
#!/usr/bin/env bash
exit 0
STUB
cat > "$STUBS/auth-server" <<'STUB'
#!/usr/bin/env bash
printf 'auth-server %s\n' "$*" >> "$STUB_LOG"
exit 1
STUB
chmod +x "$STUBS"/*

# --- helpers -----------------------------------------------------------------
failures=0
pass() { printf 'PASS: %s\n' "$1"; }
fail() { printf 'FAIL: %s\n' "$1"; failures=$((failures + 1)); }

seed_common() {
  # Complete TLS, existing auth.json and installation ID in the fake root.
  mkdir -p "$FAKE_ROOT/etc/linchpin/tls" "$FAKE_ROOT/var/lib/linchpin/auth" \
    "$FAKE_ROOT/run/linchpin-install"
  for f in ca.pem ca-key.pem auth-cert.pem auth-key.pem; do
    printf 'fake-%s\n' "$f" > "$FAKE_ROOT/etc/linchpin/tls/$f"
  done
  printf '{"server_address": "https://firm.example.ts.net"}\n' > "$FAKE_ROOT/etc/linchpin/auth.json"
  printf 'lpa_0123456789abcdef0123456789abcdef\n' > "$FAKE_ROOT/etc/linchpin/auth-installation-id"
}

run_installer() {
  # Run inside a private namespace with the lock directory bind-mounted.
  unshare -Urm bash -c '
    mount -t tmpfs tmpfs /run
    mkdir -p /run/linchpin-install
    mount --bind "$FAKE_ROOT/run/linchpin-install" /run/linchpin-install
    # Empty HOME: the installer prepends $HOME/.cargo/bin to PATH.
    export HOME="'"$WORK"'/home" PATH="'"$STUBS"':$PATH" SKIP_SERVE=1 FIRM_HOST=firm.example.ts.net
    exec bash "'"$INSTALLER"'"
  '
}

reset_fake() { rm -rf -- "$FAKE_ROOT"; mkdir -p "$FAKE_ROOT"; : > "$STUB_LOG"; }

# 1. Non-default layout overrides are rejected before any sudo call.
for var in PREFIX DATA CONF; do
  reset_fake
  out="$(env PATH="$STUBS:$PATH" "$var"=/custom/path bash "$INSTALLER" 2>&1)" || true
  if printf '%s' "$out" | grep -q 'not supported' && ! grep -q . "$STUB_LOG"; then
    pass "$var override rejected before sudo"
  else
    fail "$var override rejected before sudo (output: $out)"
  fi
done

# 2. Partial TLS state: refuse, do not regenerate the CA.
reset_fake; seed_common; rm "$FAKE_ROOT/etc/linchpin/tls/ca-key.pem" "$FAKE_ROOT/etc/linchpin/tls/auth-cert.pem"
before="$(sha256sum "$FAKE_ROOT/etc/linchpin/tls/ca.pem")"
out="$(run_installer 2>&1)" || true
if printf '%s' "$out" | grep -q 'partial or unreadable TLS' \
   && ! grep -q '^openssl ' "$STUB_LOG" \
   && [ "$before" = "$(sha256sum "$FAKE_ROOT/etc/linchpin/tls/ca.pem")" ]; then
  pass "partial TLS state refused without regeneration"
else
  fail "partial TLS state refused without regeneration (output: $out)"
fi

# 3. Complete TLS state: generation skipped (dies later at stub check-config).
reset_fake; seed_common
printf '{"listen": "127.0.0.1:7000"}\n' > "$FAKE_ROOT/etc/linchpin/linchpin-app.json"
out="$(run_installer 2>&1)" || true
if ! grep -q '^openssl ' "$STUB_LOG"; then
  pass "complete TLS state skips generation"
else
  fail "complete TLS state skips generation"
fi

# 4. Legacy credential without app config: refuse instead of orphaning it.
reset_fake; seed_common
printf 'fake-legacy-credential\n' > "$FAKE_ROOT/etc/linchpin/linchpin-app-credential.hex"
out="$(run_installer 2>&1)" || true
if printf '%s' "$out" | grep -q 'legacy app credential' && ! grep -q '^auth-server ' "$STUB_LOG"; then
  pass "legacy credential without app config refused"
else
  fail "legacy credential without app config refused (output: $out)"
fi

if [ "$failures" -eq 0 ]; then echo "All install upgrade-guard checks passed."; else echo "$failures check(s) failed."; exit 1; fi
