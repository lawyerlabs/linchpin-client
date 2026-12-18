#!/usr/bin/env bash
# Local-only integration check. No DNS, provider, or production requests.
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."
: "${PLAYWRIGHT_MODULE:?set PLAYWRIGHT_MODULE to the absolute path of a local Playwright package}"
export CHROME_BIN="${CHROME_BIN:-$(command -v google-chrome)}"
port="${TEST_PORT:-18452}"
export TEST_ORIGIN="https://admin.example.test:$port"
work="$(mktemp -d)"
stop_server() {
  if [[ -n "${server:-}" ]]; then
    kill "$server" 2>/dev/null || true
    wait "$server" 2>/dev/null || true
    unset server
  fi
}
cleanup() {
  stop_server
  rm -rf "$work"
}
trap cleanup EXIT
mkdir -m 700 "$work/state"
go build -o "$work/ai-admin" ./cmd/ai-admin
# A non-test recovery must refuse redirected stdout before opening state or listening.
if "$work/ai-admin" serve -recover -dedicated-host -origin https://admin.example.com \
  -rp-id admin.example.com -firm synthetic -state-dir "$work/state" \
  -tls-cert "$work/cert.pem" -tls-key "$work/key.pem" >"$work/redirected" 2>"$work/rejected.log"; then
  echo 'non-test recovery accepted redirected stdout' >&2
  exit 1
fi
grep -q 'requires a private interactive terminal' "$work/rejected.log"
test ! -s "$work/redirected"
openssl req -x509 -newkey rsa:2048 -noenc -days 1 -subj /CN=admin.example.test \
  -addext subjectAltName=DNS:admin.example.test -keyout "$work/key.pem" -out "$work/cert.pem" 2>"$work/openssl.log"
# Accept only this temporary test certificate in Chrome; no blanket TLS bypass.
export TEST_SPKI="$(openssl x509 -in "$work/cert.pem" -pubkey -noout | openssl pkey -pubin -outform der | openssl dgst -sha256 -binary | openssl base64 -A)"
args=(-local-test -origin "$TEST_ORIGIN" -rp-id admin.example.test -firm synthetic -state-dir "$work/state")
"$work/ai-admin" init "${args[@]}"
export TEST_SETUP_CODE="$("$work/ai-admin" issue-code "${args[@]}")"
openssl rand -out "$work/provider.key" 32
"$work/ai-admin" init-providers "${args[@]}" -provider-key-file "$work/provider.key"
serve_args=("${args[@]}" -provider-key-file "$work/provider.key" -listen "127.0.0.1:$port" -tls-cert "$work/cert.pem" -tls-key "$work/key.pem")
export TEST_SYNTHETIC_CONFIG="$work/workflows.json" TEST_CERTIFICATE="$work/cert.pem"
test_token="$(openssl rand -hex 32)"
printf '{"apps":[{"token":"%s","surface":"docs"}],"routes":[{"provider":"openai","model":"stub-model","route":"pinned","test":"completion"},{"provider":"openai","model":"stub-model","route":"catalog","test":"access-only"}]}\n' "$test_token" > "$TEST_SYNTHETIC_CONFIG"
reject_launch() {
  local message="$1"
  shift
  if timeout 5 "$work/ai-admin" serve "$@" >"$work/rejected.log" 2>&1; then
    echo 'unsafe synthetic service launch was accepted' >&2
    exit 1
  fi
  grep -qF "$message" "$work/rejected.log"
}
reject_launch 'an armed OpenRouter test is unavailable in local test or recovery mode' "${serve_args[@]}" \
  -arm-openrouter-test -openrouter-test-model 'z-ai/glm-5.3-flash' -openrouter-test-provider fireworks
reject_launch 'synthetic workflows require -local-test' -dedicated-host -synthetic-workflow-config "$TEST_SYNTHETIC_CONFIG" \
  -listen 127.0.0.1:443 -tls-cert "$work/cert.pem" -tls-key "$work/key.pem"
reject_launch 'synthetic workflows require -local-test and -provider-key-file' "${args[@]}" -synthetic-workflow-config "$TEST_SYNTHETIC_CONFIG" \
  -listen "127.0.0.1:$port" -tls-cert "$work/cert.pem" -tls-key "$work/key.pem"
reject_launch 'listener must be a loopback IP' "${serve_args[@]}" -synthetic-workflow-config "$TEST_SYNTHETIC_CONFIG" -listen "0.0.0.0:$port"
reject_launch 'local testing requires a .test hostname' "${serve_args[@]}" -synthetic-workflow-config "$TEST_SYNTHETIC_CONFIG" \
  -origin "https://admin.example.com:$port" -rp-id admin.example.com
mv "$work/state/providers.enc" "$work/provider-unavailable.enc"
reject_launch 'provider snapshot missing or invalid' "${serve_args[@]}" -synthetic-workflow-config "$TEST_SYNTHETIC_CONFIG"
mv "$work/provider-unavailable.enc" "$work/state/providers.enc"
printf '%s\n' '{"invalid":true}' > "$work/invalid.json"
reject_launch 'invalid synthetic config' "${serve_args[@]}" -synthetic-workflow-config "$work/invalid.json"
wait_for_server() {
  for attempt in {1..40}; do
    if ! kill -0 "$server" 2>/dev/null; then
      tail -20 "$work/server.log" >&2
      return 1
    fi
    if curl -fsS --cacert "$work/cert.pem" --noproxy '*' --resolve "admin.example.test:$port:127.0.0.1" "$TEST_ORIGIN/" >/dev/null 2>&1; then return; fi
    sleep .1
  done
  echo 'local TLS listener did not become ready' >&2
  return 1
}
"$work/ai-admin" serve "${serve_args[@]}" -synthetic-workflow-config "$TEST_SYNTHETIC_CONFIG" >"$work/server.log" 2>&1 &
server=$!
wait_for_server
node tests/browser-check.cjs
stop_server
if grep -qFf <(printf '%s\n' "$test_token") "$work/server.log" "$work/rejected.log"; then
  echo 'synthetic bearer token appeared in server output' >&2
  exit 1
fi
unset TEST_SETUP_CODE TEST_SYNTHETIC_CONFIG test_token
# Keep the synthetic recovery code separate from logs, in this private test directory only.
"$work/ai-admin" serve "${serve_args[@]}" -recover >"$work/recovery-code" 2>"$work/server.log" &
server=$!
wait_for_server
TEST_RECOVERY_FILE="$work/recovery-code" node tests/browser-check.cjs
