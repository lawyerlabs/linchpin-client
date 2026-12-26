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
#   SMTP_PASS_FILE  absolute path to a private file holding only the password
#   SENDMAIL        absolute path to a sendmail-compatible executable (instead
#                   of SMTP)
#   MAIL_SETTING    auth or sign: the mail setting to keep, if an earlier
#                   installation has two different ones
#   SKIP_SERVE=1    leave Tailscale Serve configuration alone
#
# The layout is fixed: PREFIX=/opt/linchpin, DATA=/var/lib/linchpin,
# CONF=/etc/linchpin. Non-default values for those variables are rejected
# before any change is made; the systemd units use the same fixed paths.
# Existing configs and Auth state are preserved on repeat runs.
set -euo pipefail
umask 077

die() { echo "install: $*" >&2; exit 1; }

# Reject non-default layout overrides before sudo, builds or state changes,
# so an existing install is never silently written to a different location.
for override in PREFIX DATA CONF; do
  case "$override" in
    PREFIX) default=/opt/linchpin ;;
    DATA) default=/var/lib/linchpin ;;
    CONF) default=/etc/linchpin ;;
  esac
  if [ -n "${!override+x}" ] && [ "${!override}" != "$default" ]; then
    die "$override=${!override} is not supported: this installer only supports the default $override=$default layout (systemd units and paths are fixed). Unset $override or set it to $default and re-run; no changes were made."
  fi
done

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
BIN=/opt/linchpin/bin
DATA=/var/lib/linchpin
CONF=/etc/linchpin
TLS_DIR="$CONF/tls"
AUTH_PORT=8443
STAFF_PORT=8080
APP_PORT=7000
SERVICE_USER=linchpin
AUTH_ID_FILE="$CONF/auth-installation-id"
CRED_FILE="$DATA/auth/linchpin-app-credential.hex"
LEGACY_CRED_FILE="$CONF/linchpin-app-credential.hex"

need() { command -v "$1" >/dev/null 2>&1 || die "missing required command: $1"; }

for cmd in git openssl python3 sudo curl cc flock systemctl; do need "$cmd"; done
if [ "${SKIP_SERVE:-0}" != 1 ]; then need tailscale; fi
sudo -v
sudo install -d -m 0755 -o root -g root /run/linchpin-install
sudo touch /run/linchpin-install/lock
sudo chmod 0644 /run/linchpin-install/lock
exec {lock_fd}</run/linchpin-install/lock
flock -n "$lock_fd" || die "another Linchpin installer is running"
run_as() { sudo -u "$SERVICE_USER" "$@"; }

