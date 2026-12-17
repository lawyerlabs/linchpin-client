#!/usr/bin/env python3
"""Synthetic browser Sign through real linchpin-web, private TLS and local stubs.

Requires OpenSSL, certutil, Playwright, Chrome, a built linchpin-web and matching
Sign WASM assets. No certificate checks are disabled. Auth and hosted firm are
contract stubs, and the sendmail executable is a local capture sink.
"""

import argparse
import contextlib
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import threading
import time
import http.server

from playwright.sync_api import sync_playwright


def load(name, filename):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(filename))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


pu = load("plan_usage", "test-plan-usage.py")
licence = load("staff_licence", "test-linchpin-web-licence.py")
fixture = load("sign_browser", "test-sign-browser.py")
ISSUER = "lpa_" + "a" * 32
INSTALLATION = "lps_" + "b" * 32
USER = "c" * 32
SESSION = "d" * 64
DELEGATED = "e" * 64


class Stub:
    def __init__(self, lose_post):
        self.lose_post = lose_post
        self.posts = 0
        self.gets = 0
        self.record = None


@contextlib.contextmanager
def stub_server(tls, state, *, auth=False):
    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def reply(self, status, value):
            body = json.dumps(value).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def input(self):
            length = int(self.headers.get("Content-Length", "0"))
            assert length < 16 * 1024 * 1024
            return self.rfile.read(length)

        def do_POST(self):
            body = self.input()
            if auth and self.path == "/internal/v1/session/delegate":
                data = json.loads(body)
                assert data["session_token"] == SESSION
                answer = {"delegated_token": DELEGATED, "audience": data["audience"], "auth_installation_id": ISSUER,
                          "user_id": USER, "expires_at": int(time.time()) + 300}
                if data["audience"] == "linchpin:sign:staff":
                    answer["sign_profile"] = {"display_name": "Synthetic Owner", "email": "owner@example.test"}
                return self.reply(200, answer)
            if auth and self.path == "/internal/v1/admission/check":
                data = json.loads(body)
                assert data["subject_token"] == DELEGATED
                answer = {key: data[key] for key in ("version", "request_id", "audience", "product_installation_id", "operation", "phase", "target")}
                answer.update(decision="allow", deny_reason=None, auth_installation_id=ISSUER, firm_id="firm", user_id=USER,
                              device_id="synthetic-device", policy_version=3, decided_at=int(time.time()))
                return self.reply(200, answer)
            if not auth and self.path.startswith("/v1/submissions/") and self.path.count("/") == 3:
                state.posts += 1
                assert state.posts == 1, "duplicate firm POST"
                body_hash = hashlib.sha256(body).hexdigest()
                assert self.headers.get("x-sign-snapshot-sha256") == body_hash
                payload = json.loads(body)
                assert payload["package"]["recipients"][0]["email"] == "signer@example.test"
                assert payload["destination_id"] == "synthetic-destination"
                state.record = {"request_id": self.path.rsplit("/", 1)[1], "snapshot_sha256": body_hash,
                                "status": "send_accepted", "reason": ""}
                if state.lose_post:
                    self.connection.shutdown(socket.SHUT_RDWR)
                    self.connection.close()
                    return
                return self.reply(200, state.record)
            self.reply(404, {"error": "not_found"})

        def do_GET(self):
            if auth:
                return self.reply(404, {"error": "not_found"})
            if self.path == "/v1/destination":
                return self.reply(200, {"destination_id": "synthetic-destination", "destination_name": "Synthetic firm", "firm_mail_ready": True})
            if self.path.startswith("/v1/submissions/") and state.record:
                base = "/v1/submissions/" + state.record["request_id"]
                if self.path == base:
                    state.gets += 1
                    return self.reply(200, state.record)
                if self.path == base + "/recipients":
                    return self.reply(200, {"recipients": [{"id": 17, "email": "signer@example.test", "signing_order": 1}]})
                if self.path == base + "/recipients/17/link":
                    return self.reply(200, {"recipient_id": 17, "url": "https://sign.example.test/sign/synthetic-invitation"})
            self.reply(404, {"error": "not_found"})

    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        server.socket = tls.wrap_socket(server.socket, server_side=True)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"https://{pu.HOST}:{server.server_port}"
        finally:
            server.shutdown()
            thread.join()


