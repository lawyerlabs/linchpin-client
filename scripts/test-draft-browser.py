#!/usr/bin/env python3
"""Draft pages in a real browser: the real editor, Draft service and Apply program.

Auth, plugin access and Share are fakes of the app tests (services/app/tests/it/draft.rs). All
data is synthetic, and the browser can reach only this computer. Requires Playwright, pypdf,
Chromium and openssl. Build the programs first:

    cargo test -p linchpin-app -p linchpin-draft-service --test it --no-run
    cargo build -p linchpin-draft-service

--app-tests is the "it" test program of linchpin-app. --editor-dir is the bundle of linchpin-draft
(docs/operations/dev-images.md). This is browser automation, not a check by a person.

Each part has its own app, browser and document, so one run shows every part that fails. --only
runs the named parts.
"""

import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
import hashlib
import html
import io
import json
import os
from pathlib import Path
import re
import socket
import ssl
import subprocess
import tempfile
import threading
import time
import traceback
import urllib.request
import xml.etree.ElementTree as ET
import zipfile

import pypdf
from playwright.sync_api import Error as PlaywrightError, expect, sync_playwright

HOST = "firm.example.ts.net"
ORIGIN = f"https://{HOST}"
SESSION = "0123456789abcdef" * 4  # Ada
BO = "2" * 64
# A name with marks that HTML and Word also use.
PLAINTIFF = 'Synthétique & Søn <b>"One"</b> Inc.'
SIZES = [(390, 844), (1050, 900), (1600, 1000)]
EDITOR_WAIT = 90_000
W = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
# A prompt of the statement of claim.
PROMPT = "State the precise relief claimed"


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def pump(source, target, count=lambda size: None):
    try:
        while data := source.recv(65536):
            count(len(data))
            target.sendall(data)
    except OSError:
        pass
    for sock in (source, target):
        try:
            sock.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass


def serve_tls(port, app_port, folder, count):
    """The session cookie needs HTTPS, and the app has only HTTP. Returns the hash of the public key of the certificate."""
    subprocess.run(["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes", "-days", "1",
                    "-subj", f"/CN={HOST}", "-keyout", folder / "key", "-out", folder / "cert"], check=True, capture_output=True)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(folder / "cert", folder / "key")
    listener = socket.create_server(("127.0.0.1", port))
    public = subprocess.run(["openssl", "x509", "-in", folder / "cert", "-pubkey", "-noout"], check=True, capture_output=True, text=True).stdout
    key = base64.b64encode(hashlib.sha256(ssl.PEM_cert_to_DER_cert(public.replace("PUBLIC KEY", "CERTIFICATE"))).digest()).decode()

    def one(raw):
        try:
            client = context.wrap_socket(raw, server_side=True)
            app = socket.create_connection(("127.0.0.1", app_port))
        except OSError:
            raw.close()
            return
        threading.Thread(target=pump, args=(client, app), daemon=True).start()
        pump(app, client, count)

    def loop():
        while True:
            threading.Thread(target=one, args=(listener.accept()[0],), daemon=True).start()

    threading.Thread(target=loop, daemon=True).start()
    return key


def words(docx):
    with zipfile.ZipFile(io.BytesIO(docx)) as package:
        return html.unescape("".join(re.findall(r"<w:t(?: [^>]*)?>([^<]*)", package.read("word/document.xml").decode())))


def tags(docx):
    """The tag and the text of each control that Draft made, in order."""
    with zipfile.ZipFile(io.BytesIO(docx)) as parts:
        body = ET.fromstring(parts.read("word/document.xml"))
    found = []
    for control in body.iter(W + "sdt"):
        tag = control.find(f"{W}sdtPr/{W}tag")
        if tag is not None and tag.get(W + "val").startswith(("part:", "fixed:", "prompt:", "field:")):
            found.append((tag.get(W + "val"), "".join(text.text or "" for text in control.iter(W + "t"))))
    assert len(found) > 10, found
    return found


def without_marker(docx, tag):
    """The same file without the control that has this tag. The text of the control stays."""
    out = io.BytesIO()
    with zipfile.ZipFile(io.BytesIO(docx)) as old, zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as new:
        for name in old.namelist():
            part = old.read(name)
            if name == "word/document.xml":
                part, count = re.subn(rf'<w:sdt><w:sdtPr>(?:(?!</w:sdtPr>).)*<w:tag w:val="{tag}"/>.*?<w:sdtContent>(.*?)</w:sdtContent></w:sdt>'.encode(), rb"\1", part, flags=re.S)
                assert count == 1, f"{tag}: {count} controls"
            new.writestr(name, part)
    return out.getvalue()


def locked(docx):
    """The tag and the exact text of each locked part and field, in order."""
    word = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
    with zipfile.ZipFile(io.BytesIO(docx)) as package:
        body = ET.fromstring(package.read("word/document.xml"))
    found = []
    for control in body.iter(word + "sdt"):
        about, content = control.find(word + "sdtPr"), control.find(word + "sdtContent")
        lock, tag = about.find(word + "lock"), about.find(word + "tag")
        if lock is not None and lock.get(word + "val") in ("sdtContentLocked", "contentLocked"):
            paragraphs = ["".join(text.text or "" for text in p.iter(word + "t")) for p in content.iter(word + "p")]
            text = "\n".join(paragraphs) if paragraphs else "".join(text.text or "" for text in content.iter(word + "t"))
            found.append((tag.get(word + "val") if tag is not None else "", text))
    return found


class Desk:
    def __init__(self, playwright, options, evidence, part, app_port):
        self.playwright, self.options, self.evidence, self.part, self.problems, self.addresses = playwright, options, evidence, part, [], []
        self.app_port, self.notes = app_port, []
        # The app sends this many bytes to the browser.
        self.received = 0
        self.browser = self.start()
        # A refused save answers 401 or 409, and the browser reports each one.
        self.refusals = {401, 409}
        self.document = None

    def count(self, size):
        self.received += size

    def start(self):
        return self.playwright.chromium.launch(**self.options)

    def world(self, change):
        """Changes the fakes behind the app (`serve_the_browser_test`)."""
        urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:{self.app_port}/browser-test/{change}", method="POST"), timeout=10).close()

    def context(self, size=(1600, 1000), scheme="light", session=SESSION):
        context = self.browser.new_context(ignore_https_errors=True, accept_downloads=True, color_scheme=scheme,
                                           viewport={"width": size[0], "height": size[1]}, has_touch=size[0] < 500)
        context.on("page", self.watch)
        self.sign_in(context, session)
        return context

    def sign_in(self, context, session=SESSION):
        context.add_cookies([{"name": "__Host-auth-session", "value": session, "url": ORIGIN + "/", "secure": True}])

    def watch(self, page):
        page.on("pageerror", lambda error: self.problems.append(f"page error: {error}"))
        page.on("console", lambda m: self.problems.append(f"console: {m.text} {m.location.get('url')}") if m.type == "error" else None)
        page.on("request", lambda request: self.addresses.append(request.url))

    def shot(self, page, name):
        path = self.evidence / f"{self.part}-{name}.png"
        try:
            page.screenshot(path=path)
        except PlaywrightError:  # Chromium can refuse one picture on a busy computer.
            page.wait_for_timeout(1000)
            page.screenshot(path=path)

    def fits(self, page, name):
        wide, seen = page.evaluate("[document.scrollingElement.scrollWidth, innerWidth]")
        assert wide <= seen, f"{name}: the page is {wide} px wide in a window of {seen} px"


def editor_text(page):
    return page.evaluate("async () => JSON.stringify(await window.wordcraft.docInspect())")


def inner_text(page):
    """The words of the document, without the JSON around them."""
    return page.evaluate("async () => (await window.wordcraft.docInspect()).blocks.map((block) => block.text || '').join('\\n')")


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
    """Type into the prompt below MATERIAL FACTS. The court text and the headings are locked."""
    box = page.locator("#wordcraft_canvas").bounding_box()
    # The editor is a canvas: it has no element to find. From the top, this scroll always shows the prompt here.
    x, y = box["x"] + box["width"] / 2, box["y"] + 297
    page.mouse.move(x, y)
    for distance in (-9000, 1500):
        page.mouse.wheel(0, distance)
        page.wait_for_timeout(1500)
    page.mouse.click(x, y)
    page.wait_for_timeout(500)
    page.keyboard.press("End")
    page.evaluate("""() => {
      window.testSawChange = false;
      document.getElementById('wordcraft_canvas').addEventListener('wordcraft:dirty', (event) => { window.testSawChange ||= event.detail.dirty; });
    }""")
    page.keyboard.type(f" {text}")
    until(page, lambda: text in editor_text(page), f"{text!r} is not in the editor", 20)
    # The automatic save can save the text before this line runs.
    until(page, lambda: page.evaluate("window.testSawChange || document.getElementById('draft-state').innerText.startsWith('Not saved')"),
          "the page did not see the change")


