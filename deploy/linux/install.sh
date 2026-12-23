#!/usr/bin/env bash
# Install Linchpin (Auth + linchpin-app) on a Linux server as systemd services.
#
# One command, no containers, no Wasm modules. Browser Sign/Share modules are
# served by linchpin-app only if their build artifacts are present; this
# installer deploys the shell + auth, which is all a fresh firm needs to sign in.
#
# Run from a full source checkout, as a user who can sudo:
#   bash deploy/linux/install.sh
# Answers may be preset via environment (agents: set them, do not type):
#   FIRM_HOST       tailnet hostname, e.g. firm-server.tailXXXX.ts.net
#                   (default: `tailscale status --json` DNSName, dot stripped)
#   ADMIN_NAME      first admin's display name
#   ADMIN_EMAIL     first admin's email (sign-in codes go here)
#   SMTP_HOST       submission relay host (required unless SENDMAIL is set)
#   SMTP_PORT       default 587
#   SMTP_FROM       envelope sender, e.g. auth@firm.example
#   SMTP_USER       optional; if set, password is read from SMTP_PASS_FILE
#   SMTP_PASS_FILE  absolute path to a 0600 file holding only the password
#   SENDMAIL        absolute path to a sendmail-compatible executable (instead
#                   of SMTP)
#   PREFIX          default /opt/linchpin   DATA default /var/lib/linchpin
#   CONF            default /etc/linchpin
#   SKIP_SERVE=1    do not touch `tailscale serve` (do the mounts by hand)
#
# The script is idempotent for re-runs: existing data, configs and credential
# files are kept, not overwritten. It never prints secrets.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
PREFIX="${PREFIX:-/opt/linchpin}"
DATA="${DATA:-/var/lib/linchpin}"
CONF="${CONF:-/etc/linchpin}"
BIN="$PREFIX/bin"
TLS_DIR="$CONF/tls"
AUTH_PORT=8443
STAFF_PORT=8080
APP_PORT=7000
SERVICE_USER=linchpin

die() { echo "install: $*" >&2; exit 1; }
need() { command -v "$1" >/dev/null 2>&1 || die "missing required command: $1"; }

# --- inputs -----------------------------------------------------------------
ask() { # ask VAR prompt
  local var="$1" prompt="$2" val="${!var:-}"
  if [ -z "$val" ]; then
    printf '%s: ' "$prompt" >&2
    read -r val
  fi
  [ -n "$val" ] || die "no value for $var"
  printf -v "$var" '%s' "$val"
}
if [ -z "${FIRM_HOST:-}" ] && command -v tailscale >/dev/null 2>&1; then
  FIRM_HOST="$(tailscale status --json 2>/dev/null | python3 -c \
    'import json,sys; print(json.load(sys.stdin)["Self"]["DNSName"].rstrip("."))' 2>/dev/null || true)"
fi
ask FIRM_HOST "Firm tailnet hostname"
ask ADMIN_NAME "Admin display name"
ask ADMIN_EMAIL "Admin email"
if [ -z "${SENDMAIL:-}" ]; then
  ask SMTP_HOST "SMTP submission host"
  SMTP_PORT="${SMTP_PORT:-587}"
  ask SMTP_FROM "SMTP envelope sender"
fi
case "$FIRM_HOST" in *.*.*) ;; *) die "FIRM_HOST must be a dotted hostname";; esac
RP_ID="${FIRM_HOST#*.}"   # registrable parent; Auth validates it

# --- toolchain --------------------------------------------------------------
need git; need openssl; need python3; need sudo
export PATH="$HOME/.cargo/bin:$PATH"   # rustup shims are not on non-login PATH
if ! command -v cargo >/dev/null 2>&1; then
  echo "install: installing rustup (pinned 1.95)..."
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
    | sh -s -- -y --default-toolchain 1.95.0 --profile minimal
  export PATH="$HOME/.cargo/bin:$PATH"
fi
command -v cargo >/dev/null 2>&1 || die "cargo still unavailable after rustup install"

