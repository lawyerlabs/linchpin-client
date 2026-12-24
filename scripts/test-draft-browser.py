#!/usr/bin/env python3
"""Draft pages in a real browser: the real editor, Draft service and Apply program.

Auth, plugin access and Share are fakes of the app tests (services/app/tests/it/draft.rs). All
data is synthetic, and the browser can reach only this computer. Requires Playwright, Chromium
and openssl. Build the programs first:

    cargo test -p linchpin-app -p linchpin-draft-service --test it --no-run
    cargo build -p linchpin-draft-service

--app-tests is the "it" test program of linchpin-app. --editor-dir is the bundle of linchpinDocs
(docs/operations/dev-images.md). This is browser automation, not a check by a person.
"""

import argparse
import io
import os
from pathlib import Path
import re
import socket
import ssl
import subprocess
import tempfile
import threading
import time
import zipfile

from playwright.sync_api import expect, sync_playwright

HOST = "firm.example.ts.net"
ORIGIN = f"https://{HOST}"
SESSION = "0123456789abcdef" * 4
SIZES = [(390, 844), (1050, 900), (1600, 1000)]
EDITOR_WAIT = 90_000


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def pump(source, target):
    try:
        while data := source.recv(65536):
            target.sendall(data)
    except OSError:
        pass
    for sock in (source, target):
        try:
            sock.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass


def serve_tls(port, app_port, folder):
    """The session cookie needs HTTPS, and the app has only HTTP."""
    subprocess.run(["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes", "-days", "1",
                    "-subj", f"/CN={HOST}", "-keyout", folder / "key", "-out", folder / "cert"], check=True, capture_output=True)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(folder / "cert", folder / "key")
    listener = socket.create_server(("127.0.0.1", port))

    def one(raw):
        try:
            client = context.wrap_socket(raw, server_side=True)
            app = socket.create_connection(("127.0.0.1", app_port))
        except OSError:
            raw.close()
            return
        threading.Thread(target=pump, args=(client, app), daemon=True).start()
        pump(app, client)

    def loop():
        while True:
            threading.Thread(target=one, args=(listener.accept()[0],), daemon=True).start()

    threading.Thread(target=loop, daemon=True).start()


def words(docx):
    with zipfile.ZipFile(io.BytesIO(docx)) as package:
        return "".join(re.findall(r"<w:t(?: [^>]*)?>([^<]*)", package.read("word/document.xml").decode()))


class Desk:
    def __init__(self, browser, evidence):
        self.browser, self.evidence, self.problems, self.addresses = browser, evidence, [], []

    def context(self, size=(1600, 1000), scheme="light"):
        context = self.browser.new_context(ignore_https_errors=True, accept_downloads=True, color_scheme=scheme,
                                           viewport={"width": size[0], "height": size[1]}, has_touch=size[0] < 500)
        context.on("page", self.watch)
        self.sign_in(context)
        return context

    def sign_in(self, context):
        context.add_cookies([{"name": "__Host-auth-session", "value": SESSION, "url": ORIGIN + "/", "secure": True}])

    def watch(self, page):
        page.on("pageerror", lambda error: self.problems.append(f"page error: {error}"))
        page.on("console", lambda m: self.problems.append(f"console: {m.text} {m.location.get('url')}") if m.type == "error" else None)
        page.on("request", lambda request: self.addresses.append(request.url))

    def shot(self, page, name):
        page.screenshot(path=self.evidence / f"{name}.png")

    def fits(self, page, name):
        wide, seen = page.evaluate("[document.scrollingElement.scrollWidth, innerWidth]")
        assert wide <= seen, f"{name}: the page is {wide} px wide in a window of {seen} px"


def editor_text(page):
    return page.evaluate("async () => JSON.stringify(await window.wordcraft.docInspect())")


def until(page, what, why, seconds=60):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if what():
            return
        page.wait_for_timeout(200)
    raise AssertionError(why)


def editor_ready(page):
    expect(page.locator("#draft-loading")).to_be_hidden(timeout=EDITOR_WAIT)
    expect(page.locator("#draft-failed")).to_be_hidden()


def type_text(page, text):
    box = page.locator("#wordcraft_canvas").bounding_box()
    page.mouse.click(box["x"] + box["width"] / 2, box["y"] + box["height"] * 0.6)
    page.keyboard.press("Control+Home")
    page.keyboard.type(text + " ")
    until(page, lambda: text in editor_text(page), f"{text!r} is not in the editor")
    expect(page.locator("#draft-state")).to_contain_text("Not saved")


def save(page):
    page.locator("#draft-save").click()
    expect(page.locator("#draft-state")).to_contain_text(re.compile("^Saved"), timeout=60_000)


def tab(page, name):
    page.get_by_role("tab", name=name, exact=True).click()


