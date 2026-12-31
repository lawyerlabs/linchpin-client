#!/bin/sh
# Sets up Linchpin and starts it. Run it in your own terminal: sh setup.sh
# It runs on the computer and not in a container, because Docker makes the networks before a container starts.
set -eu

stop() {
    printf '\n%s\n' "$*" >&2
    exit 1
}

# The last value of a setting in .env, without quotes or the line end of Windows.
setting() {
    awk -v name="$1" '
        { sub(/\r$/, "") }
        $0 ~ "^[ \t]*(export[ \t]+)?" name "[ \t]*=" {
            sub(/^[^=]*=[ \t]*/, ""); sub(/[ \t]+#.*$/, ""); sub(/[ \t]+$/, ""); gsub(/^["\047]|["\047]$/, ""); value = $0
        }
        END { print value }' .env
}

# Print the first free range: the one in use now, or else another private one. The input has one occupied network
# on each line. Print nothing if no range is free.
free_range() {
    awk -v current="$1" '
        function number(address, part) {
            split(address, part, ".")
            return ((part[1] * 256 + part[2]) * 256 + part[3]) * 256 + part[4]
        }
        function free(range, start, i, size) {
            # A person can write any text in .env.
            if (split(range, part, ".") != 3 || range !~ /^[0-9]+\.[0-9]+\.[0-9]+$/) return 0
            if (part[1] > 255 || part[2] > 255 || part[3] > 255) return 0
            start = number(range ".0")
            for (i = 1; i <= count; i++) {
                # Two networks overlap if they are equal at the length of the shorter prefix.
                size = 2 ^ (32 - (bits[i] < 24 ? bits[i] : 24))
                if (int(start / size) == int(first[i] / size)) return 0
            }
            return 1
        }
        function offer(range) {
            if (!found && free(range)) { print range; found = 1 }
        }
        {
            # A route can start with its type, for example "unreachable 10.0.0.0/8".
            network = ($1 ~ /^[0-9]/) ? $1 : $2
            if (network !~ /^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+(\/[0-9]+)?$/) next
            length_given = split(network, parts, "/")
            prefix = length_given == 2 ? parts[2] + 0 : 32
            # A default route, or one of the two halves that a VPN uses in its place.
            if (prefix < 2) next
            first[++count] = number(parts[1]); bits[count] = prefix
        }
        END {
            offer(current)
            for (i = 197; i < 255; i++) offer("10." i ".7")
            for (i = 31; i > 15; i--) offer("172." i ".7")
            for (i = 254; i > 1; i--) offer("192.168." i)
        }'
}

# Replace NAME=VALUE pairs in .env. Keep each other line and the mode of the file. A stop leaves the old file or the new one.
save() {
    new=.env.new.$$
    trap 'rm -f "$new"' EXIT
    cp -p .env "$new"
    awk -v pairs="$*" '
        BEGIN {
            total = split(pairs, pair, " ")
            for (i = 1; i <= total; i++) { name[i] = pair[i]; sub(/=.*/, "", name[i]) }
        }
        {
            for (i = 1; i <= total; i++)
                if ($0 ~ "^[ \t]*(export[ \t]+)?" name[i] "[ \t]*=") { print pair[i]; seen[i] = 1; next }
            print
        }
        END { for (i = 1; i <= total; i++) if (!seen[i]) print pair[i] }' .env >"$new"
    cmp -s .env "$new" || mv -f "$new" .env
    rm -f "$new"
    trap - EXIT
}

CDPATH= cd -- "$(dirname -- "$0")"

release=
case $# in
    0) [ ! -e release.json ] || stop 'For a signed bundle, run: sh setup.sh --signed RELEASE_NAME' ;;
    2) [ "$1" = --signed ] && [ -n "$2" ] || stop 'Usage: sh setup.sh [--signed RELEASE_NAME]'
       release=$2 ;;
    *) stop 'Usage: sh setup.sh [--signed RELEASE_NAME]' ;;
esac

uid=$(id -u)
[ "$uid" != 0 ] || stop 'Do not run this script as root or with "sudo". Run it as your own user: sh setup.sh
If Docker refuses your user, see "Docker asks for permission" in the instructions.'
[ -f .env ] || stop 'The file .env is not in this folder. Do the first step of the instructions again.'
[ "$(ls -nd . | awk '{ print $3 }')" = "$uid" ] || stop 'This folder belongs to another user. Unzip the download as your own user, in your home folder.'

command -v docker >/dev/null 2>&1 || stop 'Docker is not installed. Install it, then run this script again:
  https://docs.docker.com/engine/install/'
if ! problem=$(docker info 2>&1 >/dev/null); then
    case $problem in
    *"permission denied"*) stop 'Docker refuses your user. See "Docker asks for permission" in the instructions.' ;;
    *) stop 'Docker does not answer. Start Docker, then run this script again.' ;;
    esac