def save(page):
    page.locator("#draft-save").click()
    expect(page.locator("#draft-state")).to_contain_text(re.compile("^Saved"), timeout=60_000)


def tool(page, name):
    """The strip on the right opens the panel with this view."""
    page.locator(".tool-strip").get_by_role("button", name=name, exact=True).click()


def field(page, name):
    """A field of a panel. It opens the panel and the group that have the field."""
    place = page.locator(f"[name='{name}']")
    if name.startswith("d.") and not page.locator("#draft-details").is_visible():
        tool(page, "To finish")
    if not place.is_visible():
        page.locator(f".setup-step:has([name='{name}']) > summary").click()
    expect(place).to_be_visible()
    return place


def settled(page):
    """The page finished its present work."""
    expect(page.locator("#draft-state")).not_to_contain_text("…", timeout=60_000)


def new_document(page, kind="Statement of Claim"):
    """One click on a kind makes the document and opens it. There is no case yet."""
    page.goto(ORIGIN + "/app/draft")
    page.get_by_role("button", name="New document", exact=True).click()
    page.get_by_role("button", name=kind, exact=True).click()
    page.locator("#draft-editor").wait_for()
    editor_ready(page)


def fill_case(page, first="Synthetic Plaintiff One Inc."):
    """The fields of a new case, in the Case tab of a statement of claim."""
    expect(page.get_by_role("heading", name="New case", exact=True)).to_be_visible()
    field(page, "p.court_name").select_option("scj")
    # Some choices draw the groups again.
    settled(page)
    for name, value in {
        "court_location": "Toronto", "court_file_number": "SYN-0001", "first_parties.0": first,
        "second_parties.0": "Synthetic Defendant Ltd.", "firm_name": "Synthetic Law Firm LLP",
        "lawyer_address": "1 Test Street\nToronto, Ontario\nX0X 0X0", "lawyer_name": "Synthetic Lawyer",
        "lawyer_lso_number": "00000A", "lawyer_phone": "416-555-0100", "lawyer_email": "lawyer@example.invalid",
    }.items():
        field(page, f"p.{name}").fill(value)
    field(page, "p.lawyer_for").select_option("first")
    settled(page)


def save_case(page):
    """Saves the case. This also puts its values in the open document."""
    page.locator("#draft-case [data-draft-case='save']").click()
    expect(page.locator("#draft-case-unsaved")).to_be_hidden(timeout=60_000)
    expect(page.locator("#draft-state")).to_contain_text(re.compile("^Saved"), timeout=60_000)


def apply(page):
    page.locator("#draft-apply").click()
    expect(page.locator("#draft-unapplied")).to_be_hidden(timeout=60_000)
    settled(page)


def in_case(page, kind, party):
    """A new document from the list, for a case that is there already. Gives the bytes that the page gets."""
    page.goto(ORIGIN + "/app/draft")
    page.get_by_role("button", name=f"New document: {party}").click()
    with page.expect_response("**/app/draft/api/open", timeout=EDITOR_WAIT) as opened:
        page.get_by_role("button", name=kind, exact=True).click()
    file = base64.b64decode(opened.value.json()["docx"])
    editor_ready(page)
    return file


def pdf_words(pdf):
    return " ".join(" ".join(page.extract_text() for page in pypdf.PdfReader(io.BytesIO(pdf)).pages).split())


def open_document(page):
    """Opens the newest statement of claim of the list. Gives the bytes that the page gets."""
    page.goto(ORIGIN + "/app/draft")
    return open_from_list(page)


def open_from_list(page, name="Statement of Claim"):
    with page.expect_response("**/app/draft/api/open", timeout=EDITOR_WAIT) as opened:
        page.get_by_role("button", name=re.compile(f"^Open: {re.escape(name)}")).first.click()
    return base64.b64decode(opened.value.json()["docx"])


def refused(page, words):
    """Saves, and the server refuses. The page says so and keeps the text."""
    page.locator("#draft-save").click()
    expect(page.locator("#draft-state")).to_contain_text("Unable to save.", timeout=60_000)
    expect(page.locator("#draft-state")).to_contain_text(words)


def create(desk, session=SESSION):
    """A context and a page with a new document and its new case in the editor."""
    context = desk.context(session=session)
    page = context.new_page()
    new_document(page)
    desk.document = page.locator("#draft-editor").get_attribute("data-id")
    desk.shot(page, "new-document")
    fill_case(page)
    desk.shot(page, "new-case")
    save_case(page)
    until(page, lambda: "Synthetic Plaintiff One Inc." in editor_text(page), "the document does not have the parties of the case")
    return context, page


def edit(desk):
    """Type, save, reload, Apply and download."""
    _, page = create(desk)
    type_text(page, "FIRSTEDIT")
    save(page)
    tool(page, "Versions")
    expect(page.locator("[data-draft-restore='1']")).to_be_visible()
    # The browser sends the create form again. It opens the same document.
    page.reload()
    editor_ready(page)
    assert page.locator("#draft-editor").get_attribute("data-id") == desk.document, "a reload opens another document"
    until(page, lambda: "FIRSTEDIT" in editor_text(page), "the saved text is not there after a reload")

    # Discard brings the saved value back. Save case changes the document and keeps the typed text.
    field(page, "p.second_parties.0").fill("Unwanted Defendant Ltd.")
    expect(page.locator("#draft-case-unsaved")).to_be_visible()
    page.get_by_role("button", name="Discard the changes to the case", exact=True).click()
    expect(page.locator("#draft-case-unsaved")).to_be_hidden(timeout=60_000)
    expect(page.locator("[name='p.second_parties.0']")).to_have_value("Synthetic Defendant Ltd.")
    field(page, "p.second_parties.0").fill("Changed Defendant Ltd.")
    expect(page.locator("#draft-case-unsaved")).to_be_visible()
    desk.shot(page, "case-unsaved")
    save_case(page)
    until(page, lambda: "Changed Defendant Ltd." in editor_text(page), "Save case did not change the open document")
    assert "FIRSTEDIT" in editor_text(page), "Save case keeps the typed text"

    assert PROMPT in editor_text(page), "the document has a prompt that nobody replaced"
    with page.expect_download() as word:
        page.locator(".draft-menu > summary").click()
        page.get_by_role("button", name="Download Word", exact=True).click()
    text = words(Path(word.value.path()).read_bytes())
    assert PROMPT not in text, "the Word file has a prompt"
    assert "FIRSTEDIT" in text and "Changed Defendant Ltd." in text and word.value.suggested_filename.endswith(".docx")
    with page.expect_download(timeout=90_000) as pdf:
        page.locator(".draft-menu > summary").click()
        page.get_by_role("button", name="Download PDF", exact=True).click()
    file = Path(pdf.value.path()).read_bytes()
    assert file.startswith(b"%PDF-") and pdf.value.suggested_filename.endswith(".pdf")
    text = pdf_words(file)
    assert "Changed Defendant Ltd." in text and PROMPT not in text, "the PDF has a prompt, or not the text of the document"
    assert PROMPT in editor_text(page), "a download changed the document"


def outline(desk):
    """The outline follows the text and goes to a heading, also with only a keyboard."""
    _, page = create(desk)
    page.locator("#draft-workspace-outline-tab").click()
    rows = page.locator("#draft-headings button")
    assert rows.count() >= 2, "the outline does not have the headings"
    expect(page.locator("#draft-outline-state")).to_have_text("")
    def place():
        return page.evaluate("""async () => {
          const {blocks, selection} = await window.wordcraft.docInspect();
          return blocks.find((block) => block.index === selection.focus.path[0]).text.replace(/\\s+/g, ' ').trim();
        }""")
    def picture():
        page.wait_for_timeout(1500)
        return page.locator("#wordcraft_canvas").screenshot()
    first, last = rows.first.inner_text(), rows.last.inner_text()
    rows.first.click()
    until(page, lambda: place() == first, "the outline did not go to the first heading", 20)
    top = picture()
    rows.last.focus()
    page.keyboard.press("Enter")
    until(page, lambda: place() == last, "the keyboard did not go to the last heading", 20)
    assert page.evaluate("document.activeElement.closest('#draft-canvas') !== null"), "the focus is not in the document"
    assert picture() != top, "the document did not scroll to the heading"
    desk.shot(page, "outline")

    # A heading that a person makes is in the outline.
    type_text(page, "OWNHEADING")
    page.keyboard.press("Control+Alt+1")
    page.wait_for_timeout(500)
    page.locator("#draft-workspace-outline-tab").click()
    rows.first.focus()
    expect(rows.filter(has_text="OWNHEADING")).to_have_count(1, timeout=20_000)

    tool(page, "Versions")
    crowded = page.locator(".product-tools .product-tablist button").evaluate_all(
        "tabs => tabs.filter(tab => tab.scrollWidth > tab.clientWidth).map(tab => tab.textContent)")
    assert not crowded, f"tabs without space for their names: {crowded}"


