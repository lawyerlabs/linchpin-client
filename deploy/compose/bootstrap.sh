#!/bin/sh
set -eu
umask 077

auth=/opt/linchpin/bin/auth-server
state=/instance/state
app=/instance/app
id_file="$app/auth-installation-id"
credential="$app/app.credential"
pending="$credential.pending"

fail() { printf '%s\n' "Linchpin setup: $*" >&2; exit 1; }

# Keep the lock outside the empty directory required by Auth fresh-init.
exec 9>"$app/.setup.lock"
flock -n 9 || fail "another setup is running"

if [ -f "$id_file" ]; then
  installation_id="$(cat "$id_file")"
else
  : "${ADMIN_EMAIL:?set ADMIN_EMAIL for Auth initialization or recovery}"
  : "${ADMIN_NAME:?set ADMIN_NAME for Auth initialization or recovery}"
  existing="$(find "$state" -mindepth 1 -maxdepth 1 -print -quit)"
  if [ -z "$existing" ]; then
    operation=fresh-init
  else
    operation=resume-init
  fi
  result="$("$auth" "$operation" --data-dir "$state" \
    --admin-email "$ADMIN_EMAIL" --admin-name "$ADMIN_NAME")" ||
    fail "Auth initialization or recovery failed. Preserve the state for diagnosis."
  installation_id="$(printf '%s\n' "$result" | sed -n 's/^auth installation id: //p')"
fi

[ "${#installation_id}" -eq 36 ] &&
  printf '%s\n' "$installation_id" | grep -Eq '^lpa_[0-9a-f]{32}$' ||
  fail "invalid Auth installation ID"
[ -s "$state/auth.db" ] || fail "Auth database is missing"

if [ ! -f "$id_file" ]; then
  printf '%s\n' "$installation_id" > "$id_file.tmp"
  mv "$id_file.tmp" "$id_file"
fi

if [ ! -f "$credential" ]; then
  if [ ! -e "$pending" ]; then
    "$auth" admission credential --data-dir "$state" \
      --audience linchpin:app:session --product-installation-id "$installation_id" \
      --out "$pending" > /dev/null
  fi
  [ "$(wc -c < "$pending")" -eq 64 ] && grep -Eq '^[0-9a-f]{64}$' "$pending" ||
    fail "incomplete pending app credential. Preserve the state for diagnosis."
  mv "$pending" "$credential"
fi
[ "$(wc -c < "$credential")" -eq 64 ] && grep -Eq '^[0-9a-f]{64}$' "$credential" ||
  fail "invalid existing app credential"

printf 'auth installation id: %s\n' "$installation_id"