def fill_proceeding(page):
    page.get_by_role("button", name="New proceeding", exact=True).click()
    page.locator("[name='p.court_name']").select_option("scj")
    # Some choices load the page again.
    page.wait_for_load_state()
    page.locator("[name='p.proceeding_type']").select_option("action")
    page.wait_for_load_state("networkidle")
    for name, value in {
        "court_location": "Toronto", "court_file_number": "SYN-0001", "first_parties.0": "Synthetic Plaintiff One Inc.",
        "second_parties.0": "Synthetic Defendant Ltd.", "firm_name": "Synthetic Law Firm LLP",
        "lawyer_address": "1 Test Street\nToronto, Ontario\nX0X 0X0", "lawyer_name": "Synthetic Lawyer",
        "lawyer_lso_number": "00000A", "lawyer_phone": "416-555-0100", "lawyer_email": "lawyer@example.invalid",
    }.items():
        page.locator(f"[name='p.{name}']").fill(value)
    page.locator("[name='p.lawyer_for']").select_option("first")


def open_document(page):
    page.goto(ORIGIN + "/app/draft")
    page.get_by_role("button", name=re.compile("^Open: Statement of Claim")).first.click()


def create(desk, page):
    page.goto(ORIGIN + "/app/draft")
    fill_proceeding(page)
    page.get_by_role("button", name="Save and start a document").click()
    page.get_by_role("button", name="Continue", exact=True).click()
    desk.shot(page, "flow-1-new-document")
    page.get_by_role("button", name="Review", exact=True).click()
    desk.shot(page, "flow-2-review")
    page.get_by_role("button", name="Create document", exact=True).click()
    page.locator("#draft-editor").wait_for()


def flow(desk):
    context = desk.context()
    page = context.new_page()
    create(desk, page)
    editor_ready(page)
    assert "Synthetic Plaintiff One Inc." in editor_text(page), "the new document has the parties"
    print("ok - a new document opens in the editor")

    type_text(page, "FIRSTEDIT")
    save(page)
    print("ok - typed text is saved")

    # Apply changes the document and keeps the typed text.
    page.locator("[name='p.second_parties.0']").fill("Changed Defendant Ltd.")
    expect(page.locator("#draft-unapplied")).to_be_visible()
    desk.shot(page, "flow-3-unapplied")
    page.locator("#draft-apply").click()
    expect(page.locator("#draft-unapplied")).to_be_hidden(timeout=60_000)
    until(page, lambda: "Changed Defendant Ltd." in editor_text(page), "Apply did not change the open document")
    assert "FIRSTEDIT" in editor_text(page), "Apply keeps the typed text"
    print("ok - Apply updates the document and keeps the text")

    with page.expect_download() as word:
        page.locator(".draft-menu > summary").click()
        page.get_by_role("button", name="Download Word", exact=True).click()
    text = words(Path(word.value.path()).read_bytes())
    assert "FIRSTEDIT" in text and "Changed Defendant Ltd." in text and word.value.suggested_filename.endswith(".docx")
    with page.expect_download(timeout=90_000) as pdf:
        page.locator(".draft-menu > summary").click()
        page.get_by_role("button", name="Download PDF", exact=True).click()
    assert Path(pdf.value.path()).read_bytes().startswith(b"%PDF-") and pdf.value.suggested_filename.endswith(".pdf")
    print("ok - Word and PDF downloads")

    # Restore the version from before the first edit.
    tab(page, "Versions")
    desk.shot(page, "flow-4-versions")
    page.locator("[data-draft-restore]").last.click()
    expect(page.locator("#draft-message")).to_contain_text("is restored", timeout=60_000)
    until(page, lambda: "FIRSTEDIT" not in editor_text(page), "the restored text is not in the editor")
    print("ok - an earlier version is restored")

    # Share gets the file and keeps its own review step.
    page.locator(".draft-menu > summary").click()
    with context.expect_page() as opened:
        page.get_by_role("button", name="Open Word in Share", exact=True).click()
    share = opened.value
    until(share, lambda: share.evaluate("document.getElementById('share-files')?.files.length") == 1, "Share did not get the file")
    assert share.evaluate("document.getElementById('share-files').files[0].name").endswith(".docx")
    assert share.locator("#share-publish").is_hidden(), "nothing is published without review"
    desk.shot(share, "flow-5-share")
    share.close()
    print("ok - Share gets the file, and publishes nothing")

    # The session ends with unsaved text.
    type_text(page, "LOCKEDEDIT")
    context.clear_cookies()
    page.locator("#draft-save").click()
    expect(page.locator("#draft-locked")).to_be_visible()
    expect(page.locator("#draft-fields")).to_be_hidden()
    desk.shot(page, "flow-6-locked")
    page.locator("#draft-unlock").click()
    expect(page.locator("#draft-locked-state")).to_contain_text("not signed in")
    desk.sign_in(context)
    page.locator("#draft-unlock").click()
    expect(page.locator("#draft-locked")).to_be_hidden()
    expect(page.locator("#draft-state")).to_contain_text(re.compile("^Saved"), timeout=60_000)
    assert "LOCKEDEDIT" in editor_text(page)
    print("ok - unsaved text survives an ended session")

    # Two tabs change one document.
    other = context.new_page()
    open_document(other)
    editor_ready(other)
    type_text(other, "OTHERTAB")
    save(other)
    type_text(page, "MYTEXT")
    page.locator("#draft-save").click()
    expect(page.locator("#draft-conflict")).to_be_visible(timeout=60_000)
    desk.shot(page, "flow-7-conflict")
    page.get_by_role("button", name="Save my text as a new document").click()
    page.wait_for_url(ORIGIN + "/app/draft/open")
    editor_ready(page)
    until(page, lambda: "MYTEXT" in editor_text(page), "the new document does not have the text")
    assert "OTHERTAB" not in editor_text(page)
    print("ok - a conflict loses no text")

    identity = page.locator("#draft-editor").get_attribute("data-id")
    context.close()
    return identity


