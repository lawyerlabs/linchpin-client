#!/usr/bin/env python3
"""Use Convert in a real browser, from sign-in to download, with the real Auth and app programs.

Build the programs and the module first:
    cargo build --locked -p linchpin-auth-server -p linchpin-app
    scripts/build-web-convert-module.sh DIR
Needs Linux, openssl, Playwright and Chromium. Auth refuses a data folder below a folder that a group can change.
If it does, set TMPDIR to a private folder, for example $XDG_RUNTIME_DIR. A small HTTPS front stands in for the proxy of the firm.
The passkey is virtual, email is off, and all data is synthetic. It listens on loopback only and removes its data.
This is browser automation, not a check by a person or with a screen reader.
"""

import argparse
import base64
import hashlib
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import json
from pathlib import Path
import re
import socket
import ssl
import subprocess
import tempfile
import threading
import time
import zipfile
import zlib

from playwright.sync_api import expect, sync_playwright

HOST = "firm.example.test"
ORIGIN = f"https://{HOST}"
HEADING_WORDS = "not redacted"


# ── synthetic files ───────────────────────────────────────────────────────────

def pdf(pages, padding=0, trailer=""):
    """Each page is (lines of text, whether it has a picture). `padding` bytes go in an object that no page uses."""
    # 400 x 300 pixels: the reader ignores a smaller picture, such as a logo.
    ink = zlib.compress(b"".join((b"\x20" if row // 20 % 2 else b"\xf0") * 400 for row in range(300))).hex() + ">"
    objects = ["<< /Type /Catalog /Pages 2 0 R >>",
               f"<< /Type /Pages /Count {len(pages)} /Kids [{' '.join(f'{5 + 2 * at} 0 R' for at in range(len(pages)))}] >>",
               "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
               f"<< /Type /XObject /Subtype /Image /Width 400 /Height 300 /ColorSpace /DeviceGray /BitsPerComponent 8 "
               f"/Filter [/ASCIIHexDecode /FlateDecode] /Length {len(ink)} >>\nstream\n{ink}\nendstream"]
    for at, (lines, picture) in enumerate(pages):
        content = "q 400 0 0 300 100 100 cm /Im1 Do Q\n" if picture else ""
        content += "BT /F1 12 Tf 72 720 Td 16 TL " + " ".join(f"({line}) Tj T*" for line in lines) + " ET" if lines else ""
        objects += [f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents {6 + 2 * at} 0 R "
                    "/Resources << /Font << /F1 3 0 R >> /XObject << /Im1 4 0 R >> >> >>",
                    f"<< /Length {len(content)} >>\nstream\n{content}\nendstream"]
    if padding:
        objects.append(f"<< /Length {padding} >>\nstream\n{'x' * padding}\nendstream")
    out, places = bytearray(b"%PDF-1.4\n"), []
    for number, body in enumerate(objects, 1):
        places.append(len(out))
        out += f"{number} 0 obj\n{body}\nendobj\n".encode()
    table = "".join(f"{place:010} 00000 n \n" for place in places)
    out += (f"xref\n0 {len(objects) + 1}\n0000000000 65535 f \n{table}trailer\n<< /Size {len(objects) + 1} /Root 1 0 R {trailer} >>\n"
            f"startxref\n{len(out)}\n%%EOF\n").encode()
    return bytes(out)


def docx(paragraphs):
    space = "http://schemas.openxmlformats.org"
    body = "".join(f"<w:p><w:r><w:t>{words}</w:t></w:r></w:p>" for words in paragraphs)
    files = {
        "[Content_Types].xml": f'<Types xmlns="{space}/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
                               '<Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>',
        "_rels/.rels": f'<Relationships xmlns="{space}/package/2006/relationships"><Relationship Id="r1" Type="{space}/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>',
        "word/document.xml": f'<w:document xmlns:w="{space}/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>',
    }
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as package:
        for name, words in files.items():
            package.writestr(name, words)
    return out.getvalue()


def lease(page):
    return [f"Lease page {page}. This agreement is synthetic.", f"The tenant pays {page},150.00 dollars on the first day.",
            "The landlord keeps the unit in a good state of repair."]


# ── the services ──────────────────────────────────────────────────────────────

def openssl(folder, *arguments, given=None):
    return subprocess.run(["openssl", *arguments], cwd=folder, input=given, check=True, capture_output=True).stdout


def certificates(folder):
    """A CA, one certificate for Auth and one for the front, and the hash that lets this browser accept only the front."""
    openssl(folder, "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", "/CN=synthetic-ca", "-keyout", "ca-key.pem", "-out", "ca.pem")
    for name, who in (("auth", "IP:127.0.0.1"), ("front", f"DNS:{HOST}")):
        openssl(folder, "req", "-new", "-newkey", "rsa:2048", "-nodes", "-subj", f"/CN={name}", "-keyout", f"{name}-key.pem", "-out", f"{name}.csr")
        (folder / f"{name}.ext").write_text(f"subjectAltName={who}\n")
        openssl(folder, "x509", "-req", "-in", f"{name}.csr", "-CA", "ca.pem", "-CAkey", "ca-key.pem", "-CAcreateserial", "-days", "2",
                "-extfile", f"{name}.ext", "-out", f"{name}.pem")
    public = openssl(folder, "x509", "-in", "front.pem", "-pubkey", "-noout")
    return base64.b64encode(hashlib.sha256(openssl(folder, "pkey", "-pubin", "-outform", "der", given=public)).digest()).decode()


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def one_line(words):
    """A line break here would start another header."""
    return words.replace("\r", "").replace("\n", "")


def front(folder, app, auth):
    """HTTPS for the browser: `/app/` goes to the app and all else to Auth."""
    class Front(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, *_):
            pass

        def go(self):
            port = app if self.path.startswith("/app/") else auth
            upstream = http.client.HTTPConnection("127.0.0.1", port, timeout=120)
            try:
                upstream.putrequest(self.command, self.path, skip_host=True, skip_accept_encoding=True)
                for name, value in self.headers.items():
                    if name.lower() not in ("x-forwarded-for", "connection"):
                        upstream.putheader(name, value)
                for name, value in (("For", "100.64.0.9"), ("Proto", "https"), ("Host", self.headers["host"])):
                    upstream.putheader("X-Forwarded-" + name, value)
                upstream.endheaders()
                left = int(self.headers.get("content-length") or 0)
                while left:
                    part = self.rfile.read1(min(left, 65536))
                    if not part:
                        self.close_connection = True
                        return
                    upstream.send(part)
                    left -= len(part)
                answer = upstream.getresponse()
                data = answer.read()
                self.send_response_only(answer.status)
                for name, value in answer.getheaders():
                    if name.lower() not in ("transfer-encoding", "content-length", "connection"):
                        self.send_header(one_line(name), one_line(value))
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                if self.command != "HEAD":
                    self.wfile.write(data)
            except OSError:
                self.close_connection = True  # The browser stopped the request.
            finally:
                upstream.close()

        do_GET = do_HEAD = do_POST = do_PUT = do_DELETE = go

    server = ThreadingHTTPServer(("127.0.0.1", 0), Front)
    server.handle_error = lambda *_: None  # The browser stops a request when a person cancels.
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.minimum_version = ssl.TLSVersion.TLSv1_2
    context.load_cert_chain(folder / "front.pem", folder / "front-key.pem")
    server.socket = context.wrap_socket(server.socket, server_side=True, do_handshake_on_connect=False)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def start(folder, options, running):
    """Starts Auth, the app and the front. Returns the port of the front, the browser's hash and the first sign-in link."""
    accepted = certificates(folder)
    full, staff, app = free_port(), free_port(), free_port()
    state = folder / "state"
    state.mkdir(mode=0o700)

    def auth_server(*arguments):
        done = subprocess.run([options.auth_server, *arguments], capture_output=True, text=True)
        assert done.returncode == 0, done.stderr
        return done.stdout

    made = auth_server("fresh-init", "--data-dir", state, "--admin-email", "admin@example.invalid", "--admin-name", "Synthetic Admin")
    installation = re.search(r"lpa_[0-9a-f]{32}", made)[0]
    credential = folder / "app.credential"
    auth_server("admission", "credential", "--data-dir", state, "--audience", "linchpin:app:session",
                "--product-installation-id", installation, "--out", credential)
    (folder / "auth.json").write_text(json.dumps({
        "server_address": ORIGIN, "rp_id": HOST.split(".", 1)[1], "allowed_origins": [ORIGIN], "tls": "private_firm",
        "private_tls": {"certificate": str(folder / "auth.pem"), "key": str(folder / "auth-key.pem"), "ca": str(folder / "ca.pem")},
        "bind_address": f"127.0.0.1:{full}", "staff_bind_address": f"127.0.0.1:{staff}", "staff_proxy": "tailscale_serve",
        "data_directory": str(state), "email_delivery": "disabled"}))
    (folder / "app.json").write_text(json.dumps({
        "listen": f"127.0.0.1:{app}", "auth_origin": f"https://127.0.0.1:{full}", "auth_ca_file": str(folder / "ca.pem"),
        "auth_installation_id": installation, "audience": "linchpin:app:session", "service_credential_file": str(credential),
        "expected_hostname": HOST, "convert": {"module_dir": str(options.module_dir.resolve())}}))
    log = open(folder / "services.log", "wb")
    running.append(subprocess.Popen([options.auth_server, "serve", "--config", folder / "auth.json", "--admission"], stdout=log, stderr=log))
    running.append(subprocess.Popen([options.app, "--config", folder / "app.json"], stdout=log, stderr=log))
    for port in (full, staff, app):
        for _ in range(100):
            with socket.socket() as probe:
                if probe.connect_ex(("127.0.0.1", port)) == 0:
                    break
            time.sleep(0.1)
        else:
            raise AssertionError((folder / "services.log").read_text())
    link = re.search(r"bootstrap#([0-9a-f]{64})", auth_server("bootstrap-link", "--config", folder / "auth.json"))[1]
    return front(folder, app, staff).server_address[1], accepted, link


# ── the walk ──────────────────────────────────────────────────────────────────

class Walk:
    def __init__(self, context, page, folder, shots):
        self.context, self.page, self.folder, self.shots = context, page, folder, shots

    def file(self, name, data):
        path = self.folder / "files" / name
        path.parent.mkdir(exist_ok=True)
        path.write_bytes(data)
        return path

    def at(self, name):
        return self.page.locator(f"#convert-{name}")

    def picture(self, name):
        if self.shots:
            self.shots.mkdir(parents=True, exist_ok=True)
            self.page.screenshot(path=self.shots / f"{name}.png")

    def convert(self, path):
        self.at("input").set_input_files(path)
        expect(self.at("go")).to_be_enabled()
        self.at("go").click()

    def fails(self, path, title, stays=False):
        self.convert(path)
        expect(self.at("problem")).to_contain_text(title, timeout=60_000)
        expect(self.at("problem")).to_be_focused()
        (expect(self.at("go")).to_be_enabled if stays else expect(self.at("go")).to_be_disabled)()

    def new_file(self, view, leave=False):
        self.at(f"{view}-again").click()
        if leave:
            expect(self.at("ask")).to_be_visible()
            self.at("ask-leave").click()
        expect(self.at("start")).to_be_visible()

    def downloaded(self, view):
        with self.page.expect_download() as waiting:
            self.at(f"{view}-download").click()
        return waiting.value.suggested_filename, Path(waiting.value.path()).read_text()

    def clipboard(self):
        return self.page.evaluate("navigator.clipboard.readText()")

    def picture_is_drawn(self):
        """The canvas has the page, and the page has ink."""
        expect(self.at("original")).to_be_visible(timeout=30_000)
        self.page.wait_for_function("""() => {
            const at = document.getElementById("convert-page");
            if (!at.width || !at.height) return false;
            const { data } = at.getContext("2d").getImageData(0, 0, at.width, at.height);
            for (let i = 0; i < data.length; i += 4) if (data[i] < 128 && data[i + 3]) return true;
            return false; }""", timeout=30_000)


def a_person_finds_convert_in_the_menu(walk):
    names = walk.page.locator("nav a:visible").all_inner_texts()
    names = [name.strip() for name in names]
    assert names.index("Search") < names.index("Convert") < names.index("Settings"), names
    walk.page.locator("nav a:visible", has_text="Convert").first.click()
    walk.page.wait_for_url("**/app/convert")
    expect(walk.at("app")).to_be_visible()
    expect(walk.at("go")).to_be_disabled()


def a_complete_pdf_gives_its_text(walk):
    walk.convert(walk.file("Lease, 210 Mill Street.pdf", pdf([(lease(page), False) for page in (1, 2, 3)])))
    expect(walk.at("pdf-name")).to_have_text("Lease, 210 Mill Street.pdf", timeout=60_000)
    expect(walk.at("pdf-name")).to_be_focused()
    expect(walk.at("pdf-count")).to_have_text("3 pages")
    expect(walk.at("page-list").locator("li")).to_have_count(3)
    expect(walk.at("next-check")).to_be_hidden()
    expect(walk.at("text")).to_contain_text("Lease page 1")
    walk.picture_is_drawn()
    walk.picture("complete-pdf")
    walk.at("next").click()
    expect(walk.at("page-label")).to_have_text("Page 2 of 3")
    expect(walk.at("text")).to_contain_text("2,150.00")
    walk.at("page-list").get_by_text("Page 3", exact=True).click()
    expect(walk.at("text")).to_contain_text("Lease page 3")
    expect(walk.at("next")).to_be_disabled()
    wide = walk.at("page").bounding_box()["width"]
    walk.at("larger").click()
    expect(walk.at("zoom")).to_have_text("125%")
    assert walk.at("page").bounding_box()["width"] > wide * 1.2, "a larger page is wider"
    walk.at("copy-page").click()
    expect(walk.at("pdf-done")).to_contain_text("The text of this page is copied.")
    one = walk.clipboard()
    assert "Lease page 3" in one and "Lease page 1" not in one and HEADING_WORDS in one, one[:300]
    walk.at("pdf-copy").click()
    expect(walk.at("pdf-done")).to_contain_text("All text is copied.")
    whole = walk.clipboard()
    name, text = walk.downloaded("pdf")
    assert name == "Lease, 210 Mill Street.md" and text == whole, name
    assert all(f"Lease page {page}" in text for page in (1, 2, 3)) and HEADING_WORDS in text.split("\n\n")[0], text[:400]
    walk.new_file("pdf")  # The person has the text, so there is no question.


def an_incomplete_pdf_says_what_is_missing(walk):
    walk.convert(walk.file("notice.pdf", pdf([(lease(1), False), (lease(2), True), ([], True)])))
    expect(walk.at("pdf-note")).to_contain_text("Page 3 was not read.", timeout=60_000)
    expect(walk.at("page-words")).to_have_text("2 pages to check")
    expect(walk.at("pdf-download")).to_contain_text("Download 2 of 3 pages")
    walk.at("pdf-note").get_by_role("button", name="Open page 3").click()
    expect(walk.at("text-state")).to_contain_text("Not read")
    expect(walk.at("text-notes")).to_contain_text("The download has a mark where this page belongs.")
    walk.at("next-check").click()
    expect(walk.at("page-label")).to_have_text("Page 2 of 3")
    expect(walk.at("text-state")).to_contain_text("Check this page")
    walk.picture_is_drawn()
    walk.picture("incomplete-pdf")


def the_result_stays_while_the_person_uses_another_app(walk):
    walk.page.locator("nav a:visible", has_text="Settings").first.click()
    walk.page.wait_for_url("**/app/settings**")
    expect(walk.at("pdf")).to_be_hidden()
    walk.page.locator("nav a:visible", has_text="Convert").first.click()
    walk.page.wait_for_url("**/app/convert")
    expect(walk.at("page-label")).to_have_text("Page 2 of 3")
    walk.picture_is_drawn()


def a_new_file_asks_before_it_removes_text(walk):
    walk.at("pdf-again").click()
    expect(walk.at("ask")).to_be_visible()
    walk.at("ask-stay").click()
    expect(walk.at("pdf")).to_be_visible()
    name, text = walk.downloaded("pdf")
    assert name == "notice-incomplete.md" and "Page 3" in text and "**[" in text, text[:600]
    walk.new_file("pdf")


def a_word_file_shows_only_its_text(walk):
    walk.convert(walk.file("Retainer agreement.docx", docx(["Retainer agreement", "The client pays a retainer of 3,000.00 dollars."])))
    expect(walk.at("word-name")).to_have_text("Retainer agreement.docx", timeout=60_000)
    expect(walk.at("word-text")).to_contain_text("3,000.00 dollars")
    expect(walk.at("pdf")).to_be_hidden()
    walk.picture("word")
    name, text = walk.downloaded("word")
    assert name == "Retainer agreement.md" and "3,000.00 dollars" in text and HEADING_WORDS in text, text[:400]
    walk.new_file("word")


def the_largest_files_work(walk):
    # More than the 1 MB that some proxies allow, and as many pages as the limit.
    walk.convert(walk.file("long.pdf", pdf([(lease(page), False) for page in range(1, 201)], padding=28_000_000)))
    expect(walk.at("pdf-count")).to_have_text("200 pages", timeout=90_000)
    walk.picture_is_drawn()
    walk.at("page-list").get_by_text("Page 200", exact=True).click()
    expect(walk.at("text")).to_contain_text("Lease page 200")
    walk.new_file("pdf", leave=True)


def each_failure_says_what_to_do(walk):
    one = pdf([(lease(1), False)])
    walk.fails(walk.file("scan.pdf", pdf([([], True)])), "This file is a scan")
    walk.picture("failure")
    walk.fails(walk.file("201.pdf", pdf([(lease(1), False)] * 201)), "This file has too many pages")
    walk.fails(walk.file("not-a-pdf.pdf", b"This is not a PDF."), "Linchpin cannot read this type of file")
    walk.fails(walk.file("damaged.pdf", one[:200]), "Linchpin could not open this file")
    locked = pdf([(lease(1), False)], trailer=f"/ID [<{'ab' * 16}> <{'ab' * 16}>] /Encrypt << /Filter /Standard /V 1 /R 2 /P -4 /O <{'01' * 32}> /U <{'02' * 32}> >>")
    walk.fails(walk.file("locked.pdf", locked), "This file has a password")
    # The browser refuses these, so there is no upload.
    for name, data, title in (("picture.png", b"x", "This file is a picture"), ("old.doc", b"x", "Linchpin cannot read this type of file"),
                              ("empty.pdf", b"", "This file is empty"), ("large.pdf", bytes(32 * 1024 * 1024 + 1), "This file is too large")):
        walk.at("input").set_input_files(walk.file(name, data))
        expect(walk.at("problem")).to_contain_text(title)
        expect(walk.at("go")).to_be_disabled()


def a_person_can_cancel(walk):
    network = walk.context.new_cdp_session(walk.page)
    network.send("Network.enable")
    slow = {"offline": False, "latency": 0, "downloadThroughput": -1, "uploadThroughput": 500_000}
    network.send("Network.emulateNetworkConditions", slow)
    walk.convert(walk.file("slow.pdf", pdf([(lease(1), False)], padding=20_000_000)))
    expect(walk.at("waiting")).to_be_visible()
    expect(walk.at("waiting-name")).to_be_focused()
    expect(walk.at("choose")).to_be_hidden()
    walk.picture("waiting")
    walk.at("cancel").click()
    expect(walk.at("problem")).to_contain_text("Cancelled. Linchpin did not keep the file.")
    expect(walk.at("go")).to_be_enabled()  # The same file is still chosen.
    network.send("Network.emulateNetworkConditions", {**slow, "offline": True, "uploadThroughput": -1})
    walk.at("go").click()
    expect(walk.at("problem")).to_contain_text("The connection was lost")
    network.send("Network.emulateNetworkConditions", {**slow, "uploadThroughput": -1})
    walk.at("go").click()
    expect(walk.at("pdf-name")).to_have_text("slow.pdf", timeout=60_000)
    walk.new_file("pdf", leave=True)


def it_works_on_a_phone(walk):
    walk.page.set_viewport_size({"width": 390, "height": 844})
    walk.page.reload()  # A phone opens the page at this width.
    walk.convert(walk.file("phone.pdf", pdf([(lease(1), False), ([], True)])))
    expect(walk.at("text")).to_be_visible(timeout=60_000)
    walk.picture("phone-text")
    walk.at("show-original").click()
    expect(walk.at("text")).to_be_hidden()
    walk.picture_is_drawn()
    walk.picture("phone-original")
    walk.at("next").click()
    expect(walk.at("page-label")).to_have_text("Page 2 of 2")
    wide = walk.page.evaluate("document.documentElement.scrollWidth - innerWidth")
    assert wide <= 0, f"the page is {wide} px too wide"
    walk.new_file("pdf", leave=True)
    walk.page.set_viewport_size({"width": 1440, "height": 900})
    walk.page.reload()


def the_original_page_has_room(walk):
    path = walk.file("room.pdf", pdf([(lease(1), False), (lease(2), False)]))
    for width, least in ((1101, 300), (1200, 360), (1440, 440)):
        walk.page.set_viewport_size({"width": width, "height": 900})
        walk.page.reload()
        walk.convert(path)
        expect(walk.at("text")).to_be_visible(timeout=60_000)
        walk.picture_is_drawn()
        room = walk.at("original").bounding_box()["width"]
        assert room >= least, f"at {width} px, the original page has only {room} px"
        walk.new_file("pdf", leave=True)
    walk.page.reload()


def the_keyboard_is_enough(walk):
    walk.at("input").set_input_files(walk.file("keys.pdf", pdf([(lease(1), False), (lease(2), False)])))
    for key, target in (("Tab", "go"),):
        for _ in range(60):
            if walk.at(target).evaluate("at => at === document.activeElement"):
                break
            walk.page.keyboard.press(key)
        else:
            raise AssertionError(f"the keyboard does not reach {target}")
    walk.page.keyboard.press("Enter")
    expect(walk.at("pdf-name")).to_be_focused(timeout=60_000)
    walk.at("next").focus()
    walk.page.keyboard.press("Enter")
    expect(walk.at("page-label")).to_have_text("Page 2 of 2")
    expect(walk.at("prev")).to_be_focused()  # The next button is disabled now.
    walk.new_file("pdf", leave=True)


def a_signed_out_person_gets_no_text(walk):
    path = walk.file("private.pdf", pdf([(lease(1), False)]))
    walk.convert(path)
    expect(walk.at("text")).to_contain_text("Lease page 1", timeout=60_000)
    walk.page.locator("nav a:visible", has_text="Settings").first.click()
    walk.page.wait_for_url("**/app/settings**")
    # A second tab has a chosen file. A third tab signs out.
    other = Walk(walk.context, walk.context.new_page(), walk.folder, walk.shots)
    other.page.goto(ORIGIN + "/app/convert")
    other.at("input").set_input_files(path)
    third = walk.context.new_page()
    third.goto(ORIGIN + "/")
    third.get_by_role("button", name="Sign out", exact=True).click()
    third.wait_for_url("**/login?signed_out=1")
    other.at("go").click()
    expect(other.at("problem")).to_contain_text("You are signed out")
    expect(other.at("problem").get_by_role("link", name="Sign in")).to_be_visible()
    expect(other.at("pdf")).to_be_hidden()
    # The first tab kept the text. Without a session it must not come back.
    walk.page.locator("nav a:visible", has_text="Convert").first.click()
    expect(walk.page.get_by_text("Lease page 1")).to_have_count(0)
    expect(walk.page.get_by_role("heading", name="Sign in to Linchpin")).to_be_visible()


STEPS = (a_person_finds_convert_in_the_menu, a_complete_pdf_gives_its_text, an_incomplete_pdf_says_what_is_missing,
         the_result_stays_while_the_person_uses_another_app, a_new_file_asks_before_it_removes_text, a_word_file_shows_only_its_text,
         the_largest_files_work, each_failure_says_what_to_do, a_person_can_cancel, it_works_on_a_phone, the_original_page_has_room, the_keyboard_is_enough,
         a_signed_out_person_gets_no_text)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--auth-server", type=Path, required=True)
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--module-dir", type=Path, required=True, help="the folder with convert.js and convert_bg.wasm")
    parser.add_argument("--chromium", help="the Chromium program; without it, Playwright uses its own")
    parser.add_argument("--shots", type=Path, help="write pictures of the screens here")
    options = parser.parse_args()
    running, problems = [], []
    with tempfile.TemporaryDirectory(prefix="convert-browser-") as directory:
        folder = Path(directory)
        try:
            port, accepted, link = start(folder, options, running)
            with sync_playwright() as playwright:
                browser = playwright.chromium.launch(executable_path=options.chromium, args=[
                    f"--ignore-certificate-errors-spki-list={accepted}", f"--host-resolver-rules=MAP {HOST}:443 127.0.0.1:{port}"])
                context = browser.new_context(accept_downloads=True, viewport={"width": 1440, "height": 900},
                                              permissions=["clipboard-read", "clipboard-write"])
                context.set_default_timeout(15_000)
                page = context.new_page()
                page.on("pageerror", lambda error: problems.append(f"page error: {error}"))
                page.on("console", lambda m: problems.append(m.text) if "Content Security Policy" in m.text else None)
                devtools = context.new_cdp_session(page)
                devtools.send("WebAuthn.enable")
                devtools.send("WebAuthn.addVirtualAuthenticator", {"options": {
                    "protocol": "ctap2", "transport": "internal", "hasResidentKey": True, "hasUserVerification": True,
                    "isUserVerified": True, "automaticPresenceSimulation": True}})
                page.goto(f"{ORIGIN}/bootstrap#{link}")
                page.get_by_role("button", name="Create passkey and sign in", exact=True).click()
                page.wait_for_url("**/app/admin**")
                page.goto(ORIGIN + "/app/")
                walk = Walk(context, page, folder, options.shots)
                for step in STEPS:
                    try:
                        step(walk)
                    except Exception:
                        walk.picture("fault")
                        print(f"FAULT {step.__name__}; problems: {problems}\n{(folder / 'services.log').read_text()[-3000:]}")
                        raise
                    print(f"ok    {step.__name__.replace('_', ' ')}", flush=True)
                browser.close()
            assert not problems, problems
            log = (folder / "services.log").read_text()
            assert "Lease" not in log and ".pdf" not in log, "the log must not name a file or hold its text"
        finally:
            for program in running:
                program.terminate()
                program.wait(10)
    print("Convert works from sign-in to download")


if __name__ == "__main__":
    main()
