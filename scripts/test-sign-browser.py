#!/usr/bin/env python3
"""Exercise the real staff Sign WASM and workspace against loopback API stubs.

Build the matching module with scripts/build-web-sign-module.sh first. Requires
external Playwright and Chromium. No real Auth, signing provider or mail is used;
the stub's send counter is not a provider-dispatch or persistence proof.
"""

import argparse
import base64
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import socket
import threading

from playwright.sync_api import sync_playwright


ROOT = Path(__file__).resolve().parents[1]
DRAFT_ID = "a" * 32
REVISION = "b" * 32
DESTINATION = "synthetic-destination"


def synthetic_pdf(pages=1, boxes=None):
    # Independently generated synthetic PDF; offsets are computed, not a client file.
    kids = b" ".join(f"{3 + i * 2} 0 R".encode() for i in range(pages))
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [" + kids + b"] /Count " + str(pages).encode() + b" >>",
    ]
    for i in range(pages):
        content = f"0 0 0 rg {72 + i * 50} 72 144 144 re f".encode()
        box = boxes[i] if boxes else "612 792"
        objects.extend([
            f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {box}] /Contents {4 + i * 2} 0 R >>".encode(),
            b"<< /Length " + str(len(content)).encode() + b" >>\nstream\n" + content + b"\nendstream",
        ])
    output = bytearray(b"%PDF-1.4\n")
    offsets = []
    for index, obj in enumerate(objects, 1):
        offsets.append(len(output))
        output.extend(f"{index} 0 obj\n".encode() + obj + b"\nendobj\n")
    xref = len(output)
    output.extend(f"xref\n0 {len(objects) + 1}\n0000000000 65535 f \n".encode())
    for offset in offsets:
        output.extend(f"{offset:010} 00000 n \n".encode())
    output.extend(f"trailer\n<< /Size {len(objects) + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode())
    return bytes(output)


class State:
    def __init__(self, mode, pdf):
        self.mode = mode
        self.pdf = pdf
        self.draft = None
        self.status = "draft"
        self.send_posts = 0
        self.status_gets = 0
        self.filed = False
        self.copy_posts = 0
        self.invitation = None
        self.invite_slots = []

    def meta(self):
        return {"id": DRAFT_ID, "revision": REVISION, "status": self.status}


def serve(module_dir, state, port=0):
    markup = (ROOT / "services/app/assets/sign-workspace.html").read_text()
    style = (ROOT / "services/app/assets/shell.css").read_bytes()

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_args):
            pass  # Synthetic document and request bodies must not reach logs.

        def reply(self, code, value, kind="application/json"):
            body = json.dumps(value).encode() if kind == "application/json" else value
            self.send_response(code)
            self.send_header("Content-Type", kind)
            self.send_header("Cache-Control", "no-store")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def input(self):
            length = int(self.headers.get("Content-Length", "0"))
            assert length < 16 * 1024 * 1024
            return json.loads(self.rfile.read(length))

        def do_GET(self):
            path = self.path
            if path in ("/app/sign", f"/app/sign?draft={DRAFT_ID}"):
                page = ("<!doctype html><html lang='en'><head><meta charset='utf-8'>"
                        "<title>Synthetic Sign rehearsal</title><link rel='stylesheet' href='/app/shell.css'>"
                        "</head><body><main>" + markup + "</main></body></html>")
                return self.reply(200, page.encode(), "text/html; charset=utf-8")
            if path == "/app/shell.css":
                return self.reply(200, style, "text/css")
            if path == "/app/sign/boot.js":
                boot = (b'import init from "/app/sign/sign.js";\n'
                        b'import * as signWorker from "/app/sign/worker-client.js";\n'
                        b'globalThis.signWorker = signWorker;\n'
                        b'await init({ module_or_path: "/app/sign/sign_bg.wasm" });\n')
                return self.reply(200, boot, "text/javascript")
            if path == "/app/sign/worker-client.js":
                return self.reply(200, (ROOT / "services/app/sign-module/app/sign/worker-client.js").read_bytes(), "text/javascript")
            if path == "/app/sign/sign-worker.js":
                return self.reply(200, (ROOT / "services/app/sign-module/sign-worker.js").read_bytes(), "text/javascript")
            if path in ("/app/sign/sign.js", "/app/sign/sign_bg.wasm"):
                name = path.rsplit("/", 1)[1]
                return self.reply(200, (module_dir / name).read_bytes(),
                                  "application/wasm" if name.endswith(".wasm") else "text/javascript")
            if path == "/app/sign/api/destination":
                return self.reply(200, {"destination_id": DESTINATION, "destination_name": "Synthetic firm", "firm_mail_ready": True})
            if path == f"/app/sign/api/drafts/{DRAFT_ID}":
                if state.draft:
                    if state.mode == "restore_fetch_fail":
                        return self.reply(503, {"error": "disconnected"})
                    draft = dict(state.meta(), **state.draft)
                    if state.mode == "invalid_package":
                        draft["package"] = {}
                    if state.status == "send_accepted":
                        draft["pdf"] = ""  # The accepted record outlives the source PDF.
                    return self.reply(200, draft)
            if path == f"/app/sign/api/drafts/{DRAFT_ID}/status":
                state.status_gets += 1
                if state.mode == "revoked":
                    return self.reply(401, {"error": "signed_out"})
                if state.invitation:
                    signers = [{"slot": 0, "name": "One", "email": "one@example.test", "state": "pending", "invitation": "accepted"},
                               {"slot": 1, "name": "Two", "email": "two@example.test", "state": "pending", "invitation": state.invitation}]
                    return self.reply(200, {"status": "in_progress", "lifecycle": {"state": "in_progress", "signers": signers}})
                if state.filed:
                    return self.reply(200, {"status": "filed", "lifecycle": {"state": "filed", "signers": []}})
                if state.status == "send_accepted":
                    return self.reply(200, {"status": state.status, "mail": "accepted"})
                if state.status == "outcome_unknown":
                    return self.reply(409, {"error": "outcome_unknown"})
                return self.reply(200, {"status": state.status})
            self.reply(404, {"error": "not_found"})

        def do_POST(self):
            body = self.input()
            if self.path == "/app/sign/api/drafts":
                assert base64.b64decode(body["pdf"], validate=True) == state.pdf
                package = body["package"]
                assert package["title"] == "Synthetic acceptance package"
                assert package["recipients"][0]["email"] == "signer@example.test"
                assert any(f["type"] == "signature" and f["recipient"] == 0 for f in package["fields"])
                state.draft = {"pdf": body["pdf"], "package": package}
                return self.reply(201, state.meta())
            if self.path == f"/app/sign/api/drafts/{DRAFT_ID}/send":
                assert body == {"revision": REVISION, "destination_id": DESTINATION}
                state.send_posts += 1
                if state.send_posts != 1:
                    return self.reply(409, {"error": "outcome_unknown"})
                if state.mode == "quota":
                    state.status = "rejected"
                    return self.reply(429, {"error": "allowance_exhausted"})
                if state.mode == "unknown":
                    state.status = "outcome_unknown"
                    return self.reply(409, {"error": "outcome_unknown"})
                state.status = "send_accepted"
                if state.mode == "lost":
                    self.connection.shutdown(socket.SHUT_RDWR)
                    self.connection.close()
                    return
                return self.reply(200, {"status": "send_accepted", "mail": "accepted"})
            if self.path == f"/app/sign/api/drafts/{DRAFT_ID}/invitations":
                if body["kind"] == "invitation":
                    assert body == {"kind": "invitation", "slot": 1}, "Only the refused invitation may go again"
                    state.invite_slots.append(1)
                    if len(state.invite_slots) == 2:
                        state.invitation = "accepted"
                    return self.reply(200, {"status": "send_accepted", "mail": state.invitation})
                assert body == {"kind": "completed_copy", "slot": "owner", "confirm_duplicate": True}
                state.copy_posts += 1
                if state.copy_posts == 1:
                    return self.reply(503, {"error": "mail_failed"})
                return self.reply(200, {"status": "filed", "lifecycle": {"state": "filed", "signers": []}})
            self.reply(404, {"error": "not_found"})

    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, thread