def research(desk):
    """Research sends only the typed words, and a citation goes in and out with its source."""
    _, page = create(desk)
    sent = []
    page.on("request", lambda request: sent.append((request.url.rsplit("/", 1)[-1], request.post_data)) if "/draft/api/" in request.url else None)
    text, link = 'Synthetic One v. "Two", 2099 ONSC 1 (CanLII)', "https://www.example.org/case?a=1&b=2"
    sources = page.locator("#draft-sources a")

    tool(page, "Research")
    field = page.get_by_label("Query <u>text</u>")
    expect(field).to_be_visible(timeout=20_000)
    field.fill("typed words")
    field.press("Enter")
    page.wait_for_timeout(1000)
    assert [name for name, _ in sent if name == "research_run"] == [], "typing or Enter sent a search"
    expect(page.locator("#draft-unapplied")).to_be_hidden()
    expect(page.locator("#draft-state")).to_contain_text(re.compile("^Saved"))
    find = page.get_by_role("button", name="Find", exact=True)
    find.click()
    expect(page.get_by_text("Retrieved, not verified.")).to_be_visible(timeout=20_000)
    bodies = [json.loads(body) for name, body in sent if name == "research_run"]
    assert len(bodies) == 1 and set(bodies[0]) == {"package", "revision", "action", "values"}, bodies
    assert bodies[0]["values"] == {"f:query": "typed words"}, bodies
    desk.shot(page, "result")

    # The cursor of a new document is in the locked heading.
    insert = page.get_by_role("button", name=f"Insert citation: {text}", exact=True)
    insert.click()
    expect(page.locator("#draft-research-state")).to_contain_text("The citation cannot go here.")
    type_text(page, "MYWORDS")
    insert.click()
    until(page, lambda: "MYWORDS" + text in inner_text(page), "the citation is not at the cursor", 20)
    desk.shot(page, "inserted")
    save(page)
    tool(page, "To finish")
    expect(sources).to_have_count(1)
    expect(sources).to_have_attribute("href", link)

    # One Undo removes the citation, and the next save removes its source.
    page.locator("#wordcraft_canvas").focus()
    page.keyboard.press("Control+z")
    until(page, lambda: text not in inner_text(page), "Undo did not remove the citation", 20)
    assert "MYWORDS" in inner_text(page), "Undo removed more than the citation"
    save(page)
    expect(sources).to_have_count(0)
    page.locator("#wordcraft_canvas").focus()
    page.keyboard.press("Control+y")
    until(page, lambda: text in inner_text(page), "Redo did not bring the citation back", 20)
    save(page)
    expect(sources).to_have_count(1)

    # It is all there after the document opens again, and in the Word file.
    page.reload()
    editor_ready(page)
    until(page, lambda: "MYWORDS" + text in inner_text(page), "the citation is not there after a reload")
    expect(sources).to_have_attribute("href", link)
    with page.expect_download() as word:
        page.locator(".draft-menu > summary").click()
        page.get_by_role("button", name="Download Word", exact=True).click()
    with zipfile.ZipFile(word.value.path()) as package:
        assert link.replace("&", "&amp;") in package.read("word/_rels/document.xml.rels").decode(), "the Word file does not have the link"


LOOKUPS = {
    "firm.canlii": {
        "research_case": {"database_id": "onsc", "case_id": "2099onsc1"},
        "graph_case": {"database_id": "onsc", "case_id": "2099onsc2"},
        "research_statute": {"database_id": "ons", "statute_id": "synthetic-statute"},
    },
    "firm.legalx": {
        "search_cases": {"case_words": "synthetic case terms"},
        "case_brief": {"citation": "2099 ONSC 1"},
        "search_legislation": {"law_words": "synthetic law terms"},
        "read_provision": {"act": "synthetic-act", "provision": "s. 42"},
    },
}


def open_research(page):
    mobile = page.viewport_size["width"] < 500
    if mobile:
        page.locator(".rail-toggle").click()
    launch = page.locator((".rail-tools" if mobile else ".strip-app-tools") + ' [aria-controls="tool-research"]')
    expect(launch).to_be_visible()
    launch.press("Enter")
    expect(page.locator("#tool-research h2")).to_be_focused()
    expect(page.locator("#tool-research")).to_have_count(1)
    expect(page.locator('[data-panel-id="research"]')).to_have_count(0)
    return launch


def lookup(page, package, action):
    panel = page.locator("#tool-research")
    panel.locator("#research-provider").select_option(package)
    panel.locator("#research-action").select_option(action)
    inputs = LOOKUPS[package][action]
    expect(panel.locator("[data-research-field]:visible")).to_have_count(len(inputs))
    for key, value in inputs.items():
        panel.locator(f'[data-research-field="f:{key}"]:visible').fill(value)
    submit = panel.locator("[data-research-run]:visible")
    expect(submit).to_have_attribute("data-research-run", action)
    expect(submit.locator("..")).to_contain_text("https://demo.internal.example/v1/action")
    with page.expect_response(lambda r: r.url == ORIGIN + "/app/research" and r.request.method == "POST") as sent:
        submit.press("Enter")
    reply = sent.value
    assert reply.status == 200
    body = reply.request.post_data_json
    assert set(body) == {"package", "revision", "action", "values"} and body["package"] == package and body["action"] == action
    assert body["values"] == {"f:" + key: value for key, value in inputs.items()}
    result = panel.locator("[data-research-result]:visible")
    operation = package.removeprefix("firm.") + "." + action
    for words in ("Retrieved, not verified.", "Demo source", operation, "2026-12-23T10:00:00Z", "This list is not complete."):
        expect(result).to_contain_text(words)
    expect(result.locator("a")).to_have_attribute("href", "https://www.canlii.org/en/synthetic")
    return {"version": 2, "operation": operation, "inputs": inputs}


def panel_shot(desk, page, name):
    panel = page.locator("#tool-research")
    desk.fits(page, name)
    assert panel.evaluate("p => p.scrollWidth <= p.clientWidth"), name
    tree = panel.aria_snapshot()
    assert 'heading "Research"' in tree and 'button "Close Research"' in tree, tree
    (desk.evidence / f"{desk.part}-{name}.aria.txt").write_text(tree)
    desk.shot(page, name)


def shared_research(desk):
    """Direct lookup uses the real plugin service and no Assistant or model."""
    expected = []
    for size in (SIZES[-1], SIZES[0]):
        page = desk.context(size).new_page()
        for path in ("", "sign/drafts", "sign", "share", "draft", "plugins/firm.canlii", "plugins/firm.legalx"):
            assert page.goto(ORIGIN + "/app/" + path).status == 200, path
            launch = open_research(page)
            if not path:
                for package, actions in LOOKUPS.items():
                    for action in actions:
                        expected.append(lookup(page, package, action))
                        expect(page.locator("[data-research-insert]")).to_have_count(0)
                        if action in ("research_case", "read_provision"):
                            panel_shot(desk, page, f"{size[0]}-{action}")
            page.keyboard.press("Escape")
            expect(page.locator("#tool-research")).to_be_hidden()
            expect(launch).to_be_focused()
    assert not any("/assistant/" in url or "/chat/" in url or "/mcp/" in url for url in desk.addresses)
    with urllib.request.urlopen(f"http://127.0.0.1:{desk.app_port}/browser-test/research", timeout=10) as response:
        proof = json.load(response)
    assert [json.loads(request) for request in proof["requests"]] == expected
    audit = proof["audit"]["events"]
    results = [row for row in audit if row["decision"] == "result"]
    assert len(results) == len(expected) and all(row["actor"] == proof["staff"] for row in results)
    assert all(value not in json.dumps(audit) for request in expected for value in request["inputs"].values())
    desk.notes.append(f"{len(results)} exact requests and staff audit entries, no terms in audit.")