def run(args, lose_post):
    label = "recovery" if lose_post else "accepted"
    with tempfile.TemporaryDirectory(prefix="sign-staff-", dir=args.work_dir) as temporary, contextlib.ExitStack() as stack:
        root = Path(temporary)
        tls, _, ca = pu.tls_contexts(root)
        auth_tls_dir = root / "auth-tls"
        auth_tls_dir.mkdir()
        auth_tls, _, auth_ca = pu.tls_contexts(auth_tls_dir)
        home = root / "home"
        db = home / ".pki/nssdb"
        db.mkdir(parents=True)
        subprocess.run([args.certutil, "-N", "--empty-password", "-d", f"sql:{db}"], check=True, stdout=subprocess.DEVNULL)
        subprocess.run([args.certutil, "-A", "-d", f"sql:{db}", "-n", "synthetic test CA", "-t", "C,,", "-i", ca], check=True, stdout=subprocess.DEVNULL)
        state = Stub(lose_post)
        upstream = stack.enter_context(stub_server(tls, state))
        auth_origin = stack.enter_context(stub_server(auth_tls, state, auth=True))
        port = pu.tcp_port()
        origin = stack.enter_context(licence.front(tls, [("/app/", port)]))
        cred = root / "auth.cred"
        cred.write_text("1" * 64)
        cred.chmod(0o600)
        mailbox = root / "mail"
        mailbox.mkdir()
        mta = root / "sendmail"
        mta.write_text('#!/bin/sh\nset -eu\numask 077\nf=$(mktemp "$SYNTHETIC_MAIL/message.XXXXXX")\ncat > "$f"\nmv "$f" "$f.ready"\n')
        mta.chmod(0o700)
        config = {
            "listen": f"127.0.0.1:{port}", "auth_origin": auth_origin, "auth_ca_file": str(auth_ca), "auth_installation_id": ISSUER,
            "audience": "linchpin:web:session", "service_credential_file": str(cred),
            "expected_hostname": origin.removeprefix("https://"),
            "plan": {"sign_origin": upstream, "share_origin": upstream, "sign_credential_file": str(cred), "share_credential_file": str(cred),
                     "admission": {"sign_installation_id": INSTALLATION, "share_installation_id": INSTALLATION}},
            "licence": {"origin": upstream, "deployment_id": "123e4567-e89b-12d3-a456-426614174000", "credential_file": str(root / "firm.cred")},
            "sign": {"module_dir": str(args.module_dir), "state_dir": str(root / "drafts"), "firm_origin": upstream,
                     "credential_file": str(cred), "installation_id": INSTALLATION, "mail": {"executable": str(mta)}},
        }
        config_file = pu.write_json(root / "staff.json", config)
        env = {key: value for key, value in os.environ.items() if not key.lower().endswith("_proxy")}
        env.update(SSL_CERT_FILE=str(ca), NO_PROXY=f"{pu.HOST},127.0.0.1", HOME=str(home), SYNTHETIC_MAIL=str(mailbox))
        log = (root / "staff.log").open("wb")
        stack.callback(log.close)
        child = stack.enter_context(subprocess.Popen([str(args.linchpin_web), "--config", str(config_file)], stdout=log, stderr=log, env=env))
        stack.callback(lambda: child.terminate() if child.poll() is None else None)
        try:
            pu.wait_for_port(port)
        except RuntimeError as error:
            raise RuntimeError(f"linchpin-web failed to start (exit {child.poll()}); inspect test setup") from error
        with sync_playwright() as playwright:
            browser = playwright.chromium.launch(executable_path=args.chromium, headless=True, args=["--no-sandbox"], env=env)
            try:
                context = browser.new_context()
                context.add_cookies([{"name": "__Host-auth-session", "value": SESSION, "url": origin + "/", "secure": True, "httpOnly": True}])
                page = context.new_page()
                page.route("**/*", lambda route: route.continue_() if route.request.url.startswith(origin + "/") else route.abort())
                errors = []
                status_gets = []
                page.on("pageerror", lambda error: errors.append(str(error)))
                page.on("request", lambda request: status_gets.append(1) if request.method == "GET" and request.url.endswith("/status") else None)
                page.goto(origin + "/app/sign", timeout=30000)
                page.locator("#sign-workspace").wait_for(state="visible", timeout=30000)
                page.locator("#sign-status").get_by_text("Draft list refreshed.").wait_for()
                assert page.get_by_role("heading", level=1).all_inner_texts() == ["Untitled request"]
                assert page.get_by_text("Signed in", exact=True).is_visible()
                assert page.get_by_role("button", name="Expand Tools").is_visible()
                with page.expect_file_chooser() as chooser:
                    page.get_by_role("button", name="Open PDF").click()
                assert chooser.value.element.get_attribute("id") == "sign-file"
                page.get_by_role("button", name="Review draft", exact=True).click()
                assert page.get_by_role("tab", name="Review").get_attribute("aria-selected") == "true"
                assert page.locator(":focus").get_attribute("role") == "tab"
                assert page.locator("#sign-reviewed").is_hidden()
                page.get_by_role("tab", name="Document").click()
                page.locator("#sign-file").set_input_files({"name": "synthetic.pdf", "mimeType": "application/pdf", "buffer": fixture.synthetic_pdf(pages=3)})
                page.locator("#sign-page-label").get_by_text("Page 1 of 3").wait_for(timeout=30000)
                assert page.get_by_role("heading", level=1).all_inner_texts() == ["synthetic.pdf"]
                # The shell's page-list keys move focus only; Enter selects.
                pages = page.locator("#sign-page-list button")
                pressed = lambda: [pages.nth(i).get_attribute("aria-pressed") for i in range(3)]
                focused = lambda i: pages.nth(i).evaluate("e => e === document.activeElement")
                pages.nth(0).focus()
                page.keyboard.press("ArrowDown")
                assert focused(1) and pressed() == ["true", "false", "false"], pressed()
                page.keyboard.press("End")
                assert focused(2) and pressed()[0] == "true"
                page.keyboard.press("Home")
                assert focused(0)
                page.keyboard.press("End")
                page.keyboard.press("Enter")
                page.locator("#sign-page-label").get_by_text("Page 3 of 3").wait_for()
                assert pressed() == ["false", "false", "true"] and focused(2)
                page.keyboard.press("Home")
                page.keyboard.press("Enter")
                page.locator("#sign-page-label").get_by_text("Page 1 of 3").wait_for()
                page.get_by_role("tab", name="Request").click()
                page.locator("#sign-pkg-title").fill("Synthetic acceptance package")
                page.locator("#sign-recip-name").fill("Synthetic signer")
                page.locator("#sign-recip-email").fill("signer@example.test")
                page.locator("#sign-recip-add").click()
                page.get_by_role("tab", name="Fields").click()
                page.locator("#sign-field-add").click()
                page.locator("#sign-overlay button[data-field-id]").wait_for()
                page.screenshot(path=args.work_dir / f"{label}-1440.png")
                if not lose_post:
                    # Phone: a new PDF collapses Workspace and moves focus to the preview.
                    page.set_viewport_size({"width": 390, "height": 844})
                    # Narrowing collapses every panel; reopen Workspace so the checks below prove the handoff.
                    page.get_by_role("button", name="Expand Workspace").click()
                    # A file that fails to open keeps Workspace open, so the error stays reachable.
                    page.locator("#sign-file").set_input_files({"name": "broken.pdf", "mimeType": "application/pdf", "buffer": b"%PDF-1.4 not a document"})
                    page.locator("#sign-status").get_by_text("could not", exact=False).wait_for(timeout=30000)
                    assert page.locator('.product-workspace[data-collapsed="no"]').count() == 1
                    # A PDF that opens but whose first page fails to render also keeps Workspace,
                    # and a later page that does render must not trigger the spent handoff.
                    # Twice: the second failure leaves an already-empty page label unchanged.
                    for name in ("page-one-fails.pdf", "page-one-fails-again.pdf"):
                        page.locator("#sign-file").set_input_files({"name": name, "mimeType": "application/pdf", "buffer": fixture.synthetic_pdf(2, ["612 99999999", "612 792"])})
                        page.locator('#sign-viewer[data-outcome="failed"]').wait_for(state="attached", timeout=30000)
                    assert page.locator('.product-workspace[data-collapsed="no"]').count() == 1
                    page.get_by_role("tab", name="Document").click()
                    page.locator("#sign-page-list button").nth(1).click()
                    page.locator("#sign-page-label").get_by_text("Page 2 of 2").wait_for(timeout=30000)
                    assert page.locator('.product-workspace[data-collapsed="no"]').count() == 1
                    page.locator("#sign-file").set_input_files({"name": "phone.pdf", "mimeType": "application/pdf", "buffer": fixture.synthetic_pdf(pages=2)})
                    page.locator("#sign-page-label").get_by_text("Page 1 of 2").wait_for(timeout=30000)
                    page.locator('.product-workspace[data-collapsed="yes"]').wait_for()
                    assert page.locator("#sign-viewer").evaluate("e => e === document.activeElement")
                    # A new PDF clears its fields, so the recipient card count resets.
                    assert "0 fields assigned" in page.locator("#sign-recip-list li").first.text_content()
                    page.screenshot(path=args.work_dir / f"{label}-390.png")
                    page.set_viewport_size({"width": 1440, "height": 920})
                    page.get_by_role("button", name="Expand Workspace").click()
                    page.get_by_role("button", name="Expand Tools").click()
                    page.get_by_role("tab", name="Request").click()
                    page.get_by_role("tab", name="Fields").click()
                    page.locator("#sign-field-add").click()
                page.get_by_role("tab", name="Review").click()
                page.locator("#sign-save").click()
                page.locator("#sign-status").get_by_text("Draft saved", exact=False).wait_for()
                page.locator("#sign-review").click()
                page.locator("#sign-reviewed").wait_for(state="visible")
                assert state.posts == 0 and not list(mailbox.glob("*.ready"))
                with page.expect_response(lambda r: r.url.endswith("/send") and r.request.method == "POST") as sent:
                    page.locator("#sign-send").click()
                reply = sent.value.json()
                if lose_post:
                    assert sent.value.status == 409 and reply == {"error": "outcome_unknown"}, (sent.value.status, reply, state.posts)
                    page.locator("#sign-status").get_by_text("outcome is unknown", exact=False).wait_for()
                    assert state.posts == 1 and not list(mailbox.glob("*.ready"))
                    page.reload()
                    page.locator("#sign-drafts button[data-open]").wait_for()
                    page.locator("#sign-drafts button[data-open]").click()
                    page.locator("#sign-status").get_by_text("Saved draft opened", exact=False).wait_for()
                    assert state.posts == 1 and not list(mailbox.glob("*.ready"))
                    assert page.get_by_role("button", name="Expand Tools").is_visible()
                    assert page.get_by_role("button", name="Check status", exact=True).is_visible()
                    with page.expect_response(lambda r: r.url.endswith("/status")) as checked:
                        page.locator("#sign-check").click()
                    assert checked.value.json() == {"status": "send_accepted", "mail": "pending"}
                    page.locator("#sign-invitations").wait_for(state="visible")
                    assert state.gets == 1 and state.posts == 1 and not list(mailbox.glob("*.ready"))
                    with page.expect_response(lambda r: r.url.endswith("/invitations")) as invitation:
                        page.locator("#sign-invitations").click()
                    assert invitation.value.json() == {"status": "send_accepted", "mail": "accepted"}
                else:
                    assert sent.value.status == 200 and reply == {"status": "send_accepted", "mail": "accepted"}, (sent.value.status, reply)
                page.locator("#sign-mail-state").get_by_text("mail service accepted", exact=False).wait_for()
                messages = list(mailbox.glob("*.ready"))
                assert len(messages) == 1
                message = messages[0].read_bytes()
                assert b"signer@example.test" in message and b"synthetic-invitation" in message
                # Reload and reopen the persisted draft, then check status: neither may dispatch.
                page.reload()
                page.locator("#sign-drafts button[data-open]").wait_for()
                draft_id = page.locator("#sign-drafts button[data-open]").get_attribute("data-open")
                with page.expect_response(lambda r: r.url.endswith("/status")) as checked, \
                     page.expect_response(lambda r: r.url.endswith("/drafts/" + draft_id)) as reopened:
                    page.locator("#sign-drafts button[data-open]").click()
                assert reopened.value.json()["pdf"] == "", "Accepted PDF was retained"
                assert checked.value.json() == {"status": "send_accepted", "mail": "accepted"}
                page.locator("#sign-status").get_by_text("Send accepted", exact=False).wait_for()
                assert page.get_by_role("button", name="Expand Tools").is_visible()
                page.locator("#sign-mail-state").get_by_text("mail service accepted", exact=False).wait_for()
                assert page.locator("#sign-viewer").is_hidden(), "Accepted PDF must remain cleared"
                assert state.posts == 1 and len(list(mailbox.glob("*.ready"))) == 1
                assert state.gets == (1 if lose_post else 0)
                assert len(status_gets) == (2 if lose_post else 1)
                assert not errors, f"Browser runtime errors: {errors}"
                print(f"{label}: passed (firm POST={state.posts}, firm status GET={state.gets}, "
                      f"browser status GET={len(status_gets)}, fake MTA acceptance=1)")
                context.close()
            finally:
                browser.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--linchpin-web", required=True, type=Path)
    parser.add_argument("--module-dir", required=True, type=Path)
    parser.add_argument("--chromium", required=True)
    parser.add_argument("--certutil", required=True)
    parser.add_argument("--work-dir", required=True, type=Path)
    parser.add_argument("--case", choices=("all", "accepted", "recovery"), default="all")
    args = parser.parse_args()
    args.work_dir.mkdir(parents=True, exist_ok=True)
    if args.case in ("all", "accepted"):
        run(args, False)
    if args.case in ("all", "recovery"):
        run(args, True)


if __name__ == "__main__":
    main()