def no_persistent_storage(page):
    # Fresh isolated context: no browser storage of any kind is expected. Do not
    # return stored values to Python or logs, even if a regression writes them.
    empty = page.evaluate("""async () => {
      if (localStorage.length || sessionStorage.length || document.cookie) return false;
      if ((await caches.keys()).length) return false;
      if (!indexedDB.databases) throw Error('Cannot enumerate IndexedDB databases');
      return (await indexedDB.databases()).length === 0;
    }""")
    assert empty, "Unexpected browser storage; contents withheld"


def assert_not_open(page, reason):
    # An empty form would look like a new request, so the page says that the draft is not open.
    page.get_by_role("region", name="This draft is not open").get_by_text(reason, exact=False).wait_for()
    assert page.locator("#sign-reopen").evaluate("e => e === document.activeElement")
    for control in ("#sign-editor", "#sign-save", "#sign-file", "#sign-viewer"):
        assert page.locator(control).is_hidden(), control
    assert page.locator("#sign-save").is_disabled() and page.locator("#sign-file").is_disabled()
    assert page.locator("#sign-page").get_attribute("width") == "0"
    assert page.locator("#sign-pkg-title").input_value() == ""


def open_draft(page, origin):
    # The server-rendered Drafts list links a draft by its ID in the address.
    page.goto(f"{origin}/app/sign?draft={DRAFT_ID}")