# --- build ------------------------------------------------------------------
echo "install: building auth-server and linchpin-app (release)..."
"$ROOT/scripts/cargo-local.sh" build --release --locked \
  -p linchpin-auth-server -p linchpin-app
sudo install -d -m 0755 "$BIN" "$DATA" "$CONF" "$TLS_DIR"
sudo install -m 0755 "$ROOT/target/release/auth-server" "$BIN/auth-server"
sudo install -m 0755 "$ROOT/target/release/linchpin-app" "$BIN/linchpin-app"

# --- local TLS for Auth <-> app --------------------------------------------
# Auth serves TLS on loopback; the app trusts this private CA. Browsers never
# see it: Tailscale terminates TLS and forwards to the staff HTTP listener.
if [ ! -f "$TLS_DIR/ca.pem" ]; then
  echo "install: generating private CA and Auth certificate..."
  sudo openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 \
    -out "$TLS_DIR/ca-key.pem" 2>/dev/null
  sudo openssl req -x509 -new -key "$TLS_DIR/ca-key.pem" -days 3650 \
    -subj "/CN=linchpin-local-ca" -out "$TLS_DIR/ca.pem" 2>/dev/null
  sudo openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 \
    -out "$TLS_DIR/auth-key.pem" 2>/dev/null
  sudo openssl req -new -key "$TLS_DIR/auth-key.pem" \
    -subj "/CN=$FIRM_HOST" -out "$TLS_DIR/auth.csr" 2>/dev/null
  printf 'subjectAltName=IP:127.0.0.1,DNS:%s\n' "$FIRM_HOST" \
    > "$TLS_DIR/auth.ext"
  sudo openssl x509 -req -in "$TLS_DIR/auth.csr" -CA "$TLS_DIR/ca.pem" \
    -CAkey "$TLS_DIR/ca-key.pem" -CAcreateserial -days 825 \
    -extfile "$TLS_DIR/auth.ext" -out "$TLS_DIR/auth-cert.pem" 2>/dev/null
  sudo chmod 0600 "$TLS_DIR/"*-key.pem 2>/dev/null || true
  sudo chmod 0644 "$TLS_DIR/ca.pem" "$TLS_DIR/auth-cert.pem"
  sudo rm -f "$TLS_DIR/auth.csr" "$TLS_DIR/auth.ext" "$TLS_DIR/ca.srl"
fi

# --- Auth state -------------------------------------------------------------
sudo install -d -m 0700 -o "$SERVICE_USER" "$DATA/auth"
run_as() { sudo -u "$SERVICE_USER" "$@"; }
if [ ! -f "$DATA/auth/.bootstrapped" ]; then
  run_as "$BIN/auth-server" bootstrap --data-dir "$DATA/auth" \
    --admin-email "$ADMIN_EMAIL" --admin-name "$ADMIN_NAME"
  sudo touch "$DATA/auth/.bootstrapped"
fi
AUTH_ID_FILE="$CONF/auth-installation-id"
if [ ! -f "$AUTH_ID_FILE" ]; then
  run_as "$BIN/auth-server" installation init --data-dir "$DATA/auth" \
    | sed -n 's/^auth installation id: //p' > "$AUTH_ID_FILE.tmp"
  [ -s "$AUTH_ID_FILE.tmp" ] || die "installation init produced no id"
  sudo chmod 0644 "$AUTH_ID_FILE.tmp"; sudo mv "$AUTH_ID_FILE.tmp" "$AUTH_ID_FILE"
fi
AUTH_ID="$(cat "$AUTH_ID_FILE")"
CRED_FILE="$CONF/linchpin-app-credential.hex"
if [ ! -f "$CRED_FILE" ]; then
  # admission credential creates the file itself (0600, create_new).
  run_as "$BIN/auth-server" admission credential --data-dir "$DATA/auth" \
    --audience linchpin:app:session --product-installation-id "$AUTH_ID" \
    --out "$CRED_FILE"
fi