def research_session(desk):
    """A shared panel must preserve Draft's leave prompt and clear its results on session lock."""
    context, page = create(desk)
    type_text(page, "LOCKEDEDIT")
    with page.expect_event("dialog", timeout=5000) as prompt:
        page.once("dialog", lambda dialog: dialog.dismiss())
        page.locator('.app-rail a[href="/app/"]').click(no_wait_after=True)
    assert prompt.value.type == "beforeunload"
    assert "LOCKEDEDIT" in editor_text(page)
    launch = open_research(page)
    lookup(page, "firm.canlii", "research_case")
    context.clear_cookies()
    page.locator("#draft-save").click()
    expect(page.locator("#draft-locked")).to_be_visible()
    expect(page.locator("#tool-research")).to_be_hidden()
    expect(launch).to_be_hidden()
    expect(page.locator("#tool-research [data-research-content]")).to_be_empty()
    desk.sign_in(context)
    page.locator("#draft-unlock").click()
    expect(page.locator("#draft-locked")).to_be_hidden()
    expect(page.locator("#draft-state")).to_contain_text(re.compile("^Saved"), timeout=60_000)
    assert "LOCKEDEDIT" in editor_text(page)
    open_research(page)
    expect(page.locator('[data-research-field="f:case_id"]')).to_have_value("")
    expect(page.locator("#tool-research [data-research-insert]")).to_have_count(0)


def shared_insertion(desk, package, action):
    """Inserting a reviewed result is one editor change, including its provenance."""
    _, page = create(desk)
    text, link = 'Synthetic One v. "Two", 2099 ONSC 1 (CanLII)', "https://www.canlii.org/en/synthetic"
    sources = page.locator("#draft-sources a")
    open_research(page)
    expected = lookup(page, package, action)
    panel = page.locator("#tool-research")
    insert = panel.get_by_role("button", name=f"Insert citation: {text}", exact=True)
    expect(insert).to_have_attribute("data-url", link)
    assert text not in inner_text(page)
    panel_shot(desk, page, "review")
    insert.click()
    expect(panel.get_by_role("status")).to_contain_text("The citation cannot go here.")
    assert text not in inner_text(page)
    type_text(page, "MYWORDS")
    insert.click()
    until(page, lambda: "MYWORDS" + text in inner_text(page), "the approved citation did not land at the cursor", 20)
    expect(panel).to_be_hidden()
    save(page)
    tool(page, "To finish")
    expect(sources).to_have_attribute("href", link)
    page.locator("#wordcraft_canvas").focus()
    page.keyboard.press("Control+z")
    until(page, lambda: text not in inner_text(page), "one undo should remove exactly the citation", 20)
    assert "MYWORDS" in inner_text(page)
    save(page)
    expect(sources).to_have_count(0)
    page.locator("#wordcraft_canvas").focus()
    page.keyboard.press("Control+y")
    until(page, lambda: text in inner_text(page), "one redo should restore the citation", 20)
    save(page)
    page.reload()
    editor_ready(page)
    until(page, lambda: "MYWORDS" + text in inner_text(page), "the saved citation is missing after reload")
    expect(sources).to_have_attribute("href", link)
    with page.expect_download() as word:
        page.locator(".draft-menu > summary").click()
        page.get_by_role("button", name="Download Word", exact=True).click()
    with zipfile.ZipFile(word.value.path()) as exported:
        assert link in exported.read("word/_rels/document.xml.rels").decode()
    with urllib.request.urlopen(f"http://127.0.0.1:{desk.app_port}/browser-test/research", timeout=10) as response:
        assert [json.loads(request) for request in json.load(response)["requests"]] == [expected]


def restore(desk):
    """Restore the version from before the first edit, type again, and give the file to Share."""
    context, page = create(desk)
    type_text(page, "FIRSTEDIT")
    save(page)
    tool(page, "Versions")
    desk.shot(page, "versions")
    # The first version is from before the document had a case.
    page.locator("[data-draft-restore='2']").click()
    expect(page.locator("#draft-message")).to_contain_text("is restored", timeout=60_000)
    until(page, lambda: "FIRSTEDIT" not in editor_text(page), "the restored text is not in the editor")
    page.get_by_role("button", name="Close Document tools", exact=True).click()
    type_text(page, "SECONDEDIT")
    save(page)

    # Share gets the file and keeps its own review step.
    page.locator(".draft-menu > summary").click()
    with context.expect_page() as opened:
        page.get_by_role("button", name="Open Word in Share", exact=True).click()
    share = opened.value
    until(share, lambda: share.evaluate("document.getElementById('share-files')?.files.length") == 1, "Share did not get the file")
    assert share.evaluate("document.getElementById('share-files').files[0].name").endswith(".docx")
    assert share.locator("#share-publish").is_hidden(), "nothing is published without review"
    desk.shot(share, "share")
    share.close()


def session(desk):
    """The session ends with unsaved text."""
    context, page = create(desk)
    type_text(page, "LOCKEDEDIT")
    context.clear_cookies()
    page.locator("#draft-save").click()
    expect(page.locator("#draft-locked")).to_be_visible()
    expect(page.locator("#draft-fields")).to_be_hidden()
    desk.shot(page, "locked")
    page.locator("#draft-unlock").click()
    expect(page.locator("#draft-locked-state")).to_contain_text("not signed in")
    desk.sign_in(context)
    page.locator("#draft-unlock").click()
    expect(page.locator("#draft-locked")).to_be_hidden()
    expect(page.locator("#draft-state")).to_contain_text(re.compile("^Saved"), timeout=60_000)
    assert "LOCKEDEDIT" in editor_text(page)


def conflict(desk):
    """Two tabs change one document."""
    context, page = create(desk)
    other = context.new_page()
    open_document(other)
    editor_ready(other)
    type_text(other, "OTHERTAB")
    save(other)
    type_text(page, "MYTEXT")
    page.locator("#draft-save").click()
    expect(page.locator("#draft-conflict")).to_be_visible(timeout=60_000)
    desk.shot(page, "conflict")
    page.get_by_role("button", name="Save my text as a new document").click()
    page.wait_for_url(ORIGIN + "/app/draft/open")
    editor_ready(page)
    until(page, lambda: "MYTEXT" in editor_text(page), "the new document does not have the text")
    assert "OTHERTAB" not in editor_text(page)


def looks(desk, size):
    """The pages fit the window, light and dark."""
    create(desk)
    for scheme in ("light", "dark"):
        context, name = desk.context(size, scheme), f"{size[0]}-{scheme}"
        page = context.new_page()
        page.goto(ORIGIN + "/app/draft")
        desk.fits(page, f"list {name}")
        buttons = page.get_by_role("button", name=re.compile("^(Open|Delete): "))
        boxes = [button.bounding_box() for button in buttons.all()]
        for box in boxes:
            assert box["x"] + box["width"] <= size[0], f"list {name}: a button is outside the window"
        for one, two in zip(boxes, boxes[1:]):
            space = max(two["x"] - one["x"] - one["width"], two["y"] - one["y"] - one["height"])
            assert space >= 8, f"list {name}: two buttons are {space} pixels apart"
        desk.shot(page, f"list-{name}")
        page.get_by_role("button", name="New document", exact=True).click()
        expect(page.get_by_role("heading", name="Start or answer a case")).to_be_visible()
        desk.fits(page, f"choices {name}")
        desk.shot(page, f"choices-{name}")
        open_document(page)
        editor_ready(page)
        page.wait_for_timeout(1500)
        desk.fits(page, f"editor {name}")
        opener = page.get_by_role("button", name="To finish" if size[0] < 700 else "Versions", exact=True)
        expect(opener).to_be_visible()
        box = page.locator("#wordcraft_canvas").bounding_box()
        assert box["width"] >= 300 and box["height"] >= 300, f"editor {name}: the document area is {box}"
        desk.shot(page, f"editor-{name}")
        if size[0] < 700:
            page.get_by_role("button", name="Case", exact=True).click()
            expect(page.locator("#draft-case")).to_be_visible()
            desk.fits(page, f"case {name}")
            desk.shot(page, f"case-{name}")
            page.locator("#draft-workspace-outline-tab").click()
            desk.fits(page, f"outline {name}")
            desk.shot(page, f"outline-{name}")
            page.locator("#draft-headings button").last.click()
            expect(page.locator("#draft-headings")).to_be_hidden()
            expect(page.locator("#wordcraft_canvas")).to_be_in_viewport()
            page.wait_for_timeout(1500)
            desk.shot(page, f"heading-{name}")
        context.close()