def ready(page):
    page.locator("#sign-workspace").wait_for(state="visible", timeout=30000)
    page.locator("#sign-destination").get_by_text("Destination: Synthetic firm", exact=False).wait_for()


def run_case(browser, module_dir, scenario, evidence, port=0):
    pdf = synthetic_pdf(3 if scenario == "accepted" else 1)
    state = State(scenario, pdf)
    server, thread = serve(module_dir, state, port)
    origin = f"http://127.0.0.1:{server.server_port}"
    context = browser.new_context()
    page = context.new_page()
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.add_init_script('''
        if (window.name === 'hold-timers') {
            window.name = '';
            window.realTimeout = window.setTimeout;
            window.pendingThumbnails = [];
            window.setTimeout = (fn, delay, ...args) => delay === 0
                ? (window.pendingThumbnails.push(() => fn(...args)), 1)
                : window.realTimeout(fn, delay, ...args);
        }
    ''')
    # Fail closed: the rehearsal must not contact anything except this server.
    page.route("**/*", lambda route: route.continue_() if route.request.url.startswith(origin + "/") else route.abort())
    try:
        page.goto(origin + "/app/sign")
        ready(page)
        page.locator("#sign-file").set_input_files({"name": "synthetic.pdf", "mimeType": "application/pdf", "buffer": pdf})
        page.locator("#sign-page-label").get_by_text(f"Page 1 of {3 if scenario == 'accepted' else 1}").wait_for(timeout=30000)
        # An empty title takes the PDF file name.
        assert page.locator("#sign-pkg-title").input_value() == "synthetic.pdf"
        page.locator("#sign-pkg-title").fill("Synthetic acceptance package")
        page.locator("#sign-recip-open").click()
        page.locator("#sign-recip-name").fill("Synthetic signer")
        page.locator("#sign-recip-email").fill("signer@example.test")
        page.locator("#sign-recip-add").click()
        card = page.locator("#sign-recip-list li").first
        assert "0 fields assigned" in card.inner_text()
        page.locator("#sign-field-add [data-kind=signature]").click()
        page.locator("#sign-overlay button[data-field-id]").wait_for()
        assert "1 field assigned" in card.inner_text()
        field = page.locator("#sign-overlay button[data-field-id]").first
        assert field.inner_text() == "Signature \u00b7 Synthetic signer"
        assert field.get_attribute("aria-label").startswith(field.inner_text())
        page.locator("#sign-save").click()
        page.locator("#sign-status").get_by_text("Draft saved", exact=False).wait_for()
        if scenario == "accepted":
            state.mode = "restore_fetch_fail"
            open_draft(page, origin)
            assert_not_open(page, 'Draft could not be opened')
            state.mode = "accepted"
            page.locator("#sign-reopen").click()
            page.locator('#sign-status').get_by_text('Saved draft opened', exact=False).wait_for()
            assert page.locator("#sign-unopened").is_hidden() and page.locator("#sign-editor").is_visible()
            state.mode = "invalid_package"
            open_draft(page, origin)
            assert_not_open(page, 'saved package does not match')
            state.mode = "accepted"
            # Hold zero-delay timers from the start of the next page only.
            page.evaluate("() => { window.name = 'hold-timers'; }")
            open_draft(page, origin)
            page.locator('#sign-status').get_by_text('Saved draft opened', exact=False).wait_for()
            assert page.locator('#sign-pkg-title').evaluate('e => e === document.activeElement')
            page.locator('#sign-file').focus()
            page.evaluate('''() => {
                window.setTimeout = window.realTimeout;
                window.pendingThumbnails.splice(0).forEach(f => f());
            }''')
            page.wait_for_timeout(100)
            assert page.locator('#sign-file').evaluate('e => e === document.activeElement')
        page.locator("#sign-review").click()
        page.locator("#sign-reviewed").wait_for(state="visible")
        assert state.send_posts == 0, "Review dispatched a send"
        assert "Synthetic acceptance package" in page.locator("#sign-summary").inner_text()
        no_persistent_storage(page)
        # Snapshot only synthetic, non-secret text; no screenshot is captured.
        (evidence / f"{scenario}-review.aria.txt").write_text(page.locator("body").aria_snapshot())
        if scenario == "review_replace":
            assert page.locator("#sign-file").is_disabled()
            assert page.locator("#sign-file").is_hidden()
            # A synthetic change can bypass a disabled input. It must still
            # invalidate the old review before the replacement is rendered.
            page.once("dialog", lambda dialog: dialog.accept())
            page.locator("#sign-file").set_input_files({"name": "replacement.pdf", "mimeType": "application/pdf", "buffer": synthetic_pdf(2)})
            page.locator("#sign-page-label").get_by_text("Page 1 of 2").wait_for(timeout=30000)
            assert page.locator("#sign-reviewed").is_hidden()
            page.locator("#sign-send").evaluate("e => e.click()")
            page.locator("#sign-status").get_by_text("Review the current saved request again.").wait_for()
            assert state.send_posts == 0, "Replacing the PDF left the old review sendable"
            return
        if scenario == "revoked":
            page.locator("#sign-check").click()
            page.locator("#sign-status").get_by_text("Sign is locked", exact=False).wait_for()
            assert page.locator("#sign-workspace").is_hidden()
            assert page.locator("#sign-pkg-title").input_value() == ""
            assert page.locator("#sign-page").get_attribute("width") == "0"
            assert state.send_posts == 0 and state.status_gets == 1
            assert not errors, f"Browser runtime errors: {errors}"
            (evidence / "revoked-locked.aria.txt").write_text(page.locator("body").aria_snapshot())
            return
        page.locator("#sign-send").click()
        if scenario == "accepted":
            page.locator("#sign-status").get_by_text("Send accepted", exact=False).wait_for()
            page.locator("#sign-mail-state").get_by_text("mail service accepted", exact=False).wait_for()
        elif scenario == "quota":
            page.locator("#sign-status").get_by_text("rejected", exact=False).wait_for()
        else:
            page.locator("#sign-status").get_by_text("outcome is unknown", exact=False).wait_for()
            page.locator("#sign-check").click()
            if scenario == "lost":
                page.locator("#sign-status").get_by_text("Send accepted", exact=False).wait_for()
                page.locator("#sign-mail-state").get_by_text("mail service accepted", exact=False).wait_for()
            else:
                page.locator("#sign-status").get_by_text("outcome is unknown", exact=False).wait_for()
            assert state.status_gets > 0
        assert state.send_posts == 1
        no_persistent_storage(page)
        if scenario in ("accepted", "lost"):
            open_draft(page, origin)
            page.locator("#sign-check").click()
            page.locator("#sign-status").get_by_text("Send accepted", exact=False).wait_for()
            assert page.locator("#sign-viewer").is_hidden()
            assert page.locator("#sign-review").is_disabled()
            assert state.send_posts == 1
            copy = page.locator("#sign-copy-resend")
            assert copy.is_hidden(), "No filed record yet"
            again = page.locator("#sign-invite-again")
            assert again.is_hidden(), "No refused invitation yet"
            state.invitation = "failed"
            page.locator("#sign-check").click()
            again.wait_for(state="visible")
            again.click()
            page.locator("#sign-status").get_by_text("At least one invitation was not sent.", exact=False).wait_for()
            assert again.is_visible()
            again.click()
            page.locator("#sign-status").get_by_text("The refused invitations were tried again.", exact=False).wait_for()
            assert again.is_hidden() and state.invite_slots == [1, 1]
            state.invitation = None
            state.filed = True
            page.locator("#sign-check").click()
            copy.wait_for(state="visible")
            page.once("dialog", lambda dialog: dialog.dismiss())
            copy.click()
            assert state.copy_posts == 0, "A copy was sent without confirmation"
            page.on("dialog", lambda dialog: dialog.accept())
            copy.click()
            page.locator("#sign-status").get_by_text("The completed copy was not confirmed.", exact=False).wait_for()
            copy.click()
            page.locator("#sign-status").get_by_text("Completed copy sent again to the owner.").wait_for()
            assert state.copy_posts == 2 and copy.is_visible()
            no_persistent_storage(page)
        if scenario == "unknown":
            open_draft(page, origin)
            page.locator("#sign-status").get_by_text("Saved draft opened", exact=False).wait_for()
            assert page.locator("#sign-editor").get_attribute("disabled") is not None
            assert page.locator("#sign-file").is_disabled()
            assert page.locator("#sign-review").is_disabled()
            assert page.locator("#sign-reviewed").is_hidden()
            page.locator("#sign-check").click()
            page.locator("#sign-status").get_by_text("outcome is unknown", exact=False).wait_for()
            assert state.send_posts == 1, "Unknown outcome issued another send POST"
            no_persistent_storage(page)
        assert not errors, f"Browser runtime errors: {errors}"
    finally:
        context.close()
        server.shutdown()
        server.server_close()
        thread.join()