fi
compose=$(docker compose version --short 2>/dev/null) || stop 'Docker Compose is not installed. Install it, then run this script again:
  https://docs.docker.com/compose/install/'
printf '%s\n' "$compose" | awk -F '[^0-9]+' '
    { sub(/^[^0-9]*/, ""); if ($0 != "" && ($1 * 1000 + $2) * 1000 + $3 < 2024004) exit 1 }' ||
    stop "Docker Compose $compose is too old. Install version 2.24.4 or newer."

if [ -n "$release" ]; then
    [ "$(uname -s):$(uname -m)" = Linux:x86_64 ] || stop 'This bundle requires Linux x86-64.'
    engine=$(docker version --format '{{.Server.Version}}') || stop 'Could not read the Docker Engine version.'
    case ${engine%%.*} in
        ''|*[!0-9]*) stop 'Could not read the Docker Engine version.' ;;
    esac
    [ "${engine%%.*}" -ge 29 ] || stop 'The signed bundle requires Docker Engine 29 or newer.'
    driver=$(docker info --format '{{range .DriverStatus}}{{if eq (index . 0) "driver-type"}}{{index . 1}}{{end}}{{end}}')
    [ "$driver" = io.containerd.snapshotter.v1 ] || stop 'Enable the Docker containerd image store before installing.'
    if env | grep -qE '^(COMPOSE_[A-Z_]+|LINCHPIN_[A-Z_]+|AUTH_HOST_PORT|APP_HOST_PORT|TS_HOSTNAME)='; then
        stop 'Run signed setup without shell overrides for Linchpin or Compose. Set firm options in .env.'
    fi
    ./linchpin-stack show release.json || stop 'The release could not be verified.'
    retry="sh setup.sh --signed $release"
else
    retry='sh setup.sh'
fi

# A variable of the terminal would replace the value in .env.
unset RUN_UID RUN_GID SHARE_NETWORK

project=${COMPOSE_PROJECT_NAME:-$(setting COMPOSE_PROJECT_NAME)}
[ -n "$project" ] || stop 'COMPOSE_PROJECT_NAME is not in the file .env. Do the first step of the instructions again.'
if [ -n "$release" ]; then
    containers=$(docker ps --all --quiet --filter "label=com.docker.compose.project=$project")
    if [ -n "$containers" ]; then
        # Docker emits one whitespace-free container ID per line.
        # shellcheck disable=SC2086
        owners=$(docker inspect --format '{{index .Config.Labels "com.docker.compose.project.working_dir"}}' $containers | sort -u)
        [ "$owners" = "$(pwd -P)" ] || stop "Compose project $project belongs to another folder. Choose a unique COMPOSE_PROJECT_NAME in .env."
    fi
fi
mkdir -p data backups
networks=$(docker network ls -q --filter "label=com.docker.compose.project=$project")
# A folder that this user cannot read has data of a service, so "find" must also succeed.
if [ -z "$networks" ] && files=$(find data/ ! -type d 2>/dev/null) && [ -z "$files" ]; then
    # The networks of this installation do not exist yet. Only now can its range change.
    all=$(docker network ls -q)
    # shellcheck disable=SC2086 # One argument for each network.
    occupied=$(docker network inspect --format '{{range .IPAM.Config}}{{println .Subnet}}{{end}}' $all) ||
        stop 'Setup could not read the networks of Docker. Run this script again.'
    # A Mac does not have this command. Then only the networks of Docker count.
    routes=$(ip -4 route show table all 2>/dev/null) || routes=
    current=$(setting SHARE_NETWORK)
    current=${current:-10.197.7}
    range=$(printf '%s\n' "$occupied" "$routes" | free_range "$current")
    [ -n "$range" ] || stop 'Setup found no free network range on this computer. Ask Linchpin for help. Nothing was changed.'
    save "RUN_UID=$uid" "RUN_GID=$(id -g)" "SHARE_NETWORK=$range"
    [ "$range" = "$current" ] || echo "The network range $current.0/24 is not free. Linchpin uses $range.0/24."
elif [ "$(setting RUN_UID)" != "$uid" ]; then
    save "RUN_UID=$uid" "RUN_GID=$(id -g)"
fi

if [ -n "$release" ]; then
    ./linchpin-stack prepare . release.json --approve "$release"
fi
docker compose run --rm -e LINCHPIN_SETUP_SCRIPT=on init || stop 'Setup did not finish, and this script did not start Linchpin. Read the message above.
'"Then run this script again: $retry"
echo
if [ -n "$release" ]; then
    ./linchpin-stack install . release.json --approve "$release"
    ./linchpin-stack check .
else
    docker compose up -d || stop 'Setup is complete, but Linchpin did not start. Read the message above. Then run: docker compose up -d'
fi
printf '\n%s\n' 'Linchpin is started. If setup printed a sign-in link above, open it now.'