def without_editor(desk):
    """The program files do not load, for example on an old browser."""
    create(desk)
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


def people(desk):
    """Bo makes a document and opens it on a second device. Ada uses it while she has a Draft link."""
    desk.refusals |= {403, 404}
    _, page = create(desk, BO)
    type_text(page, "BOTEXT")
    with page.expect_request("**/app/draft/api/save") as sent:
        save(page)
    saved = base64.b64decode(sent.value.post_data_json["docx"])
    page.goto(ORIGIN + "/app/draft")
    page.close()
    page = desk.context(session=BO).new_page()
    assert open_document(page) == saved, "the second device gets another file"
    editor_ready(page)
    until(page, lambda: "BOTEXT" in editor_text(page), "the second device does not have the text")

    # Ada has no link: she sees nothing of Bo.
    ada = desk.context().new_page()
    ada.goto(ORIGIN + "/app/draft")
    expect(ada.get_by_text("There are no documents.")).to_be_visible()
    expect(ada.get_by_label("Whose documents")).to_have_count(0)
    desk.world("linked")
    ada.reload()
    with ada.expect_navigation():
        ada.get_by_label("Whose documents").select_option(index=1)
    open_from_list(ada)
    editor_ready(ada)
    type_text(ada, "ADATEXT")
    save(ada)

    # Bo has the older revision. Both texts stay.
    type_text(page, "BOLATE")
    page.locator("#draft-save").click()
    expect(page.locator("#draft-conflict")).to_be_visible(timeout=60_000)
    assert "BOLATE" in editor_text(page), "a conflict lost the text"
    page.once("dialog", lambda dialog: dialog.accept())
    with page.expect_navigation():
        page.get_by_role("button", name="Open the newer version and lose my changes").click()
    editor_ready(page)
    until(page, lambda: "ADATEXT" in editor_text(page) and "BOLATE" not in editor_text(page), "Bo does not have the text of Ada")

    # Bo ends the link while Ada has text that is not saved.
    type_text(ada, "ADALATE")
    desk.world("not-linked")
    refused(ada, "")
    assert "ADALATE" in editor_text(ada), "a refused save lost the text"
    desk.shot(ada, "no-link")
    ada.close(run_before_unload=False)

    # Restore the first version, delete the document and recover it.
    tool(page, "Versions")
    page.locator("[data-draft-restore='2']").click()
    expect(page.locator("#draft-message")).to_contain_text("is restored", timeout=60_000)
    until(page, lambda: "BOTEXT" not in editor_text(page), "the first version is not in the editor")
    before = open_document(page)
    editor_ready(page)
    page.goto(ORIGIN + "/app/draft")
    page.get_by_role("button", name=re.compile("^Delete: Statement of Claim")).click()
    page.get_by_role("button", name="Delete", exact=True).click()
    expect(page.get_by_text("There are no documents in this case.")).to_be_visible()
    page.get_by_text("Deleted items", exact=True).click()
    page.get_by_role("button", name=re.compile("^Recover: ")).click()
    expect(page.get_by_text("The item is recovered.")).to_be_visible()
    assert open_from_list(page) == before, "the recovered document is another file"
    editor_ready(page)


def documents(desk):
    """One case gives each kind of document. A later change to it changes no document until a person says so."""
    page = desk.context().new_page()
    new_document(page)
    fill_case(page, PLAINTIFF)
    save_case(page)
    page.goto(ORIGIN + "/app/draft")
    page.get_by_role("button", name=f"New document: {PLAINTIFF}").click()
    kinds = page.locator(".draft-kinds button").all_inner_texts()
    assert len(kinds) >= 4 and "Notice of Application" not in kinds, kinds
    page.goto(ORIGIN + "/app/draft")
    page.get_by_role("button", name=re.compile("^Delete: Statement of Claim")).click()
    page.get_by_role("button", name="Delete", exact=True).click()
    made, unfinished = {}, 0

    for number, kind in enumerate(kinds):
        made[kind] = in_case(page, kind, PLAINTIFF)
        # The editor permits a new paragraph above the locked heading of each kind.
        page.locator("#wordcraft_canvas").focus()
        page.evaluate("window.wordcraft.execute('edit.goto', {paragraph: 1})")
        page.keyboard.press("Enter")
        page.keyboard.press("ArrowUp")
        page.keyboard.type("STAFFWORDS")
        until(page, lambda: "STAFFWORDS" in editor_text(page) and "Not saved" in page.locator("#draft-state").inner_text(), f"{kind}: the editor did not take the words")
        save(page)
        page.goto(ORIGIN + "/app/draft")
        saved = open_from_list(page, kind + " - ")
        assert "STAFFWORDS" in words(saved) and tags(saved) == tags(made[kind]), f"{kind}: a save in the editor changed the controls"
        made[kind] = saved
        editor_ready(page)
        assert PLAINTIFF in words(made[kind]), f"{kind}: the file does not have the party as it was typed"
        until(page, lambda: json.dumps(PLAINTIFF, ensure_ascii=False)[1:-1] in editor_text(page), f"{kind}: the editor does not have the party as it was typed")
        unfinished += page.locator("#draft-details [data-draft-go]").count() > 0
        desk.shot(page, f"kind-{number}")

    page.goto(ORIGIN + "/app/draft")
    # The affidavits need more details. A document without them can be saved, and the list says so.
    assert unfinished, "each document has all its values"
    expect(page.get_by_role("cell", name=re.compile("^[0-9]+ to finish$"))).to_have_count(unfinished)
    desk.shot(page, "list")

    # The case changes in one document. The others keep their files, and each one asks.
    first, second, *others = kinds
    open_from_list(page, first + " - ")
    editor_ready(page)
    field(page, "p.second_parties.0").fill("Later Defendant Ltd.")
    save_case(page)
    until(page, lambda: "Later Defendant Ltd." in editor_text(page), "the open document does not have the new party")
    expect(page.locator("#draft-changed")).to_be_hidden()
    for kind in [second, *others]:
        page.goto(ORIGIN + "/app/draft")
        assert open_from_list(page, kind + " - ") == made[kind], f"{kind}: a change to the case changed the document"
        editor_ready(page)
        expect(page.locator("#draft-changed")).to_contain_text("The case changed on")
    page.get_by_text("Show changes", exact=True).click()
    expect(page.locator(".draft-changes ins")).to_have_text("Later Defendant Ltd.")
    desk.shot(page, "case-changed")
    page.get_by_role("button", name="Use the new values", exact=True).click()
    until(page, lambda: "Later Defendant Ltd." in editor_text(page), "the document does not have the new party")
    expect(page.locator("#draft-changed")).to_be_hidden()
    assert "STAFFWORDS" in editor_text(page), "the values of the case removed text"

    page.goto(ORIGIN + "/app/draft")
    open_from_list(page, second + " - ")
    editor_ready(page)
    page.get_by_role("button", name="Keep the earlier values", exact=True).click()
    expect(page.locator("#draft-changed")).to_be_hidden(timeout=60_000)
    settled(page)
    page.goto(ORIGIN + "/app/draft")
    assert open_from_list(page, second + " - ") == made[second], "Keep changed the document"
    editor_ready(page)
    expect(page.locator("#draft-changed")).to_be_hidden()
    assert "Later Defendant Ltd." in words(in_case(page, second, PLAINTIFF)), "a new document does not have the new party"