def looks(desk):
    for size in SIZES:
        for scheme in ("light", "dark"):
            context, name = desk.context(size, scheme), f"{size[0]}-{scheme}"
            page = context.new_page()
            page.goto(ORIGIN + "/app/draft")
            desk.fits(page, f"list {name}")
            buttons = page.get_by_role("button", name=re.compile("^(Open|Delete): "))
            for box in [button.bounding_box() for button in buttons.all()]:
                assert box["x"] + box["width"] <= size[0], f"list {name}: a button is outside the window"
            desk.shot(page, f"list-{name}")
            page.get_by_role("button", name="New proceeding", exact=True).click()
            page.wait_for_load_state()
            desk.fits(page, f"proceeding {name}")
            desk.shot(page, f"proceeding-{name}")
            open_document(page)
            editor_ready(page)
            page.wait_for_timeout(1500)
            desk.fits(page, f"editor {name}")
            box = page.locator("#wordcraft_canvas").bounding_box()
            assert box["width"] >= 300 and box["height"] >= 300, f"editor {name}: the document area is {box}"
            desk.shot(page, f"editor-{name}")
            context.close()
    print("ok - pages fit at 390, 1050 and 1600 px, light and dark")


def without_editor(desk):
    """The program files do not load, for example on an old browser."""
    context = desk.context()
    context.route("**/app/draft/editor/**", lambda route: route.abort())
    page = context.new_page()
    seen = len(desk.problems)
    open_document(page)
    expect(page.locator("#draft-failed")).to_be_visible(timeout=EDITOR_WAIT)
    expect(page.locator("#draft-apply")).to_be_enabled()
    with page.expect_download() as word:
        page.locator(".draft-menu > summary").click()
        page.get_by_role("button", name="Download Word", exact=True).click()
    assert "Synthetic Plaintiff One Inc." in words(Path(word.value.path()).read_bytes())
    desk.shot(page, "no-editor")
    context.close()
    # The browser reports the files that this check stopped.
    desk.problems[seen:] = [p for p in desk.problems[seen:] if "/app/draft/editor/" not in p]
    print("ok - without the editor, staff can get the Word file")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for name in ("--app-tests", "--draft-service", "--editor-dir", "--chromium", "--evidence"):
        parser.add_argument(name, required=True, type=Path)
    args = parser.parse_args()
    args.evidence.mkdir(parents=True, exist_ok=True)
    port, app_port = free_port(), free_port()
    with tempfile.TemporaryDirectory(prefix="draft-browser-") as folder:
        app = subprocess.Popen([args.app_tests, "--ignored", "--exact", "draft::serve_the_browser_test"], stdout=subprocess.DEVNULL,
                               env=dict(os.environ, DRAFT_BROWSER_EDITOR=str(args.editor_dir.resolve()),
                                        DRAFT_BROWSER_PROGRAM=str(args.draft_service.resolve()), DRAFT_BROWSER_PORT=str(app_port)))
        try:
            for _ in range(100):
                if app.poll() is not None:
                    raise SystemExit("the app stopped before it was ready")
                try:
                    socket.create_connection(("127.0.0.1", app_port), timeout=1).close()
                    break
                except OSError:
                    time.sleep(0.1)
            serve_tls(port, app_port, Path(folder))
            with sync_playwright() as playwright:
                browser = playwright.chromium.launch(executable_path=args.chromium, args=[
                    "--no-sandbox", "--ignore-certificate-errors", "--use-gl=angle", "--use-angle=swiftshader", "--enable-unsafe-swiftshader",
                    "--ignore-gpu-blocklist", f"--host-resolver-rules=MAP {HOST}:443 127.0.0.1:{port}, MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"])
                desk = Desk(browser, args.evidence)
                identity = flow(desk)
                looks(desk)
                without_editor(desk)
                browser.close()
        finally:
            app.kill()
            app.wait()
    outside = [a for a in desk.addresses if not a.startswith((ORIGIN, "data:", "blob:"))]
    assert not outside, f"requests to other places: {outside}"
    assert not any(identity in a for a in desk.addresses), "an address has a document ID"
    # A refused save answers 401 or 409, and the browser reports each one.
    unexpected = [p for p in desk.problems if not re.search(r"status of (401|409).*/app/draft/api/", p)]
    assert not unexpected, "\n".join(unexpected)
    print("Draft browser test PASSED")


if __name__ == "__main__":
    main()