def thumbnail_case(browser, module_dir, port=0):
    pdf = synthetic_pdf(3)
    server, thread = serve(module_dir, State("accepted", pdf), port)
    origin = f"http://127.0.0.1:{server.server_port}"
    context = browser.new_context()
    page = context.new_page()
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.route("**/*", lambda route: route.continue_() if route.request.url.startswith(origin + "/") else route.abort())
    try:
        page.goto(origin + "/app/sign")
        page.locator("#sign-workspace").wait_for(state="visible", timeout=30000)
        # This rehearsal omits shell.js, so open the Document section that holds the navigator.
        page.locator("#sign-editor > details").nth(1).evaluate("e => { e.open = true; }")
        page.locator("#sign-file").set_input_files({"name": "synthetic.pdf", "mimeType": "application/pdf", "buffer": pdf})
        page.locator("#sign-thumb-label").get_by_text("Page 1 of 3").wait_for(timeout=30000)
        # The page list selects an actual non-current page, not an adjacent control.
        items = page.locator('#sign-page-list button')
        assert items.count() == 3
        assert items.nth(0).get_attribute('aria-pressed') == 'true'
        # Unselected pages do no speculative PDF raster work. They remain usable.
        assert items.nth(0).get_attribute('data-rendered') == 'yes'
        # Toolbar page numbers mirror the page window and select pages directly.
        numbers = page.get_by_role('group', name='Pages').get_by_role('button')
        assert numbers.count() == 3 and numbers.nth(0).get_attribute('aria-pressed') == 'true'
        assert items.nth(1).get_attribute('data-rendered') is None
        assert items.nth(2).get_attribute('data-rendered') is None
        assert 'Select page to show thumbnail' in items.nth(2).inner_text()
        first_image = items.nth(0).locator('canvas').evaluate('c => c.toDataURL()')
        third = items.nth(2)
        third.focus()
        page.keyboard.press('Enter')
        page.locator('#sign-page-label').get_by_text('Page 3 of 3').wait_for()
        assert third.get_attribute('aria-pressed') == 'true'
        assert third.evaluate('e => e === document.activeElement')
        page.wait_for_function("""() => {
            const c = document.querySelector('#sign-page-list button[aria-pressed="true"] canvas');
            if (!c || !c.width || !c.height) return false;
            const pixels = c.getContext('2d').getImageData(0, 0, c.width, c.height).data;
            return pixels.some((v, i) => i % 4 === 0 && v < 50 && pixels[i + 3] === 255);
        }""")
        assert third.locator('canvas').evaluate('c => c.toDataURL()') != first_image
        items.nth(0).click()
        page.locator('#sign-page-label').get_by_text('Page 1 of 3').wait_for()
        first = page.locator("#sign-thumbnail").evaluate("c => c.toDataURL()")
        assert page.locator("#sign-thumb-prev").is_disabled()
        page.locator("#sign-thumb-next").click()
        page.locator("#sign-thumb-label").get_by_text("Page 2 of 3").wait_for()
        assert page.locator("#sign-page-label").inner_text() == "Page 2 of 3"
        assert page.locator("#sign-thumbnail").evaluate("c => c.toDataURL()") != first
        # Toolbar page numbers select pages directly.
        page.get_by_role('group', name='Pages').get_by_role('button', name='Page 1', exact=True).click()
        page.locator("#sign-page-label").get_by_text("Page 1 of 3").wait_for()
        page.get_by_role('group', name='Pages').get_by_role('button', name='Page 2', exact=True).click()
        page.locator("#sign-page-label").get_by_text("Page 2 of 3").wait_for()
        assert page.get_by_role('group', name='Pages').get_by_role('button', name='Page 2', exact=True).get_attribute('aria-pressed') == 'true'
        # Thumbnails use two columns.
        assert items.nth(0).bounding_box()['y'] == items.nth(1).bounding_box()['y']
        assert items.nth(2).bounding_box()['y'] > items.nth(0).bounding_box()['y']
        # Keyboard navigation retains real focus when either boundary disables a button.
        page.locator("#sign-thumb-next").focus()
        page.keyboard.press("Enter")
        page.locator("#sign-thumb-label").get_by_text("Page 3 of 3").wait_for()
        assert page.locator("#sign-thumb-prev").evaluate("e => e === document.activeElement")
        page.keyboard.press("Enter")
        page.locator("#sign-thumb-label").get_by_text("Page 2 of 3").wait_for()
        page.keyboard.press("Enter")
        page.locator("#sign-thumb-label").get_by_text("Page 1 of 3").wait_for()
        assert page.locator("#sign-thumb-next").evaluate("e => e === document.activeElement")
        # Programmatic navigation while focus is elsewhere must not steal it.
        page.locator("#sign-file").focus()
        page.locator("#sign-thumb-next").evaluate("e => e.click()")
        page.locator("#sign-thumb-label").get_by_text("Page 2 of 3").wait_for()
        page.locator("#sign-thumb-next").evaluate("e => e.click()")
        page.locator("#sign-thumb-label").get_by_text("Page 3 of 3").wait_for()
        assert page.locator("#sign-file").evaluate("e => e === document.activeElement")

        # A fault in the main canvas paint must not leave the last page selected.
        page.evaluate("""() => {
            const canvas = document.querySelector('#sign-page');
            const original = canvas.getContext.bind(canvas);
            canvas.getContext = (...args) => args[0] === '2d' ? null : original(...args);
        }""")
        page.locator("#sign-thumb-prev").click()
        page.locator("#sign-status").get_by_text("This page could not be shown.").wait_for()
        assert page.locator("#sign-viewer").is_hidden()
        assert page.locator("#sign-thumbnails").is_visible()
        assert page.locator("#sign-thumb-label").inner_text() == "Page 2 of 3"
        assert page.locator("#sign-page-label").inner_text() == ""
        assert page.locator('#sign-page-list button[aria-pressed=true]').get_attribute('data-rendered') == 'failed'
        assert page.locator('#sign-thumb-prev').evaluate('e => e === document.activeElement')
        page.evaluate("delete document.querySelector('#sign-page').getContext")
        page.locator('#sign-thumb-prev').click()
        page.locator('#sign-page-label').get_by_text('Page 1 of 3').wait_for()
        assert page.locator('#sign-thumb-next').evaluate('e => e === document.activeElement')
        page.locator("#sign-file").set_input_files({"name": "one.pdf", "mimeType": "application/pdf", "buffer": synthetic_pdf()})
        page.locator("#sign-thumb-label").get_by_text("Page 1 of 1").wait_for()
        assert page.locator("#sign-thumb-next").is_disabled()
        # Replacing a document must discard the old page count and render the new
        # document's second page, rather than retaining the previous preview.
        page.locator("#sign-file").set_input_files({"name": "two.pdf", "mimeType": "application/pdf", "buffer": synthetic_pdf(2)})
        page.locator("#sign-thumb-label").get_by_text("Page 1 of 2").wait_for()
        replacement_first = page.locator("#sign-thumbnail").evaluate("c => c.toDataURL()")
        page.locator("#sign-next").click()
        page.locator("#sign-thumb-label").get_by_text("Page 2 of 2").wait_for()
        assert page.locator("#sign-thumb-next").is_disabled()
        assert page.locator("#sign-thumbnail").evaluate("c => c.toDataURL()") != replacement_first

        # A large list never schedules speculative renders, even after replacement.
        page.evaluate('''() => {
            window.realTimeout = window.setTimeout;
            window.pendingThumbnails = [];
            window.setTimeout = (fn, delay, ...args) => delay === 0
                ? (window.pendingThumbnails.push(() => fn(...args)), 1)
                : window.realTimeout(fn, delay, ...args);
        }''')
        page.locator('#sign-file').set_input_files({'name': 'many.pdf', 'mimeType': 'application/pdf', 'buffer': synthetic_pdf(8)})
        page.locator('#sign-thumb-label').get_by_text('Page 1 of 8').wait_for()
        assert page.locator('#sign-page-list button').count() == 5
        assert page.evaluate('window.pendingThumbnails.length') == 0
        page.locator('#sign-page-list button').nth(4).focus()
        page.keyboard.press('Enter')
        page.locator('#sign-thumb-label').get_by_text('Page 5 of 8').wait_for()
        assert page.locator('#sign-page-list button').first.get_attribute('data-page') == '2'
        assert page.locator('#sign-page-list button[aria-pressed=true]').evaluate('e => e === document.activeElement')
        # A toolbar number keeps focus when the five-page window shifts.
        page.get_by_role('group', name='Pages').get_by_role('button', name='Page 7', exact=True).focus()
        page.keyboard.press('Enter')
        page.locator('#sign-thumb-label').get_by_text('Page 7 of 8').wait_for()
        assert page.locator('#sign-page-numbers button[aria-pressed=true]').evaluate('e => e === document.activeElement')
        page.locator('#sign-file').set_input_files({'name': 'new.pdf', 'mimeType': 'application/pdf', 'buffer': synthetic_pdf(2)})
        page.locator('#sign-thumb-label').get_by_text('Page 1 of 2').wait_for()
        assert page.locator('#sign-page-list button').count() == 2
        assert page.locator('#sign-page-list button').nth(1).get_attribute('data-rendered') is None
        assert page.evaluate('window.pendingThumbnails.length') == 0
        page.evaluate('window.setTimeout = window.realTimeout')

        # Failure to copy a selected thumbnail does not prevent page navigation.
        page.evaluate('''() => {
            window.originalCanvasContext = HTMLCanvasElement.prototype.getContext;
            HTMLCanvasElement.prototype.getContext = function (...args) {
                if (this.closest('#sign-page-list')) return null;
                return window.originalCanvasContext.apply(this, args);
            };
        }''')
        page.locator('#sign-file').set_input_files({'name': 'failure.pdf', 'mimeType': 'application/pdf', 'buffer': synthetic_pdf(3)})
        page.locator('#sign-thumb-label').get_by_text('Page 1 of 3').wait_for()
        failed = page.locator('#sign-page-list button').nth(0)
        assert 'Thumbnail unavailable' in failed.inner_text()
        assert failed.locator('canvas').evaluate('c => c.width === 0 && c.height === 0')
        page.locator('#sign-page-list button').nth(1).click()
        page.locator('#sign-page-label').get_by_text('Page 2 of 3').wait_for()
        page.evaluate('() => { HTMLCanvasElement.prototype.getContext = window.originalCanvasContext; }')

        # Backend output-limit errors preserve the navigator and keyboard escape.
        huge = synthetic_pdf(2, ['612 792', '612 99999999'])
        page.locator('#sign-file').set_input_files({'name': 'huge.pdf', 'mimeType': 'application/pdf', 'buffer': huge})
        page.locator('#sign-thumb-label').get_by_text('Page 1 of 2').wait_for()
        page.locator('#sign-thumb-next').focus()
        page.keyboard.press('Enter')
        page.locator('#sign-status').get_by_text('This page is too large to show.').wait_for()
        assert page.locator('#sign-thumbnails').is_visible()
        assert page.locator('#sign-page-list button[aria-pressed=true]').evaluate('e => e === document.activeElement')
        page.keyboard.press('Shift+Tab')
        page.locator('#sign-thumb-prev').click()
        page.locator('#sign-page-label').get_by_text('Page 1 of 2').wait_for()

        # Extreme portrait geometry fits both axes without squashing.
        tall = synthetic_pdf(1).replace(b'612 792', b'100 900')
        # Same byte length preserves xref offsets in the synthetic fixture.
        page.locator('#sign-file').set_input_files({'name': 'tall.pdf', 'mimeType': 'application/pdf', 'buffer': tall})
        page.locator('#sign-thumb-label').get_by_text('Page 1 of 1').wait_for()
        assert page.locator('#sign-thumbnail').evaluate('''c => {
            const main = document.querySelector('#sign-page');
            return c.width <= 120 && c.height <= 240 &&
                Math.abs(c.width / c.height - main.width / main.height) < 0.01;
        }''')
        assert not errors, f"Browser runtime errors: {errors}"
    finally:
        context.close()
        server.shutdown()
        server.server_close()
        thread.join()