def disconnected(desk):
    """A paragraph that lost the marker of a field keeps the old value. Apply says so before staff continue."""
    _, page = create(desk)
    in_case(page, "Notice of Motion", "Synthetic Plaintiff One Inc.")
    field(page, "d.affidavit_deponent").fill("Old Synthetic Name")
    apply(page)
    until(page, lambda: "Old Synthetic Name" in editor_text(page), "the document does not have the value")

    # The page cannot give the editor command that removes a marker. This saves the file as that command leaves it.
    page.goto(ORIGIN + "/app/draft")
    docx = without_marker(open_from_list(page, "Notice of Motion"), "field:affidavit_deponent")
    editor_ready(page)
    status = page.evaluate("""async (docx) => {
      const {id, revision, person} = document.getElementById('draft-editor').dataset;
      const body = JSON.stringify({id, revision: Number(revision), kind: 'manual', docx, sources: []});
      const headers = {'Content-Type': 'application/json', 'X-Linchpin-Person': person};
      return (await fetch('/app/draft/api/save', {method: 'POST', headers, body})).status;
    }""", base64.b64encode(docx).decode())
    assert status == 200, status
    page.goto(ORIGIN + "/app/draft")
    open_from_list(page, "Notice of Motion")
    editor_ready(page)
    until(page, lambda: "Old Synthetic Name" in editor_text(page), "the text is not there without the marker")
    field(page, "d.affidavit_deponent").fill("New Synthetic Name")
    expect(page.locator("#draft-unapplied")).to_contain_text("Check the names and dates in that text.")
    page.locator("#draft-apply").click()
    box = page.locator("#draft-check")
    expect(box).to_be_visible(timeout=60_000)
    expect(box).to_be_focused(timeout=60_000)
    expect(box.locator("li")).to_have_count(1)
    expect(box).to_contain_text("The affidavit of")
    until(page, lambda: "Old Synthetic Name" in editor_text(page), "the warning changed the text")
    assert "New Synthetic Name" not in editor_text(page), "Apply changed a paragraph without the marker"
    desk.shot(page, "warning")

    # The next work does not hide the warning. A person closes it.
    field(page, "p.court_file_number").fill("SYN-0002")
    save_case(page)
    until(page, lambda: "SYN-0002" in editor_text(page), "the case after the warning is not in the document")
    expect(box.locator("li")).to_have_count(1)
    page.get_by_role("button", name="I checked the paragraphs", exact=True).click()
    expect(box).to_be_hidden()


def faults(desk):
    """The network stops, Auth stops, the licence ends and the access ends. No text is lost."""
    desk.refusals |= {402, 403, 503}
    context, page = create(desk)
    type_text(page, "FIRSTFAULT")
    seen = len(desk.problems)
    context.set_offline(True)
    refused(page, "Linchpin cannot be reached.")
    desk.shot(page, "offline")
    context.set_offline(False)
    desk.problems[seen:] = [p for p in desk.problems[seen:] if "ERR_INTERNET_DISCONNECTED" not in p]
    assert "FIRSTFAULT" in editor_text(page)
    save(page)

    type_text(page, "SECONDFAULT")
    desk.world("auth-stopped")
    refused(page, "")
    desk.shot(page, "auth-stopped")
    other = context.new_page()
    assert other.goto(ORIGIN + "/app/draft").status == 503
    assert "Synthetic" not in other.content(), "a page without Auth shows client text"
    desk.world("auth-running")
    assert "SECONDFAULT" in editor_text(page)
    save(page)

    # After the licence ends, staff can read, download, delete and recover.
    type_text(page, "THIRDFAULT")
    desk.world("licence-expired")
    refused(page, "")
    desk.shot(page, "licence")
    other.goto(ORIGIN + "/app/draft")
    expect(other.get_by_role("button", name=re.compile("^New document"))).to_have_count(0)
    desk.shot(other, "licence-list")
    open_from_list(other)
    editor_ready(other)
    until(other, lambda: "SECONDFAULT" in editor_text(other), "the saved document does not open")
    expect(other.locator("#draft-save")).to_have_count(0)
    with other.expect_download() as word:
        other.locator(".draft-menu > summary").click()
        other.get_by_role("button", name="Download Word", exact=True).click()
    assert "SECONDFAULT" in words(Path(word.value.path()).read_bytes())
    other.goto(ORIGIN + "/app/draft")
    other.get_by_role("button", name=re.compile("^Delete: Statement of Claim")).click()
    other.get_by_role("button", name="Delete", exact=True).click()
    other.get_by_text("Deleted items", exact=True).click()
    other.get_by_role("button", name=re.compile("^Recover: ")).click()
    expect(other.get_by_text("The item is recovered.")).to_be_visible()

    desk.world("no-access")
    assert other.goto(ORIGIN + "/app/draft").status == 403
    other.goto(ORIGIN + "/app/")
    expect(other.locator("a[href='/app/draft']")).to_have_count(0)
    desk.world("licence-active")
    other.close()
    assert "THIRDFAULT" in editor_text(page), "the text is not in the tab"


def keyboard(desk):
    """Each task outside the document, without a mouse."""
    page = desk.context().new_page()
    page.goto(ORIGIN + "/app/draft")

    def go(target, key="Tab", steps=150):
        """Moves the focus until it is on the target."""
        expect(target).to_be_visible()
        for _ in range(steps):
            if target.evaluate("node => node === document.activeElement"):
                return
            page.keyboard.press(key)
        raise AssertionError(f"the keyboard does not reach {target}")

    def press(target, key="Tab"):
        go(target, key)
        page.keyboard.press("Enter")

    def button(name):
        return page.get_by_role("button", name=name, exact=True)

    def reach(target, key="Shift+Tab"):
        """From the document to a control outside it. F6 goes to the document, and Shift+F6 to the buttons above it."""
        if not page.evaluate("document.activeElement.closest('#draft-canvas') !== null"):
            page.keyboard.press("F6")
        page.keyboard.press("Shift+F6")
        go(target, key)

    def reach_field(name):
        place = page.locator(f"[name='p.{name}']")
        if not place.is_visible():
            reach(page.locator(f".setup-step:has([name='p.{name}']) > summary"))
            page.keyboard.press("Enter")
        reach(place)
        return place

    press(button("New document"))
    press(button("Statement of Claim"))
    page.locator("#draft-editor").wait_for()
    desk.document = page.locator("#draft-editor").get_attribute("data-id")
    editor_ready(page)
    settled(page)
    court = reach_field("court_name")
    page.keyboard.type("Sup")
    until(page, lambda: court.input_value() == "scj", "the keyboard did not choose the court", 10)
    settled(page)
    for name, value in {"court_location": "Toronto", "first_parties.0": "Synthetic Plaintiff One Inc.", "second_parties.0": "Synthetic Defendant Ltd."}.items():
        reach_field(name)
        page.keyboard.type(value)
    reach(page.locator("#draft-case [data-draft-case='save']"))
    page.keyboard.press("Enter")
    expect(page.locator("#draft-case-unsaved")).to_be_hidden(timeout=60_000)
    until(page, lambda: "Synthetic Plaintiff One Inc." in editor_text(page), "Save case did not change the document")
    settled(page)

    # The editor uses Tab, so F6 and Shift+F6 leave the document.
    in_document = lambda: page.evaluate("document.activeElement.closest('#draft-canvas') !== null")
    page.keyboard.press("F6")
    if not in_document():
        page.keyboard.press("F6")
    assert in_document(), "F6 does not go to the document"
    page.keyboard.press("Tab")
    assert in_document(), "Tab is not a key of the editor now, so check the words about F6"
    page.keyboard.press("Control+z")
    # A save in progress disables the buttons for a moment.
    until(page, lambda: page.evaluate("!document.body.dataset.busy"), "the save does not end")
    page.keyboard.press("Shift+F6")
    expect(page.locator("#draft-save")).to_be_focused()
    reach_field("second_parties.0")
    page.keyboard.press("Control+a")
    page.keyboard.type("Keyboard Defendant Ltd.")
    # The message above the document has the same button.
    press(page.locator("#draft-case-unsaved [data-draft-case='save']"))
    expect(page.locator("#draft-case-unsaved")).to_be_hidden(timeout=60_000)
    until(page, lambda: "Keyboard Defendant Ltd." in editor_text(page), "Save case did not change the document")
    settled(page)
    reach(page.locator(".draft-menu > summary"), "Tab")
    page.keyboard.press("Enter")
    with page.expect_download() as word:
        press(button("Download Word"))
    assert "Keyboard Defendant Ltd." in words(Path(word.value.path()).read_bytes())
    page.keyboard.press("F6")
    assert in_document()
    page.keyboard.press("F6")
    press(page.locator(".tool-strip").get_by_role("button", name="Versions", exact=True))
    press(page.locator("[data-draft-restore='1']"))
    expect(page.locator("#draft-message")).to_contain_text("is restored", timeout=60_000)
    desk.shot(page, "versions")

    page.goto(ORIGIN + "/app/draft")
    press(page.get_by_role("button", name=re.compile("^Delete: Statement of Claim")))
    press(button("Delete"))
    press(page.get_by_text("Deleted items", exact=True))
    press(page.get_by_role("button", name=re.compile("^Recover: ")))
    expect(page.get_by_text("The item is recovered.")).to_be_visible()


