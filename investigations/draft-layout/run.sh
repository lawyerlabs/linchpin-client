#!/usr/bin/env bash
# Layout and Apply test (lawyerlabs/linchpin-ops#101). One command, about two minutes.
# Usage: LINCHPIN_DOCS=<linchpinDocs checkout with dist/web built> PLAYWRIGHT_MODULE=<path> ./run.sh <out-dir>
# Exit 0 only if Apply is safe and every editor lock held. A lock that gave way is listed as LOCK-GAP.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=$(mkdir -p "$1" && cd "$1" && pwd)
docs=${LINCHPIN_DOCS:?set LINCHPIN_DOCS}
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$HOME/.cache/linchpin-draft-layout/target}
cd "$here"
cargo fmt --check
cargo clippy -j6 --all-targets --locked -- -D warnings
cargo test -j6 --locked
cargo build -j6 --locked
export DRAFT_LAYOUT_BIN=$CARGO_TARGET_DIR/debug/draft-layout
bin=$DRAFT_LAYOUT_BIN old=fixtures/fields-1.json new=fixtures/fields-2.json
rm -f "$out"/{1-built,2-edited,3-applied}.* "$out"/attack-* "$out"/*.log
"$bin" build fixtures/content.json $old "$out/1-built.docx"

free_port() { python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])'; }
port=$(free_port)
base=http://127.0.0.1:$port
python3 "$docs/linchpin/web/smoke/serve.py" "$port" "$docs/dist/web" "$out/1-built.docx" >"$out/server.log" 2>&1 &
servers=($!)
trap 'kill "${servers[@]}" 2>/dev/null || true' EXIT
until curl -sf "$base/fixture.docx" -o /dev/null; do sleep 0.2; done

pids=()
SHARD=edit node browser/edit.cjs "$base" /fixture.docx "$out/2-edited.docx" "$out/2-edited.json" >"$out/edit.log" 2>&1 & pids+=($!)
for i in 0 1 2; do
  SHARD=$i/3 node browser/edit.cjs "$base" /fixture.docx "$out/attack-$i.docx" "$out/attack-$i.json" >"$out/attack-$i.log" 2>&1 & pids+=($!)
done
fail=0
for p in "${pids[@]}"; do wait "$p" || fail=1; done
grep -h . "$out"/edit.log "$out"/attack-?.log | grep -vE '^SUMMARY' | sed 's/^FAIL - \(.*blocked=false\)/LOCK-GAP - \1/' | sort -u
[ $fail = 0 ] || { echo "FAIL - a browser run failed"; exit 1; }

"$bin" apply "$out/2-edited.docx" $old $new "$out/3-applied.docx"
"$bin" compare "$out/2-edited.docx" "$out/3-applied.docx"

# Apply on each file whose lock gave way: refused, or the staff text is identical and the part is restored.
for f in "$out"/attack-*.broken-*.docx; do
  [ -e "$f" ] || continue
  name=${f##*broken-}; name=${name%.docx}
  if why=$("$bin" apply "$f" $old $old "$out/attack-applied.docx" 2>&1); then
    "$bin" compare "$f" "$out/attack-applied.docx" >/dev/null || { echo "FAIL - $name: Apply lost text"; exit 1; }
    if [ "$("$bin" locked "$out/attack-applied.docx")" = "$("$bin" locked "$out/1-built.docx")" ]; then echo "ok - $name: Apply restored the locked part"
    else echo "FAIL - $name: Apply left a changed part"; exit 1; fi
    rm -f "$out/attack-applied.docx"
  else
    echo "ok - $name: refused ($why)"
  fi
done

# The editor embedded in a page with app columns on both sides, together with the PDF exports.
demo_port=$(free_port)
python3 demo/serve.py "$demo_port" "$docs/dist/web" >"$out/demo.log" 2>&1 & servers+=($!)
until curl -sf "http://127.0.0.1:$demo_port/" -o /dev/null; do sleep 0.2; done
pids=()
node browser/embed.cjs "http://127.0.0.1:$demo_port" "$out/embedded.png" & pids+=($!)
for f in 1-built 2-edited 3-applied; do node browser/export.cjs "$base" "$out/$f.docx" "$out/$f.pdf" & pids+=($!); done
for p in "${pids[@]}"; do wait "$p"; done
for f in 1-built 2-edited 3-applied; do
  sizes=$(python3 -c '
import re, sys
boxes = re.findall(rb"/MediaBox ?\[0 0 (\S+) (\S+?)\]", open(sys.argv[1], "rb").read())
print(*("landscape" if float(w) > float(h) else "portrait" for w, h in boxes))' "$out/$f.pdf")
  echo "$f pages: $sizes"
  [[ "$sizes" =~ ^portrait(\ portrait)*\ landscape$ ]] || { echo "FAIL - $f: the backsheet is not on one landscape page"; exit 1; }
done
if grep -qs '^FAIL - .*blocked=false' "$out"/attack-?.log; then
  echo "FAIL - Apply is safe, but the editor changed locked content. See the LOCK-GAP lines."; exit 1
fi
echo "PASSED - Apply is safe and every editor lock held."
