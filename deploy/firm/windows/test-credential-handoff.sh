#!/bin/sh
# Opt-in fixture test. Requires Docker; uses only synthetic values.
set -eu
umask 077
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
image=local/linchpin-credential-handoff:test
volume=linchpin-credential-handoff-$$
container=linchpin-credential-import-$$
work=$(mktemp -d "${TMPDIR:-/tmp}/linchpin-credential-test.XXXXXXXX")
trap 'docker rm -f "$container" >/dev/null 2>&1 || true; docker volume rm -f "$volume" >/dev/null 2>&1 || true; rm -rf "$work"' EXIT
docker build --quiet --tag "$image" --file "$here/wslc-fixture.Dockerfile" "$here" >/dev/null
docker volume create "$volume" >/dev/null
deployment=123e4567-e89b-42d3-a456-426614174000
origin=https://licence.example.invalid
sign=lps_11111111111111111111111111111111
share=lps_22222222222222222222222222222222
marker=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaA
other=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbA
output=$work/output
run() {
    docker run --rm --volume "$volume:/fixture" "$image" "$@"
}
import() {
    value=$1
    shift
    : >"$output"
    if printf '%s' "$value" | docker run --interactive --rm --volume "$volume:/fixture" "$image" licence "$@" >"$output" 2>&1; then
        result=0
    else
        result=$?
    fi
    ! grep -Eq "$marker|$other" "$output"
    return "$result"
}
shell() {
    docker run --rm --volume "$volume:/fixture" --entrypoint /bin/sh "$image" -c "$1"
}
check_original() {
    printf '%s' "$marker" | docker run --interactive --rm --volume "$volume:/fixture" --entrypoint /bin/sh "$image" -c 'cmp -s - /fixture/firm.credential'
}

if import "$marker" "$deployment" "$origin"; then
    echo 'missing web.json unexpectedly accepted' >&2
    exit 1
fi
shell '[ ! -e /fixture/firm.credential ]'
run web lpa_11111111111111111111111111111111 staff.example.invalid "$deployment" "$origin" "$sign" "$share"
shell 'grep -Fq '"'"'"plan":{"sign_origin"'"'"' /fixture/web.json && grep -Fq '"'"'"licence":{"origin"'"'"' /fixture/web.json'
if import "$marker" "$deployment" https://other.example.invalid; then
    echo 'mismatched web.json unexpectedly accepted' >&2
    exit 1
fi
shell '[ ! -e /fixture/firm.credential ]'
shell 'cp /fixture/web.json /fixture/web.saved && sed -i '\''s/"licence":/"other":/'\'' /fixture/web.json'
if import "$marker" "$deployment" "$origin"; then
    echo 'licence JSON in an unrelated field unexpectedly accepted' >&2
    exit 1
fi
shell '[ ! -e /fixture/firm.credential ] && mv /fixture/web.saved /fixture/web.json'
docker create --interactive --name "$container" --volume "$volume:/fixture" "$image" licence "$deployment" "$origin" >/dev/null
[ "$(docker inspect --format '{{.Config.OpenStdin}}' "$container")" = true ]
: >"$output"
printf '%s' "$marker" | docker start --attach --interactive "$container" >"$output" 2>&1
! grep -Eq "$marker|$other" "$output"
docker rm "$container" >/dev/null
shell '[ "$(stat -c %a:%u:%g /fixture/firm.credential)" = 600:10001:10001 ]'
check_original
import "$marker
" "$deployment" "$origin"
check_original
if import "$other" "$deployment" "$origin"; then
    echo 'different credential unexpectedly replaced the original' >&2
    exit 1
fi
check_original
noncanonical=${marker%A}B
for malformed in short "${marker}AA" "$noncanonical" "${marker}

"; do
    if import "$malformed" "$deployment" "$origin"; then
        echo 'malformed credential unexpectedly accepted' >&2
        exit 1
    fi
    check_original
done
shell 'chmod 0644 /fixture/firm.credential'
if import "$marker" "$deployment" "$origin"; then
    echo 'unsafe existing credential permissions unexpectedly accepted' >&2
    exit 1
fi
check_original
echo 'PASS: credential import is private, create-only, retry-safe, bound to Web config, and marker-free.'