# --- configs ----------------------------------------------------------------
if [ ! -f "$CONF/auth.json" ]; then
  if [ -n "${SENDMAIL:-}" ]; then
    MAIL_JSON="{\"executable\": \"$SENDMAIL\"}"
  else
    SMTP_USER_JSON=""; SMTP_PASS_JSON=""
    if [ -n "${SMTP_USER:-}" ]; then
      [ -n "${SMTP_PASS_FILE:-}" ] || die "SMTP_USER set but SMTP_PASS_FILE is empty"
      SMTP_USER_JSON=", \"username\": \"$SMTP_USER\""
      SMTP_PASS_JSON=", \"password_file\": \"$SMTP_PASS_FILE\""
    fi
    MAIL_JSON="{\"smtp\": {\"host\": \"$SMTP_HOST\", \"port\": $SMTP_PORT, \"tls\": \"starttls\"$SMTP_USER_JSON$SMTP_PASS_JSON, \"from\": \"$SMTP_FROM\"}}"
  fi
  cat > "$CONF/auth.json.tmp" <<EOF
{
  "server_address": "https://$FIRM_HOST",
  "rp_id": "$RP_ID",
  "allowed_origins": ["https://$FIRM_HOST"],
  "tls": "private_firm",
  "private_tls": {
    "certificate": "$TLS_DIR/auth-cert.pem",
    "ca": "$TLS_DIR/ca.pem",
    "key": "$TLS_DIR/auth-key.pem"
  },
  "bind_address": "127.0.0.1:$AUTH_PORT",
  "staff_bind_address": "127.0.0.1:$STAFF_PORT",
  "data_directory": "$DATA/auth",
  "email_delivery": $MAIL_JSON
}
EOF
  sudo chmod 0644 "$CONF/auth.json.tmp"; sudo mv "$CONF/auth.json.tmp" "$CONF/auth.json"
fi
if [ ! -f "$CONF/linchpin-app.json" ]; then
  cat > "$CONF/linchpin-app.json.tmp" <<EOF
{
  "listen": "127.0.0.1:$APP_PORT",
  "auth_origin": "https://127.0.0.1:$AUTH_PORT",
  "auth_ca_file": "$TLS_DIR/ca.pem",
  "auth_installation_id": "$AUTH_ID",
  "audience": "linchpin:app:session",
  "service_credential_file": "$CRED_FILE",
  "expected_hostname": "$FIRM_HOST"
}
EOF
  sudo chmod 0644 "$CONF/linchpin-app.json.tmp"; sudo mv "$CONF/linchpin-app.json.tmp" "$CONF/linchpin-app.json"
fi
run_as "$BIN/auth-server" check-config --config "$CONF/auth.json"

# --- services ---------------------------------------------------------------
if ! id "$SERVICE_USER" >/dev/null 2>&1; then
  sudo useradd --system --home-dir "$DATA" --shell /usr/sbin/nologin "$SERVICE_USER"
fi
sudo chown -R "$SERVICE_USER" "$DATA" "$CONF"
sudo install -m 0644 "$ROOT/deploy/linux/linchpin-auth.service" /etc/systemd/system/
sudo install -m 0644 "$ROOT/deploy/linux/linchpin-app.service" /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now linchpin-auth linchpin-app

# --- front door -------------------------------------------------------------
if [ -z "${SKIP_SERVE:-}" ] && command -v tailscale >/dev/null 2>&1; then
  tailscale serve --bg --set-path / "http://127.0.0.1:$STAFF_PORT" \
    || echo "install: WARNING: root mount failed; run tailscale serve manually"
  tailscale serve --bg --set-path /app/ "http://127.0.0.1:$APP_PORT/app/" \
    || echo "install: WARNING: /app/ mount failed; run tailscale serve manually"
fi

echo "install: done. Verify:"
echo "  curl -si http://127.0.0.1:$APP_PORT/health"
echo "  tailscale serve status"
echo "  Open https://$FIRM_HOST and sign in with $ADMIN_EMAIL (email code)."
