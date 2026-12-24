#!/usr/bin/env python3
"""PROTOTYPE. Compares go.json and rust.json. Prints every difference; msg fields are information only."""
import json
cases = json.load(open("cases.json")); go = json.load(open("go.json")); rs = json.load(open("rust.json"))
strip = lambda r: {k: v for k, v in r.items() if k != "msg"}
steps = diffs = 0
for c in cases:
    g, r = go[c["name"]], rs[c["name"]]
    assert len(g) == len(r) == len(c["steps"]), c["name"]
    bad = [i for i in range(len(g)) if strip(g[i]) != strip(r[i])]
    steps += len(g); diffs += len(bad)
    print(f"{'DIFF' if bad else 'same'}  {c['name']}: {len(g)} steps, {len(bad)} differ")
    for i in bad[:12]:
        st = json.dumps(c["steps"][i], ensure_ascii=False)
        print(f"   {st[:230]}\n     go:   {json.dumps(g[i], ensure_ascii=False)[:420]}\n     rust: {json.dumps(r[i], ensure_ascii=False)[:420]}")
    lost = {n: sorted({e for i, s in enumerate(c['steps']) if s['op'] == 'race' for e in x[i]['msg']}) for n, x in (("go", g), ("rust", r))}
    if any(s["op"] == "race" for s in c["steps"]): print("   errors seen by race losers:", lost, "| all races passed:", {n: all(x[i]["ok"] for i, s in enumerate(c["steps"]) if s["op"] == "race") for n, x in (("go", g), ("rust", r))})
print(f"{steps} steps, {diffs} differ")