def closed(desk, first):
    """The browser process stops during a save, two times. The last confirmed version opens each time."""
    _, page = create(desk)
    arrived = 0
    for number in range(first, 20, 10):
        type_text(page, f"CONFIRMED{number:02} ")
        save(page)
        type_text(page, f"LATER{number:02} ")
        page.locator("#draft-save").click()
        page.wait_for_timeout(number * 40)
        try:
            desk.browser.new_browser_cdp_session().send("Browser.crash")
        except PlaywrightError:  # The browser stops before it can answer.
            pass
        desk.browser.close()
        desk.browser = desk.start()
        page = desk.context().new_page()
        file = words(open_document(page))
        editor_ready(page)
        until(page, lambda: f"CONFIRMED{number:02}" in editor_text(page), f"run {number}: the confirmed text is not there")
        for old in range(first, number + 1, 10):
            assert f"CONFIRMED{old:02}" in file, f"run {number}: the text of run {old} is not in the file"
        arrived += f"LATER{number:02}" in file
    desk.notes.append(f"Stops {first * 40} and {(first + 10) * 40} ms after Save. The new save arrived {arrived} times.")


def cached(desk):
    """The second visit, after the browser stopped, gets the editor from the disk."""
    with tempfile.TemporaryDirectory(prefix="draft-profile-") as profile:
        sizes = []
        # Chromium does not keep a file that comes with a certificate error. Here it trusts the certificate of the test.
        options = dict(desk.options, args=[arg for arg in desk.options["args"] if arg != "--ignore-certificate-errors"]
                       + [f"--ignore-certificate-errors-spki-list={desk.key}"])
        for visit in range(2):
            context = desk.playwright.chromium.launch_persistent_context(profile, viewport={"width": 1600, "height": 1000}, **options)
            context.on("page", desk.watch)
            desk.sign_in(context)
            page = context.new_page()
            if not visit:
                new_document(page)
            else:
                page.goto(ORIGIN + "/app/draft")
                desk.received = 0
                open_from_list(page)
            editor_ready(page)
            files = page.evaluate("performance.getEntriesByType('resource').filter((e) => e.name.includes('/app/draft/editor/')).map((e) => [e.name, e.transferSize])")
            assert len(files) >= 2, files
            sizes.append((desk.received, sum(size for _, size in files)))
            page.wait_for_timeout(3000)  # Chromium writes a large file to the disk after the page has it.
            context.close()
        (first, _), (second, editor) = sizes
        assert first > 20_000_000, f"the first visit got only {first} bytes"
        assert editor == 0 and second < 2_000_000, f"the second visit got {editor} bytes of the editor and {second} bytes in all"
        desk.notes.append(f"First visit: {first / 1e6:.1f} MB. Second visit: {second / 1e6:.2f} MB, and no editor file.")


def key_time(page):
    """The milliseconds from a key to the second frame after it."""
    started = time.monotonic()
    for _ in range(10):
        page.keyboard.press("x")
        page.evaluate("new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)))")
    return (time.monotonic() - started) * 100


def long(desk):
    """A document of 100 pages opens, takes an edit, and is saved."""
    context, page = create(desk)
    docx = base64.b64decode(page.evaluate("""async (id) => {
      const answer = await fetch('/app/draft/api/open', {method: 'POST', headers: {'Content-Type': 'application/json',
        'X-Linchpin-Person': document.getElementById('draft-editor').dataset.person}, body: JSON.stringify({id, version: null, read_only: false})});
      return (await answer.json()).docx;
    }""", desk.document))
    sentence = "The synthetic plaintiff states this synthetic fact, and it has no meaning in any real proceeding. "
    more = "".join(f"<w:p><w:r><w:t>{number}. {sentence * 6}</w:t></w:r></w:p>" for number in range(1, 901))
    out = io.BytesIO()
    with zipfile.ZipFile(io.BytesIO(docx)) as old, zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as new:
        for item in old.infolist():
            data = old.read(item)
            if item.filename == "word/document.xml":
                head, mark, tail = data.decode().rpartition("<w:sectPr")
                assert mark and tail.endswith("</w:sectPr></w:body></w:document>"), "the document does not end with its page settings"
                data = (head + more + mark + tail).encode()
            new.writestr(item, data)
    status = page.evaluate("""async ([id, docx]) => (await fetch('/app/draft/api/save', {method: 'POST', headers: {'Content-Type': 'application/json',
        'X-Linchpin-Person': document.getElementById('draft-editor').dataset.person}, body: JSON.stringify({id, revision: Number(document.getElementById('draft-editor').dataset.revision), kind: 'manual', docx, sources: []})})).status""",
        [desk.document, base64.b64encode(out.getvalue()).decode()])
    assert status == 200, status
    editor_ready(page)
    type_text(page, "MYWORDS")
    short = key_time(page)
    page.close()

    page = context.new_page()
    started = time.monotonic()
    open_document(page)
    editor_ready(page)
    until(page, lambda: "Synthetic Plaintiff One Inc." in editor_text(page), "the long document does not open", 90)
    opened = time.monotonic() - started
    type_text(page, "LONGEDIT")
    typed = key_time(page)
    started = time.monotonic()
    save(page)
    saved = time.monotonic() - started
    desk.shot(page, "opened")
    with page.expect_download(timeout=120_000) as pdf:
        page.locator(".draft-menu > summary").click()
        page.get_by_role("button", name="Download PDF", exact=True).click()
    pages = len(pypdf.PdfReader(pdf.value.path()).pages)
    assert pages >= 100, f"the document has only {pages} pages"
    file = open_document(page)
    text = words(file)
    assert "LONGEDIT" in text and "900. The synthetic plaintiff" in text, "the saved file does not have all its text"
    assert len(file) <= 10 * 1024 * 1024
    desk.notes.append(f"{pages} pages, {len(file) / 1e3:.0f} kB. Open: {opened:.1f} s. Each key: {typed:.0f} ms (short document: {short:.0f} ms). Save: {saved:.1f} s. Software graphics on a busy computer.")


def locks_kept(desk, page, before):
    """Each locked part and field is there with its exact text. The lawyer can add a copy of one, and the case still changes them."""
    canvas = page.locator("#wordcraft_canvas")
    canvas.focus()
    page.evaluate("window.wordcraft.execute('edit.goto', {paragraph: 1})")
    page.keyboard.press("Enter")  # The editor permits a new paragraph above the locked heading.
    page.keyboard.press("Enter")
    until(page, lambda: "Not saved" in page.locator("#draft-state").inner_text(), "the keys changed nothing")
    save(page)
    after = iter(locked(open_document(page)))
    for part in before:
        assert part in after, f"this locked part changed: {part}"
    editor_ready(page)
    field(page, "p.court_file_number").fill("SYN-0002")
    save_case(page)
    until(page, lambda: "SYN-0002" in editor_text(page) and "SYN-0001" not in editor_text(page), "Save case does not work after the edits", 60)


def attack(page):
    """Types, deletes, cuts and pastes at the caret, and on its line."""
    for keys in ("X", "Backspace", "Delete", "Control+v", "Control+Delete", "Control+Backspace", "End Y Backspace Backspace",
                 "Home Shift+End Z", "Home Shift+End Delete", "Home Shift+End Control+x", "Home Shift+End Control+v", "Enter"):
        for key in keys.split():
            page.keyboard.press(key)


def locks(desk):
    """Replace, and the keys on all the text. No locked part or field changes."""
    context, page = create(desk)
    context.grant_permissions(["clipboard-read", "clipboard-write"], origin=ORIGIN)
    before = locked(open_document(page))
    editor_ready(page)
    assert len(before) > 10, before
    box = page.locator("#wordcraft_canvas").bounding_box()
    page.evaluate("navigator.clipboard.writeText('PASTED')")

    # The same actions do change the text of the lawyer.
    type_text(page, "MYWORDS")
    page.keyboard.press("Control+v")
    until(page, lambda: "MYWORDSPASTED" in editor_text(page), "the editor does not paste")
    page.keyboard.press("Backspace")
    until(page, lambda: "PASTED" not in editor_text(page), "the editor does not delete")

    def replace(old, new):
        page.evaluate("window.wordcraft.execute('edit.goto', {paragraph: 1})")
        page.keyboard.press("Control+h")
        page.wait_for_timeout(1000)
        page.keyboard.press("Control+a")
        page.keyboard.type(old)
        page.keyboard.press("Tab")
        page.keyboard.press("Control+a")
        page.keyboard.type(new)
        page.wait_for_timeout(500)
        # Replace All. The dialog is in the middle of the canvas.
        page.mouse.click(box["x"] + box["width"] / 2 + 142, box["y"] + box["height"] / 2 + 46)
        page.wait_for_timeout(1500)
        desk.shot(page, f"replace-{old.lower()}")
        page.keyboard.press("Escape")
        page.wait_for_timeout(500)

    replace("MYWORDS", "REPLACED")
    until(page, lambda: "REPLACED" in editor_text(page), "the editor does not replace")
    replace("Plaintiff", "CHANGED")
    assert "CHANGED" not in editor_text(page)

    for key in ("Delete", "Backspace", "Q", "Control+x", "Control+v"):
        page.evaluate("window.wordcraft.execute('edit.goto', {paragraph: 1})")
        page.keyboard.press("Control+a")
        page.keyboard.press(key)
    desk.shot(page, "after")
    locks_kept(desk, page, before)


