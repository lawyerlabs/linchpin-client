#!/usr/bin/env bash
# Check that each program in the images can load. Usage: check-image-programs.sh IMAGE...
set -euo pipefail
for image in "$@"; do
  entry="$(docker image inspect --format '{{index .Config.Entrypoint 0}}' "$image")"
  # init starts Python, which then runs other programs of the image.
  others="$(docker run --rm --network none --read-only --entrypoint /bin/sh "$image" -c \
    'for file in /opt/linchpin/bin/*; do if [ -f "$file" ]; then echo "$file"; fi; done')"
  for program in $(printf '%s\n' "$entry" "$others" | sort -u); do
    code=0
    out="$(docker run --rm --network none --read-only --entrypoint ldd "$image" "$program" 2>&1)" || code=$?
    printf '%s\n%s\n' "$image: $program" "$out"
    if grep -q 'not found\|No such file' <<< "$out"; then exit 1; fi
    if [ "$code" = 0 ]; then continue; fi
    # A static program has no libraries to check. Docker gives 125 to 127 if it cannot start.
    if ! grep -q 'not a dynamic executable' <<< "$out"; then exit 1; fi
    code=0
    timeout 30 docker run --rm --network none --read-only --entrypoint "$program" "$image" || code=$?
    if [ "$code" -ge 124 ]; then exit 1; fi
  done
done