# --- inputs -----------------------------------------------------------------
ask() { # ask VAR prompt
  local var="$1" prompt="$2"
  local val="${!var:-}"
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
if sudo test -f "$CONF/auth.json"; then
  existing_host="$(sudo python3 -c 'import json, sys; from urllib.parse import urlsplit; print(urlsplit(json.load(open(sys.argv[1]))["server_address"]).hostname)' "$CONF/auth.json")"
  [ -z "${FIRM_HOST:-}" ] || [ "$FIRM_HOST" = "$existing_host" ] || die "hostname differs from the installed Auth config"
  FIRM_HOST="$existing_host"
fi
ask FIRM_HOST "Firm tailnet hostname"
[[ "$FIRM_HOST" =~ ^[a-zA-Z0-9-]+(\.[a-zA-Z0-9-]+){2,}$ ]] || die "FIRM_HOST must be a dotted hostname"
RP_ID="${FIRM_HOST#*.}"
if ! sudo test -s "$AUTH_ID_FILE" && ! sudo test -f "$DATA/auth/.bootstrapped"; then
  ask ADMIN_NAME "Admin display name"
  ask ADMIN_EMAIL "Admin email"
fi
if ! sudo test -f "$CONF/auth.json" && [ -z "${SENDMAIL:-}" ]; then
  ask SMTP_HOST "SMTP submission host"
  ask SMTP_FROM "SMTP envelope sender"
  if [ -n "${SMTP_USER:-}" ]; then
    [ -n "${SMTP_PASS_FILE:-}" ] || die "SMTP_USER set but SMTP_PASS_FILE is empty"
  fi
fi

# --- toolchain --------------------------------------------------------------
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
source "$ROOT/scripts/cargo-cache-env.sh"
cargo build --release --locked -p linchpin-auth-server -p linchpin-app

if ! id "$SERVICE_USER" >/dev/null 2>&1; then
  sudo useradd --system --user-group --home-dir "$DATA" --shell /usr/sbin/nologin "$SERVICE_USER"
fi
sudo install -d -m 0755 -o root -g root "$BIN" "$DATA" "$CONF" "$TLS_DIR"
sudo install -d -m 0700 -o "$SERVICE_USER" "$DATA/auth"
sudo install -d -m 0700 -o "$SERVICE_USER" "$DATA/mail"
sudo install -m 0755 "$CARGO_TARGET_DIR/release/auth-server" "$BIN/auth-server"
sudo install -m 0755 "$CARGO_TARGET_DIR/release/linchpin-app" "$BIN/linchpin-app"
stage="$(mktemp -d)"
trap 'rm -rf -- "$stage"' EXIT

# Auth's TLS certificate is the last file published. Partial or unreadable
# TLS state is an error, never a reason to regenerate: overwriting would
# replace the existing CA while configs still trust it.
tls_present=0; tls_complete=1
for tls_file in ca.pem ca-key.pem auth-cert.pem auth-key.pem; do
  if sudo test -e "$TLS_DIR/$tls_file"; then tls_present=1; fi
  # Read a byte: `test -r` of the Ubuntu 26.04 coreutils refuses root the key of Auth.
  [ -n "$(sudo head -c 1 "$TLS_DIR/$tls_file" 2>/dev/null)" ] || tls_complete=0
done
if [ "$tls_present" = 1 ] && [ "$tls_complete" != 1 ]; then
  die "partial or unreadable TLS state in $TLS_DIR: expected non-empty readable ca.pem, ca-key.pem, auth-cert.pem and auth-key.pem. The existing CA was left untouched; restore or remove the partial files manually and re-run."
fi
if [ "$tls_present" = 0 ]; then
  openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj /CN=linchpin-local-ca \
    -keyout "$stage/ca-key.pem" -out "$stage/ca.pem"
  openssl req -new -newkey rsa:2048 -nodes -subj "/CN=$FIRM_HOST" \
    -keyout "$stage/auth-key.pem" -out "$stage/auth.csr"
  printf 'subjectAltName=IP:127.0.0.1,DNS:%s\n' "$FIRM_HOST" > "$stage/auth.ext"
  openssl x509 -req -in "$stage/auth.csr" -CA "$stage/ca.pem" -CAkey "$stage/ca-key.pem" \
    -CAcreateserial -days 825 -extfile "$stage/auth.ext" -out "$stage/auth-cert.pem"
  sudo install -m 0600 "$stage/ca-key.pem" "$TLS_DIR/ca-key.pem"
  sudo install -m 0600 -o "$SERVICE_USER" "$stage/auth-key.pem" "$TLS_DIR/auth-key.pem"
  sudo install -m 0644 "$stage/ca.pem" "$TLS_DIR/ca.pem"
  sudo install -m 0644 "$stage/auth-cert.pem" "$TLS_DIR/auth-cert.pem.tmp"
  sudo mv -T "$TLS_DIR/auth-cert.pem.tmp" "$TLS_DIR/auth-cert.pem"
fi

# Fresh init commits both Auth identities together. Resume recovers the ID
# when the database was committed before the ID file was installed.
if ! sudo test -s "$AUTH_ID_FILE"; then
  if sudo test -f "$DATA/auth/.bootstrapped"; then
    result="$(run_as "$BIN/auth-server" installation init --data-dir "$DATA/auth")"
  else
    init_args=(--data-dir "$DATA/auth" --admin-email "$ADMIN_EMAIL" --admin-name "$ADMIN_NAME")
    if ! result="$(run_as "$BIN/auth-server" resume-init "${init_args[@]}" 2>/dev/null)"; then
      result="$(run_as "$BIN/auth-server" fresh-init "${init_args[@]}")"
    fi
  fi
  printf '%s\n' "$result" | sed -n 's/^auth installation id: //p' > "$stage/auth-id"
  [ -s "$stage/auth-id" ] || die "initialization produced no installation ID"
  sudo install -m 0644 "$stage/auth-id" "$AUTH_ID_FILE.tmp"
  sudo mv -T "$AUTH_ID_FILE.tmp" "$AUTH_ID_FILE"
fi
AUTH_ID="$(sudo cat "$AUTH_ID_FILE")"
# An app config is missing but a credential from the previous layout
# survives: minting a new one would silently orphan the old credential.
# Refuse instead and let the operator restore the config or move the file.
if ! sudo test -f "$CONF/linchpin-app.json" && ! sudo test -s "$CRED_FILE" && sudo test -s "$LEGACY_CRED_FILE"; then
  die "found a legacy app credential at $LEGACY_CRED_FILE but no $CONF/linchpin-app.json and no current credential at $CRED_FILE. Restore linchpin-app.json, or move the legacy credential to $CRED_FILE, then re-run; no new credential was minted, so the existing one was not orphaned."
fi
if ! sudo test -f "$CONF/linchpin-app.json" && ! sudo test -s "$CRED_FILE"; then
  credential_stage="$(run_as mktemp -d "$DATA/auth/credential.XXXXXXXX")"
  run_as "$BIN/auth-server" admission credential --data-dir "$DATA/auth" \
    --audience linchpin:app:session --product-installation-id "$AUTH_ID" --out "$credential_stage/app.hex"
  run_as mv -T "$credential_stage/app.hex" "$CRED_FILE"
  run_as rmdir "$credential_stage"
fi

# --- configs ----------------------------------------------------------------
write_config() {
  sudo install -m 0644 "$stage/$1" "$CONF/$1.tmp"
  if [ "$1" = auth.json ]; then
    run_as "$BIN/auth-server" check-config --config "$CONF/$1.tmp"
  fi
  sudo mv -T "$CONF/$1.tmp" "$CONF/$1"
}

# Auth and the app read one mail setting, in a folder that only the service user can open.
mail_setting() { # mail_setting ACTION [OPTION...]
  sudo python3 "$ROOT/deploy/linux/mail-setting.py" "$1" "$CONF" "$DATA/mail" "$SERVICE_USER" "$BIN/auth-server" "${@:2}"
}

if ! sudo test -f "$CONF/auth.json"; then
  if [ -z "${SENDMAIL:-}" ] && [ -n "${SMTP_USER:-}" ]; then
    [[ "$SMTP_PASS_FILE" = /* ]] && sudo test -f "$SMTP_PASS_FILE" ||
      die "SMTP_PASS_FILE must be an absolute path to a regular file"
  fi
  python3 - "${SENDMAIL:-}" "${SMTP_HOST:-}" "${SMTP_PORT:-587}" "${SMTP_FROM:-}" \
    "${SMTP_USER:-}" "${SMTP_PASS_FILE:-}" > "$stage/mail.json" <<'PYMAIL'
import json
import sys

sendmail, relay, port, sender, user, password_file = sys.argv[1:]
if sendmail:
    delivery = {"executable": sendmail}
else:
    smtp = {"host": relay, "port": int(port), "tls": "starttls", "from": sender}
    if user:
        smtp.update(username=user, password_file=password_file)
    delivery = {"smtp": smtp}
print(json.dumps(delivery))
PYMAIL
  mail_setting new < "$stage/mail.json"
  python3 - "$FIRM_HOST" "$RP_ID" "$TLS_DIR" "$DATA" "$AUTH_PORT" "$STAFF_PORT" > "$stage/auth.json" <<'PYCONFIG'
import json
import sys

host, rp_id, tls, data, auth_port, staff_port = sys.argv[1:]
print(json.dumps({
    "server_address": f"https://{host}",
    "rp_id": rp_id,
    "allowed_origins": [f"https://{host}"],
    "tls": "private_firm",
    "private_tls": {
        "certificate": f"{tls}/auth-cert.pem",
        "ca": f"{tls}/ca.pem",
        "key": f"{tls}/auth-key.pem",
    },
    "bind_address": f"127.0.0.1:{auth_port}",
    "staff_bind_address": f"127.0.0.1:{staff_port}",
    "data_directory": f"{data}/auth",
    "mail_file": f"{data}/mail/mail.json",
}, indent=2))
PYCONFIG
  write_config auth.json
fi
if ! sudo test -f "$CONF/linchpin-app.json"; then
  cat > "$stage/linchpin-app.json" <<EOF
{
  "listen": "127.0.0.1:$APP_PORT",
  "auth_origin": "https://127.0.0.1:$AUTH_PORT",
  "auth_ca_file": "$TLS_DIR/ca.pem",
  "auth_installation_id": "$AUTH_ID",
  "audience": "linchpin:app:session",
  "service_credential_file": "$CRED_FILE",
  "expected_hostname": "$FIRM_HOST",
  "mail_file": "$DATA/mail/mail.json"
}
EOF
  write_config linchpin-app.json
fi
mail_setting move ${MAIL_SETTING:+--use "$MAIL_SETTING"}
run_as "$BIN/auth-server" check-config --config "$CONF/auth.json"

# --- services ---------------------------------------------------------------
sudo install -m 0644 "$ROOT/deploy/linux/linchpin-auth.service" /etc/systemd/system/
sudo install -m 0644 "$ROOT/deploy/linux/linchpin-app.service" /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable linchpin-auth linchpin-app
sudo systemctl restart linchpin-auth linchpin-app

probe() {
  curl --fail --silent --show-error --output /dev/null --max-time 10 \
    --retry 5 --retry-connrefused --retry-delay 1 "$@"
}
probe "http://127.0.0.1:$APP_PORT/health"
probe "http://127.0.0.1:$STAFF_PORT/login"
probe --cacert "$TLS_DIR/ca.pem" "https://127.0.0.1:$AUTH_PORT/login"
systemctl is-active linchpin-auth linchpin-app

if [ "${SKIP_SERVE:-0}" = 1 ]; then
  echo "Local services verified. Browser routing still needs verification."
else
  sudo env LINCHPIN_APP_PORT="$APP_PORT" AUTH_PORT="$STAFF_PORT" sh "$ROOT/deploy/app/tailscale-serve.sh"
  sudo tailscale serve status
  probe "https://$FIRM_HOST/login"
  app_status="$(curl --silent --show-error --output /dev/null --write-out '%{http_code}' \
    --max-time 10 "https://$FIRM_HOST/app/")"
  [ "$app_status" = 401 ] || die "expected the signed-out app at /app/, got HTTP $app_status"
  echo "Staff routes verified at https://$FIRM_HOST. Verify email delivery and sign-in in the browser."
fi