def replace_case(browser, module_dir, port=0):
    """A second PDF never removes placed fields unasked, and a bad one changes nothing."""
    state = State("accepted", synthetic_pdf(2))
    server, thread = serve(module_dir, state, port)
    origin = f"http://127.0.0.1:{server.server_port}"
    context = browser.new_context()
    page = context.new_page()
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.route("**/*", lambda route: route.continue_() if route.request.url.startswith(origin + "/") else route.abort())
    asked = []
    answer = [False]

    def reply(dialog):
        asked.append(dialog.message)
        dialog.accept() if answer[0] else dialog.dismiss()

    def choose(name, data):
        page.locator("#sign-file").set_input_files({"name": name, "mimeType": "application/pdf", "buffer": data})

    page.on("dialog", reply)
    fields = page.locator("#sign-overlay button[data-field-id]")
    status = page.locator("#sign-status")
    try:
        page.goto(origin + "/app/sign")
        ready(page)
        page.locator("#sign-review").click()
        status.get_by_text("Choose a PDF first.").wait_for()
        assert state.draft is None and page.locator("#sign-reviewed").is_hidden()
        choose("two.pdf", synthetic_pdf(2))
        page.locator("#sign-page-label").get_by_text("Page 1 of 2").wait_for(timeout=30000)
        page.locator("#sign-recip-open").click()
        page.locator("#sign-recip-name").fill("Synthetic signer")
        page.locator("#sign-recip-email").fill("signer@example.test")
        page.locator("#sign-recip-add").click()
        page.locator("#sign-next").click()
        page.locator("#sign-page-label").get_by_text("Page 2 of 2").wait_for()
        page.locator("#sign-field-add [data-kind=signature]").click()
        page.locator("#sign-field-add [data-kind=signature]").click()
        assert fields.count() == 2
        recipients_and_selected_field(page, fields)
        choose("three.pdf", synthetic_pdf(3))
        status.get_by_text("The PDF was not replaced.").wait_for()
        assert asked == ["Replacing the PDF removes the 2 fields you placed. Replace it?"]
        assert fields.count() == 2 and page.locator("#sign-page-label").inner_text() == "Page 2 of 2"
        # Agreeing to replace it with a file that does not open puts the old PDF back.
        answer[0] = True
        choose("broken.pdf", b"not a PDF")
        status.get_by_text("The PDF you had open was not replaced.", exact=False).wait_for()
        assert page.locator("#sign-viewer").is_visible() and fields.count() == 2
        page.locator("#sign-prev").click()
        page.locator("#sign-page-label").get_by_text("Page 1 of 2").wait_for()
        assert "2 fields assigned" in page.locator("#sign-recip-list li").first.inner_text()
        # The server stub accepts only the first PDF, so this also proves that its bytes came back.
        page.locator("#sign-pkg-title").fill("Synthetic acceptance package")
        # One press saves the request and opens its review. Nothing is sent.
        review = page.locator("#sign-review")
        assert review.inner_text() == "Save and review"
        review.click()
        page.locator("#sign-reviewed").wait_for(state="visible")
        assert state.draft and state.send_posts == 0
        page.locator("#sign-edit").click()
        assert review.inner_text() == "Review request" and page.locator("#sign-save").is_hidden()
        choose("three.pdf", synthetic_pdf(3))
        page.locator("#sign-page-label").get_by_text("Page 1 of 3").wait_for()
        assert fields.count() == 0 and "0 fields assigned" in page.locator("#sign-recip-list li").first.inner_text()
        assert not errors, f"Browser runtime errors: {errors}"
    finally:
        context.close()
        server.shutdown()
        server.server_close()
        thread.join()


