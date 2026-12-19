#!/usr/bin/env python3
"""Score ocr-spike JSON output against the ground-truth expected files.

Reads every fixtures/out/*.json that is not an *.expected.json, pairs it with the
expected file whose stem is the part before the first "-", and prints one markdown
table. Reports: share of expected kv values found verbatim in the joined region
text; exact-match rate for amounts and for dates; and, for the table, whether one
was detected, detected rows x cols vs expected, and cell exact-match %.
"""
import glob
import json
import os
import re

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "out")


def norm(s) -> str:
    return re.sub(r"\s+", " ", str(s)).strip()


def page_text(doc) -> str:
    parts = []
    for page in doc.get("pages", []):
        for r in page.get("regions", []):
            parts.append(r.get("text", ""))
    return norm(" ".join(parts))


def best_table(doc):
    tables = [t.get("rows", []) for p in doc.get("pages", []) for t in p.get("tables", [])]
    if not tables:
        return None
    return max(tables, key=lambda rows: sum(len(r) for r in rows))


def pct(n, d) -> float:
    return 0.0 if d == 0 else 100.0 * n / d


def score(output_path: str, expected_path: str) -> dict:
    doc = json.load(open(output_path, encoding="utf-8"))
    exp = json.load(open(expected_path, encoding="utf-8"))
    text = page_text(doc)

    kv = list(exp.get("kv", {}).values())
    amts = exp.get("amounts", [])
    dates = exp.get("dates", [])

    exp_tab = exp.get("table", [])
    exp_dims = (len(exp_tab), len(exp_tab[0]) if exp_tab else 0)
    tab = best_table(doc)
    if tab is None:
        detected, got, cells = "n", "0x0", "--"
    else:
        detected = "y"
        got_dims = (len(tab), max((len(r) for r in tab), default=0))
        got = f"{got_dims[0]}x{got_dims[1]}"
        if got_dims == exp_dims and exp_tab:
            total = exp_dims[0] * exp_dims[1]
            match = sum(
                1
                for i in range(exp_dims[0])
                for j in range(exp_dims[1])
                if norm(exp_tab[i][j]) == norm(tab[i][j])
            )
            cells = f"{pct(match, total):.0f}%"
        else:
            cells = "n/a"

    return {
        "fixture": os.path.basename(output_path),
        "kv": f"{pct(sum(1 for v in kv if norm(v) in text), len(kv)):.0f}%",
        "amounts": f"{pct(sum(1 for a in amts if a in text), len(amts)):.0f}%",
        "dates": f"{pct(sum(1 for d in dates if d in text), len(dates)):.0f}%",
        "table": detected,
        "dims": f"{got}/{exp_dims[0]}x{exp_dims[1]}",
        "cells": cells,
    }


def main() -> None:
    outputs = sorted(
        p for p in glob.glob(os.path.join(OUT, "*.json")) if not p.endswith(".expected.json")
    )
    rows = []
    for outp in outputs:
        stem = os.path.basename(outp).split("-")[0]
        expected = os.path.join(OUT, f"{stem}.expected.json")
        if os.path.exists(expected):
            rows.append(score(outp, expected))
        else:
            rows.append(
                {"fixture": os.path.basename(outp), "kv": "?",
                 "amounts": "?", "dates": "?", "table": "?", "dims": "?",
                 "cells": "?"}
            )
    cols = [
        ("fixture", "Fixture"), ("kv", "kv"), ("amounts", "amounts"),
        ("dates", "dates"), ("table", "table"), ("dims", "dims got/exp"),
        ("cells", "cells"),
    ]
    print("| " + " | ".join(h for _, h in cols) + " |")
    print("|" + "|".join("---" for _ in cols) + "|")
    for r in rows:
        print("| " + " | ".join(str(r[k]) for k, _ in cols) + " |")


if __name__ == "__main__":
    main()
