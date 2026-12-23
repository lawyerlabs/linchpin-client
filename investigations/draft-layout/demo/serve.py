#!/usr/bin/env python3
"""Test page: the editor embedded between two app columns, with a field panel and Apply.

Usage: DRAFT_LAYOUT_BIN=<path> python3 serve.py <port> <linchpinDocs dist/web>
Listens on 127.0.0.1 only. Stores nothing: each request uses its own temporary folder.
Test code only. Not the Draft service.
"""
import base64
import gzip
import http.server
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
FIXTURES = HERE.parent / "fixtures"
BIN = os.environ["DRAFT_LAYOUT_BIN"]
PORT, DIST = int(sys.argv[1]), Path(sys.argv[2]).resolve()
CSP = ("default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self'; "
       "frame-ancestors 'none'; base-uri 'none'; form-action 'self'")
MAX_BODY = 15 * 1024 * 1024
TYPES = {".html": "text/html; charset=utf-8", ".js": "text/javascript", ".css": "text/css",
         ".json": "application/json", ".wasm": "application/wasm"}


def one(pattern):
    found = sorted(p.name for p in DIST.glob(pattern))
    if len(found) != 1:
        sys.exit(f"expected one {pattern} in {DIST}, found {found}")
    return found[0]


JS, WASM = one("wordcraft-web-*.js"), one("wordcraft-web-*_bg.wasm")
FILES = {"/": HERE / "index.html", "/demo.js": HERE / "demo.js", "/demo.css": HERE / "demo.css",
         "/fields.json": FIXTURES / "fields-1.json",
         "/browser-tokens.css": HERE.parents[2] / "assets" / "browser-tokens.css"}
FILES |= {f"/{p.relative_to(DIST).as_posix()}": p for p in DIST.rglob("*") if p.is_file() and p.name != "index.html"}
PACKED = {}


def packed(path):
    if path not in PACKED:
        data = path.read_bytes()
        PACKED[path] = gzip.compress(data, 5)
    return PACKED[path]


def run(command, body):
    """Run build or apply. Returns (status, reply)."""
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        (tmp / "new.json").write_text(json.dumps(body["fields"]))
        if command == "build":
            args = ["build", FIXTURES / "content.json", tmp / "new.json", tmp / "out.docx"]
        else:
            (tmp / "in.docx").write_bytes(base64.b64decode(body["docx"], validate=True))
            (tmp / "saved.json").write_text(json.dumps(body["saved"]))
            args = ["apply", tmp / "in.docx", tmp / "saved.json", tmp / "new.json", tmp / "out.docx"]
        done = subprocess.run([BIN, *map(str, args)], capture_output=True, text=True, timeout=20)
        if done.returncode:
            return 422, {"error": done.stderr.strip().removeprefix("error: ")[:400]}
        return 200, {"docx": base64.b64encode((tmp / "out.docx").read_bytes()).decode()}


class Handler(http.server.BaseHTTPRequestHandler):
    def reply(self, status, data, kind, extra=()):
        self.send_response(status)
        for name, value in (("Content-Type", kind), ("Content-Length", str(len(data))),
                            ("Content-Security-Policy", CSP), ("X-Content-Type-Options", "nosniff"), *extra):
            self.send_header(name, value)
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        path = self.path.split("?", 1)[0]
        if path == "/assets.json":
            return self.reply(200, json.dumps({"js": JS, "wasm": WASM}).encode(), TYPES[".json"])
        file = FILES.get(path)
        if not file:
            return self.reply(404, b"Not found", "text/plain")
        kind = TYPES.get(file.suffix, "application/octet-stream")
        cache = "max-age=31536000, immutable" if file.is_relative_to(DIST) else "no-store"
        self.reply(200, packed(file), kind, (("Content-Encoding", "gzip"), ("Cache-Control", cache)))

    def do_POST(self):
        size = int(self.headers.get("Content-Length") or 0)
        if self.path not in ("/build", "/apply") or not 0 < size <= MAX_BODY:
            return self.reply(400, b'{"error":"bad request"}', TYPES[".json"])
        try:
            status, answer = run(self.path[1:], json.loads(self.rfile.read(size)))
        except (ValueError, KeyError, TypeError, subprocess.TimeoutExpired) as e:
            status, answer = 400, {"error": f"bad request: {type(e).__name__}"}
        self.reply(status, json.dumps(answer).encode(), TYPES[".json"], (("Cache-Control", "no-store"),))

    def log_message(self, *args):
        pass


packed(DIST / WASM)
http.server.ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
