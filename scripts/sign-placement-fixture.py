#!/usr/bin/env python3
"""Original synthetic signing-service wire fixture, MIT OR Apache-2.0.

Generate with: python3 scripts/sign-placement-fixture.py
The Rust contract test derives matching positions from the two-page PDF geometry;
the Go real-handler/stub-provider test consumes this shared wire fixture.
"""
import json
from pathlib import Path

fields = [
    dict(recipient=0, type="signature", page=1, x=10, y=20, width=30, height=10),
    dict(recipient=1, type="initials", page=2, x=10, y=20, width=30, height=10),
    dict(recipient=1, type="date", page=2, x=33.34, y=50, width=66.66, height=10),
]
root = Path(__file__).resolve().parents[1]
(root / "linchpin/contracts/sign/native-placement-fields.json").write_text(json.dumps(fields, indent=2) + "\n")