def locks_by_paragraph(desk, first):
    """The keys on each third paragraph and table cell. No locked part or field changes."""
    context, page = create(desk)
    context.grant_permissions(["clipboard-read", "clipboard-write"], origin=ORIGIN)
    before = locked(open_document(page))
    editor_ready(page)
    page.evaluate("navigator.clipboard.writeText('PASTED')")
    blocks = page.evaluate("async () => (await window.wordcraft.docInspect()).blocks.map((block) => block.type === 'table' ? block.rows * block.cols : 0)")
    # From the last to the first, because an edit can add paragraphs. A cell has at most five paragraphs.
    places = [(block, cell, down) for block, cells in enumerate(blocks, 1) for cell in range(cells or 1) for down in range(5 if cells else 1)]
    page.locator("#wordcraft_canvas").focus()
    for block, cell, down in places[::-1][first::3]:
        page.evaluate("(paragraph) => window.wordcraft.execute('edit.goto', {paragraph})", block)
        for key in ["Tab"] * cell + ["ArrowDown"] * down:
            page.keyboard.press(key)
        attack(page)
    desk.shot(page, "after")
    locks_kept(desk, page, before)
    desk.notes.append(f"{len(places[::-1][first::3])} of {len(places)} places. {len(before)} locked parts and fields.")


def stored(page):
    """All that the browser keeps for the app, as text."""
    return page.evaluate("""async () => {
      const parts = [JSON.stringify(localStorage), JSON.stringify(sessionStorage), JSON.stringify(history.state), document.cookie];
      for (const {name} of await indexedDB.databases()) {
        parts.push('database ' + name);
        const base = await new Promise((resolve, reject) => { const ask = indexedDB.open(name); ask.onsuccess = () => resolve(ask.result); ask.onerror = reject; });
        for (const store of base.objectStoreNames) {
          const read = base.transaction(store).objectStore(store);
          for (const ask of [read.getAllKeys(), read.getAll()]) {
            await new Promise((resolve, reject) => { ask.onsuccess = resolve; ask.onerror = reject; });
            parts.push(JSON.stringify(ask.result));
          }
        }
        base.close();
      }
      for (const name of await caches.keys()) {
        const cache = await caches.open(name);
        for (const request of await cache.keys()) { parts.push(request.url, await (await cache.match(request)).text()); }
      }
      return parts.join('\\n');
    }""")


def nothing_stays(desk):
    """No client text, party, or ID is in browser storage, a cache or an address."""
    private = re.compile(r"Synth[eé]ti|Defendant Ltd|SYN-0001|(?:FIRST|SECOND|THIRD)(?:EDIT|FAULT)|BOTEXT|ADATEXT|MYWORDS|CONFIRMED|LATER|LONGEDIT|" + (desk.document or "no-id"))
    for context in desk.browser.contexts:
        for page in context.pages:
            if page.url.startswith(ORIGIN):
                found = private.search(stored(page))
                assert not found, f"the browser keeps {found[0]!r}"
    for address in desk.addresses:
        # A blob or data address is only in the memory of the tab.
        if address.startswith(ORIGIN):
            found = private.search(address) or re.search(r"(?<![0-9a-f])[0-9a-f]{32}(?![0-9a-f])", address)
            assert not found, f"an address has {found[0]!r}: {address}"


PARTS = {
    "people": people, "documents": documents, "disconnected": disconnected, "faults": faults, "keyboard": keyboard,
    "edit": edit, "outline": outline, "research": research, "restore": restore, "session": session, "conflict": conflict, "without-editor": without_editor,
    "locks": locks, **{f"locks-{n + 1}": lambda desk, n=n: locks_by_paragraph(desk, n) for n in range(3)}, "long": long, "cached": cached, **{f"closed-{n + 1}": lambda desk, n=n: closed(desk, n) for n in range(10)},
    **{f"looks-{size[0]}": lambda desk, size=size: looks(desk, size) for size in SIZES},
}


SHARED_RESEARCH = {
    "shared-research": shared_research,
    "research-session": research_session,
    "insert-canlii": lambda desk: shared_insertion(desk, "firm.canlii", "research_case"),
    "insert-legalx": lambda desk: shared_insertion(desk, "firm.legalx", "case_brief"),
}


def run(part, args):
    """Runs one part with its own app and browser. Returns the reason if it fails."""
    started = time.monotonic()
    port, app_port = free_port(), free_port()
    with tempfile.TemporaryDirectory(prefix="draft-browser-") as folder:
        env = dict(os.environ, DRAFT_BROWSER_EDITOR=str(args.editor_dir.resolve()),
                   DRAFT_BROWSER_PROGRAM=str(args.draft_service.resolve()), DRAFT_BROWSER_PORT=str(app_port))
        if part in SHARED_RESEARCH:
            env["DRAFT_BROWSER_LEGALX_MANIFEST"] = str(args.legalx_manifest.resolve())
        app = subprocess.Popen([args.app_tests, "--ignored", "--exact", "draft::serve_the_browser_test"], stdout=subprocess.DEVNULL, env=env)
        try:
            for _ in range(100):
                assert app.poll() is None, "the app stopped before it was ready"
                try:
                    socket.create_connection(("127.0.0.1", app_port), timeout=1).close()
                    break
                except OSError:
                    time.sleep(0.1)
            with sync_playwright() as playwright:
                options = {"executable_path": args.chromium, "args": [
                    "--no-sandbox", "--ignore-certificate-errors", "--use-gl=angle", "--use-angle=swiftshader", "--enable-unsafe-swiftshader",
                    "--ignore-gpu-blocklist", f"--host-resolver-rules=MAP {HOST}:443 127.0.0.1:{port}, MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"]}
                desk = Desk(playwright, options, args.evidence, part, app_port)
                desk.key = serve_tls(port, app_port, Path(folder), desk.count)
                try:
                    PARTS[part](desk)
                    nothing_stays(desk)
                except Exception:
                    for number, page in enumerate(page for context in desk.browser.contexts for page in context.pages):
                        desk.shot(page, f"failed-{number}")
                    raise
                desk.browser.close()
            outside = [a for a in desk.addresses if not a.startswith((ORIGIN, "data:", "blob:"))]
            assert not outside, f"requests to other places: {outside}"
            refusals = "|".join(map(str, desk.refusals))
            unexpected = [p for p in desk.problems if not re.search(rf"status of ({refusals}).*/app/", p)]
            assert not unexpected, "\n".join(unexpected)
        except Exception:
            print(f"FAILED - {part}", flush=True)
            return f"{part}: {traceback.format_exc()}"
        finally:
            app.kill()
            app.wait()
    print(f"ok - {part} ({time.monotonic() - started:.0f} s)", *desk.notes, sep="\n     ", flush=True)
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for name in ("--app-tests", "--draft-service", "--editor-dir", "--chromium", "--evidence"):
        parser.add_argument(name, required=True, type=Path)
    parser.add_argument("--legalx-manifest", type=Path, help="Exact approved LegalX manifest for the shared Research checks")
    parser.add_argument("--only", nargs="+", choices=PARTS | SHARED_RESEARCH)
    parser.add_argument("--jobs", type=int, default=3, help="parts at the same time (default: 3)")
    args = parser.parse_args()
    if args.legalx_manifest:
        PARTS.update(SHARED_RESEARCH)
    args.only = args.only or list(PARTS)
    if any(part not in PARTS for part in args.only):
        parser.error("shared Research checks require --legalx-manifest")
    args.evidence.mkdir(parents=True, exist_ok=True)
    with ThreadPoolExecutor(args.jobs) as pool:
        failed = [reason for reason in pool.map(lambda part: run(part, args), args.only) if reason]
    if failed:
        raise SystemExit("\n".join(failed) + f"\nDraft browser test FAILED: {len(failed)} of {len(args.only)} parts")
    print("Draft browser test PASSED")


if __name__ == "__main__":
    main()