def recipients_and_selected_field(page, fields):
    """The recipient form opens on request, and the controls of a field show only while it is selected."""
    focused = "e => e === document.activeElement"
    opener, form = page.locator("#sign-recip-open"), page.locator("#sign-recip-form")
    rows, selected = page.locator("#sign-recip-list li"), page.locator("#sign-selected")
    assert form.is_hidden() and selected.is_visible()
    # Cancel clears the form. Enter adds the person. Both put the focus back on the button.
    opener.click()
    assert page.locator("#sign-recip-name").evaluate(focused) and opener.is_hidden()
    page.keyboard.type("Not this one")
    page.locator("#sign-recip-cancel").click()
    assert form.is_hidden() and opener.evaluate(focused) and rows.count() == 1
    page.keyboard.press("Enter")
    assert page.locator("#sign-recip-name").input_value() == ""
    page.keyboard.type("Second Person")
    page.keyboard.press("Enter")
    assert form.is_visible() and page.locator("#sign-recip-error").is_visible() and page.locator("#sign-recip-email").evaluate(focused)
    page.keyboard.type("second@example.test")
    page.keyboard.press("Enter")
    assert form.is_hidden() and opener.evaluate(focused) and rows.count() == 2
    # The order buttons show only when people sign one at a time.
    down = rows.first.get_by_role("button", name="Move down: Synthetic signer")
    assert down.count() == 0
    page.locator("#sign-pkg-order").select_option("sequential")
    down.click()
    assert "Second Person" in rows.first.inner_text() and "2 fields assigned" in rows.nth(1).inner_text()
    assert rows.nth(1).get_by_role("button", name="Move up: Synthetic signer").evaluate(focused)
    page.locator("#sign-pkg-order").select_option("parallel")
    # A change in the selected area changes that field only. The recipient of new fields stays.
    fields.last.click()
    before = page.locator("#sign-field-recip").input_value()
    page.locator("#sign-selected-recip").select_option(label="Second Person")
    page.locator("#sign-field-kind").select_option("date")
    assert sorted(fields.all_inner_texts()) == ["Date \u00b7 Second Person", "Signature \u00b7 Synthetic signer"]
    assert page.locator("#sign-field-recip").input_value() == before
    # Removing a person gives the fields to the one who is left, and nothing stays selected.
    rows.first.get_by_role("button", name="Remove: Second Person").click()
    assert rows.count() == 1 and selected.is_hidden() and fields.count() == 2
    # Deleting the last field hides the area and puts the focus on a button that adds one.
    page.locator("#sign-field-add [data-kind=initials]").click()
    assert fields.count() == 3 and selected.is_visible()
    page.locator("#sign-field-delete").click()
    assert fields.count() == 2

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--module-dir", required=True, type=Path)
    browser_mode = parser.add_mutually_exclusive_group(required=True)
    browser_mode.add_argument("--chromium")
    browser_mode.add_argument("--cdp-port", type=int, help="forwarded loopback CDP port of an isolated test browser")
    parser.add_argument("--listen-port", type=int, default=0, help="loopback test port (reverse-forward the same port for remote CDP)")
    parser.add_argument("--evidence", required=True, type=Path)
    args = parser.parse_args()
    if args.cdp_port and not args.listen_port:
        parser.error("--cdp-port requires a fixed --listen-port")
    args.evidence.mkdir(parents=True, exist_ok=True)
    with sync_playwright() as playwright:
        if args.cdp_port:
            browser = playwright.chromium.connect_over_cdp(f"http://127.0.0.1:{args.cdp_port}")
        else:
            browser = playwright.chromium.launch(executable_path=args.chromium, headless=True, args=["--no-sandbox"])
        try:
            thumbnail_case(browser, args.module_dir, args.listen_port)
            print("thumbnails: passed")
            replace_case(browser, args.module_dir, args.listen_port)
            print("replace: passed")
            for scenario in ("accepted", "review_replace", "quota", "lost", "unknown", "revoked"):
                run_case(browser, args.module_dir, scenario, args.evidence, args.listen_port)
                print(f"{scenario}: passed")
        finally:
            browser.close()


if __name__ == "__main__":
    main()
