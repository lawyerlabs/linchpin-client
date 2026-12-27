#!/usr/bin/env python3
"""Synthetic CLI -> real WASM browser -> sender receipt acceptance.

Requires Playwright, Chromium and axe-core as external test tools. Never contacts
a firm service. Tokens, codes and link fragments live only in temporary storage.
Screenshots are paired with accessibility snapshots. This is browser automation,
not a human screen-reader or physical low-end phone qualification.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import socket
import sqlite3
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
import uuid

from playwright.sync_api import sync_playwright


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", required=True, type=Path)
    parser.add_argument("--viewer-dir", required=True, type=Path)
    parser.add_argument("--chromium", required=True)
    parser.add_argument("--axe", required=True, type=Path)
    parser.add_argument("--evidence", required=True, type=Path)
    args = parser.parse_args()
    args.evidence.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="share-browser-") as temporary:
        root = Path(temporary)
        env = dict(os.environ, LINCHPIN_SHARE_CREDENTIALS=str(root / "device.json"))

        def command(binary, *words, input=None, pass_fds=()):
            result = subprocess.run([str(args.bin_dir / binary), *map(str, words)], input=input,
                                    text=True, env=env, capture_output=True, timeout=90, pass_fds=pass_fds)
            if result.returncode:
                # Do not dump stdout: a successful share can contain a secret link.
                raise AssertionError(f"{binary} failed with exit {result.returncode}")
            return result.stdout

        def admin(*words, **options):
            return command("share-server", "admin", "--db", root / "service.sqlite", *words, **options)

        # Without a plan, the server refuses each upload.
        deployment = str(uuid.uuid4())
        admin("plan", "provision", deployment)
        (root / "plan.json").write_text(json.dumps({"deployment_id": deployment, "keys": {}}))
        sender = admin("sender", "add", "--name", "Synthetic Sender", "--email", "sender@example.test").strip()
        # The server gives the enrolment code only through an inherited pipe.
        reader, writer = os.pipe()
        with open(reader) as pipe:
            try:
                admin("enrol", "--sender", sender, "--secret-fd", writer, pass_fds=(writer,))
            finally:
                os.close(writer)
            code = pipe.readline().strip()
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        origin = f"http://127.0.0.1:{port}"
        log = (root / "server.log").open("w+")
        server = subprocess.Popen([
            str(args.bin_dir / "share-server"), "serve", "--db", str(root / "service.sqlite"),
            "--blobs", str(root / "blobs"), "--listen", f"127.0.0.1:{port}",
            "--public-url", origin, "--viewer-dir", str(args.viewer_dir),
            "--plan-config", str(root / "plan.json"),
        ], stdout=log, stderr=log, env=env)
        try:
            deadline = time.monotonic() + 20
            while True:
                if server.poll() is not None:
                    raise AssertionError("synthetic server stopped before readiness")
                try:
                    urllib.request.urlopen(origin + "/assets/viewer.js", timeout=1).close()
                    break
                except (OSError, urllib.error.URLError):
                    if time.monotonic() > deadline:
                        raise AssertionError("synthetic server did not become ready")
                    time.sleep(0.1)
            command("share-cli", "enrol", "--server", origin, "--code", "-", input=code + "\n")
            fixture = b"Original synthetic attachment, not a client document.\n"
            (root / "report.txt").write_bytes(fixture)
            note = '<img src=x onerror="document.body.dataset.injected=1">\nSynthetic private note.'

            def create(*options):
                result = command("share-cli", "create", "--note", note, "--file", root / "report.txt", "--yes", *options)
                values = dict(line.split(": ", 1) for line in result.splitlines() if ": " in line)
                return values["Link"], values.get("Password")

            def state(link):
                share_id = link.split("/s/", 1)[1].split("#", 1)[0]
                with sqlite3.connect(root / "service.sqlite") as db:
                    return db.execute("SELECT state FROM shares WHERE id=?", (share_id,)).fetchone()[0]

            with sync_playwright() as playwright:
                browser = playwright.chromium.launch(executable_path=args.chromium, headless=True,
                                                     args=["--no-sandbox"])
                summary = []
                for variant in ["light-read-once", "dark-reusable", "mobile-throttled"]:
                    link, password = create(*(["--reusable", "--no-password"] if variant == "dark-reusable" else []))
                    context = browser.new_context(color_scheme="dark" if "dark" in variant else "light",
                                                  viewport={"width": 360 if "mobile" in variant else 1100, "height": 820},
                                                  accept_downloads=True)
                    page = context.new_page()
                    requests = []
                    errors = []
                    page.on("request", lambda req: requests.append((req.url, req.post_data or "")))
                    page.on("pageerror", lambda error: errors.append(str(error)))
                    if "mobile" in variant:
                        context.new_cdp_session(page).send("Emulation.setCPUThrottlingRate", {"rate": 6})
                    page.goto(link)
                    page.locator("#open").wait_for(state="visible")
                    assert state(link) == "ready", "page load must not claim a share"
                    assert not any("/claim" in url for url, _ in requests)
                    page.get_by_role("button", name="Open message", exact=True).focus()
                    page.keyboard.press("Enter")
                    page.wait_for_url(lambda url: "#" not in url)
                    if password:
                        page.get_by_label("Password", exact=True).wait_for(state="visible")
                        if variant == "light-read-once":
                            page.get_by_label("Password", exact=True).fill("incorrect synthetic password")
                            page.get_by_role("button", name="Open", exact=True).click()
                            page.get_by_role("status").filter(has_text="Wrong password").wait_for()
                            assert state(link) == "ready", "wrong password must not consume the share"
                        page.get_by_label("Password", exact=True).fill(password)
                        start = time.monotonic()
                        page.get_by_role("button", name="Open", exact=True).focus()
                        page.keyboard.press("Enter")
                    else:
                        start = time.monotonic()
                    page.locator("#message").wait_for(state="visible", timeout=60000)
                    page.get_by_role("status").filter(has_text="opened").wait_for(timeout=60000)
                    elapsed = time.monotonic() - start
                    assert page.locator("#note").inner_text() == note
                    assert page.locator("#note img").count() == 0, "note must be text, never HTML"
                    assert page.locator("body").get_attribute("data-injected") is None
                    with page.expect_download() as download_info:
                        page.locator("a[download]").click()
                    download = download_info.value
                    assert download.suggested_filename == "report.txt"
                    saved = root / f"received-{variant}"
                    download.save_as(saved)
                    assert hashlib.sha256(saved.read_bytes()).digest() == hashlib.sha256(fixture).digest()
                    assert state(link) == ("ready" if variant == "dark-reusable" else "consumed")
                    key = link.split("#", 1)[1].split(".", 1)[1]
                    assert all(key not in url and key not in body for url, body in requests)
                    assert not errors, "browser emitted a runtime error"
                    page.evaluate(args.axe.read_text())
                    audit = page.evaluate("async () => await axe.run(document, {runOnly: {type: 'tag', values: ['wcag2a','wcag2aa','wcag21aa']}})")
                    (args.evidence / f"{variant}.axe.json").write_text(json.dumps(audit["violations"], indent=2))
                    assert not audit["violations"], [(v["id"], len(v["nodes"])) for v in audit["violations"]]
                    (args.evidence / f"{variant}.a11y.txt").write_text(page.locator("body").aria_snapshot())
                    page.screenshot(path=str(args.evidence / f"{variant}.png"), full_page=True)
                    summary.append({"scenario": variant, "passed": True, "password_and_open_seconds": round(elapsed, 3),
                                    "axe_violations": len(audit["violations"])})
                    context.close()
                receipts = command("share-cli", "list")
                assert "Opened at" in receipts and "completed=true" in receipts
                browser.close()
                (args.evidence / "results.json").write_text(json.dumps({
                    "scenarios": summary,
                    "limits": ["mobile CPU throttling is not a physical phone measurement", "no human screen-reader session"],
                    "sender_receipts": True,
                }, indent=2) + "\n")
                print("Browser acceptance passed: CLI, WASM, downloads, read-once, receipts and axe.")
        finally:
            server.terminate()
            try:
                server.wait(timeout=10)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait()
            log.close()


if __name__ == "__main__":
    main()
