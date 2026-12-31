#!/usr/bin/env python3
"""Use a pilot download in a real browser: sign-in, passkeys, recovery, People, Firm, email and Share.

It installs the download in real containers, as rehearse_pilot_zip.py does. The Tailscale devices are
synthetic: a small HTTPS front applies serve.json and share-serve.json. The passkeys are virtual, the
email stays in the stack, and all data is synthetic. Needs Docker, openssl, Playwright and Chromium.
It removes its containers and data. This is browser automation, not a check by a person.
"""

import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time
import urllib.parse
import urllib.request

from playwright.sync_api import expect, sync_playwright

import rehearse_pilot_zip as pilot

ORIGIN, SHARE_ORIGIN = f"https://{pilot.HOST}", f"https://{pilot.SHARE_HOST}"
STAFF, SECOND, THIRD = "staff@example.invalid", "second@example.invalid", "third@example.invalid"
ADMIN, RELAY = "admin@example.invalid", "relay.example.invalid"
OVERLAY = pilot.OVERLAY + f"""
  net:
    ports: ["127.0.0.1::9443", "127.0.0.1::8025"]
  front:
    image: ${{LINCHPIN_IMAGE}}
    init: true
    network_mode: service:net
    entrypoint: [python3, /front/front.py]
    volumes: ["./front:/front:ro", "./serve.json:/staff.json:ro", "./share-serve.json:/share.json:ro"]
  mail:
    image: axllent/mailpit@sha256:e22dce5b36f93c77082e204a3942fb6b283b7896e057458400a4c88344c3df68
    network_mode: service:net
    environment: {{MP_SMTP_BIND_ADDR: "127.0.0.1:1025", MP_UI_BIND_ADDR: "0.0.0.0:8025"}}
  # The mail server that the administrator changes to. As a real one, it is another host with TLS.
  relay:
    image: axllent/mailpit@sha256:e22dce5b36f93c77082e204a3942fb6b283b7896e057458400a4c88344c3df68
    ports: ["127.0.0.1::8025"]
    networks: {{default: {{aliases: [{RELAY}]}}}}
    volumes: ["./relay:/relay:ro"]
    environment:
      MP_SMTP_TLS_CERT: /relay/cert.pem
      MP_SMTP_TLS_KEY: /relay/key.pem
      MP_SMTP_REQUIRE_STARTTLS: "true"
      MP_SMTP_AUTH_ACCEPT_ANY: "true"
  auth:
    environment: {{SSL_CERT_FILE: /relay/cert.pem}}
    volumes: ["./relay/cert.pem:/relay/cert.pem:ro"]
"""
# Tailscale Serve: the longest matching path of the host's file, and the address of the caller.
FRONT = f"""
import http.client, json, ssl, urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
def routes(name):
    (web,) = json.load(open(f"/{{name}}.json"))["Web"].values()
    return sorted(((path, handler["Proxy"]) for path, handler in web["Handlers"].items()), key=lambda r: -len(r[0]))
ROUTES = {{"{pilot.HOST}": routes("staff"), "{pilot.SHARE_HOST}": routes("share")}}
class Front(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *_): pass
    def go(self):
        body = self.rfile.read(int(self.headers.get("content-length") or 0))
        host = self.headers["host"]
        found = next((r for r in ROUTES[host] if self.path.startswith(r[0])), None)
        if not found: return self.send_error(404)
        target = urllib.parse.urlsplit(found[1])
        upstream = http.client.HTTPConnection(target.hostname, target.port, timeout=60)
        upstream.putrequest(self.command, (target.path or "/") + self.path[len(found[0]):], skip_host=True, skip_accept_encoding=True)
        for name, value in self.headers.items():
            if name.lower() not in ("x-test-address", "x-forwarded-for", "connection"): upstream.putheader(name, value)
        # The browser itself asks for the service worker, without the address of a person.
        for name, value in (("For", self.headers.get("x-test-address", "100.64.0.9")), ("Proto", "https"), ("Host", host)):
            upstream.putheader("X-Forwarded-" + name, value)
        try:
            upstream.endheaders(body)
            answer = upstream.getresponse()
            data = answer.read()
        except OSError: return self.send_error(502)
        self.send_response_only(answer.status)
        for name, value in answer.getheaders():
            if name.lower() not in ("transfer-encoding", "content-length", "connection"): self.send_header(name, value)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        if self.command != "HEAD": self.wfile.write(data)
    do_GET = do_HEAD = do_POST = do_PUT = do_DELETE = go
server = ThreadingHTTPServer(("0.0.0.0", 9443), Front)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain("/front/cert.pem", "/front/key.pem")
server.socket = context.wrap_socket(server.socket, server_side=True, do_handshake_on_connect=False)
server.serve_forever()
"""
EMAIL_ON = """python3 - <<'END'
import json
setting = {"smtp": {"host": "127.0.0.1", "port": 1025, "tls": "plain", "from": "auth@example.invalid"}}
open("/data/mail-config/mail.json", "w").write(json.dumps(setting))
END"""


def certificate(folder, *names):
    """A certificate for these names, and the hash that lets this browser accept only that one."""
    folder.mkdir(exist_ok=True)
    subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-keyout", folder / "key.pem",
                    "-out", folder / "cert.pem", "-subj", f"/CN={names[0]}",
                    "-addext", "basicConstraints=critical,CA:FALSE",
                    "-addext", "subjectAltName=" + ",".join(f"DNS:{name}" for name in names)], check=True, capture_output=True)
    public = subprocess.run(["openssl", "x509", "-in", folder / "cert.pem", "-pubkey", "-noout"], check=True, capture_output=True).stdout
    der = subprocess.run(["openssl", "pkey", "-pubin", "-outform", "der"], input=public, check=True, capture_output=True).stdout
    return base64.b64encode(hashlib.sha256(der).digest()).decode()


class Person:
    """One browser with its own cookies, network address and virtual passkey device."""
    count = 0

    def __init__(self, walk, verified=True):
        Person.count += 1
        # The services limit attempts for each address.
        self.context = walk.browser.new_context(accept_downloads=True, extra_http_headers={"x-test-address": f"100.64.1.{Person.count}"})
        self.page = self.context.new_page()
        self.page.on("pageerror", lambda error: walk.problems.append(f"page error: {error}"))
        self.page.on("console", lambda m: walk.problems.append(m.text) if "Content Security Policy" in m.text else None)
        self.devtools = self.context.new_cdp_session(self.page)
        self.devtools.send("WebAuthn.enable")
        self.device = self.devtools.send("WebAuthn.addVirtualAuthenticator", {"options": {
            "protocol": "ctap2", "transport": "internal", "hasResidentKey": True, "hasUserVerification": True,
            "isUserVerified": verified, "automaticPresenceSimulation": True}})["authenticatorId"]

    def go(self, path):
        return self.page.goto(ORIGIN + path)

    def press(self, name):
        self.page.get_by_role("button", name=name, exact=True).click()

    def at(self, path):
        self.page.wait_for_url(ORIGIN + path)

    def refused(self, text=""):
        """The page says why, and the person has no session."""
        expect(self.page.locator("#status")).to_have_text(re.compile(rf"\S.*{text}|{text}.*\S", re.I | re.S))
        assert not self.signed_in(), "a refused person has a session"

    def signed_in(self):
        """From another page, so that a message on this one stays."""
        page = self.context.new_page()
        try:
            page.goto(ORIGIN + "/app/profile")
            return page.get_by_role("heading", level=1, name="Profile").is_visible()
        finally:
            page.close()

    def use_passkey(self, next_page="/app/"):
        self.go("/login?next=" + next_page)
        self.press("Sign in with passkey")

    def add_passkey(self):
        self.go("/passkeys")
        self.press("Register a passkey")
        expect(self.page.get_by_role("button", name="Remove passkey")).to_be_visible()

    def ask_for_code(self, email):
        self.go("/login?next=/app/&restart=1")
        self.page.fill("#email", email)
        self.press("Send code")
        expect(self.page.locator("#code")).to_be_visible()

    def use_code(self, code, recovery=None):
        self.page.fill("#code", code)
        if recovery:
            self.page.fill("#recovery", recovery)
        self.press("Sign in")

    def sign_out(self):
        self.go("/")
        self.press("Sign out")
        self.page.wait_for_url("**/login?signed_out=1")

    def tab_to(self, target):
        """Go to this link or field with the Tab key only."""
        for _ in range(80):
            if target.evaluate("element => element === document.activeElement"):
                return
            self.page.keyboard.press("Tab")
        raise AssertionError(f"the keyboard does not reach {target}")

    def type_in(self, name, text):
        self.tab_to(self.page.locator(f"[name='{name}']"))
        self.page.keyboard.press("Control+a")
        self.page.keyboard.type(text)

    def submit(self, action, **fields):
        """Fill and send the form with this action, as the page shows it."""
        form = self.page.locator(f"form[action='{action}']").first
        for name, value in fields.items():
            form.locator(f"[name='{name}']:not([type=hidden])").fill(value)
        with self.page.expect_response(lambda r: r.request.method == "POST") as answer:
            form.get_by_role("button").first.click()
        assert answer.value.status < 400, f"{action} answered {answer.value.status}"
        self.page.wait_for_load_state()

    def submit_and_confirm(self, action, **fields):
        self.submit(action, **fields)
        self.submit(action + "/confirm")

    def shows(self, path, text, shown=True):
        self.go(path)
        place = expect(self.page.locator("main"))
        (place.to_contain_text if shown else place.not_to_contain_text)(text)


class Walk:
    def __init__(self, browser, stack, link, mail, relay):
        self.browser, self.stack, self.link, self.mail, self.relay = browser, stack, link, mail, relay
        self.problems, self.secrets = [], [link]
        self.admin = self.staff = self.staff_page = None

    def mailed(self, address):
        query = urllib.parse.urlencode({"query": f"to:{address}"})
        with urllib.request.urlopen(f"{self.mail}/api/v1/search?{query}") as answer:
            return json.load(answer)["messages"]

    def code(self, address, digits=8):
        """The code of the newest email with a code to this address. An invitation has none. Then delete the emails."""
        end, found = time.monotonic() + 30, None
        while not found:
            assert time.monotonic() < end, f"no email with a code for {address}"
            time.sleep(0.2)
            for message in self.mailed(address):
                with urllib.request.urlopen(f"{self.mail}/api/v1/message/{message['ID']}") as answer:
                    if found := re.search(rf"\b\d{{{digits}}}\b", json.load(answer)["Text"]):
                        break
        code = found[0]
        urllib.request.urlopen(urllib.request.Request(f"{self.mail}/api/v1/messages", method="DELETE")).close()
        self.secrets.append(code)
        return code

    def add_member(self, name, email, administrator=False):
        self.admin.go("/app/admin/people")
        self.admin.page.locator("summary", has_text="Add member").click()  # The form is closed at first.
        if administrator:
            self.admin.page.check("input[name=is_admin][value='1']")
        self.admin.submit("/app/admin/people/add", display_name=name, email=email)
        self.admin.go("/app/admin/people")
        return self.admin.page.locator("tr", has_text=email).locator("a").first.get_attribute("href")


def the_first_link_makes_one_administrator(walk):
    stranger = Person(walk)
    stranger.go("/bootstrap#" + "0" * 64)
    stranger.press("Create passkey and sign in")
    stranger.refused()
    walk.admin = Person(walk)
    walk.admin.go("/bootstrap#" + walk.link)
    walk.admin.press("Create passkey and sign in")
    walk.admin.page.wait_for_url("**/app/admin**")
    session = [c for c in walk.admin.context.cookies() if c["httpOnly"]]
    assert session and all(c["secure"] and c["sameSite"] in ("Strict", "Lax") for c in session), "the session cookie is not protected"
    # The same tab, then a new browser.
    for person in (stranger, Person(walk)):
        person.go("/bootstrap#" + walk.link)
        person.press("Create passkey and sign in")
        person.refused()


def an_administrator_opens_each_page(walk):
    for name in ("", "search", "profile", "settings", "sign", "share", "share/sent", "admin", "admin/people", "admin/firm", "admin/plan",
                 "admin/onboarding", "admin/signing", "admin/sharing", "admin/email", "admin/recording", "admin/system"):
        answer = walk.admin.go("/app/" + name)
        assert answer.status == 200 and walk.admin.page.url == f"{ORIGIN}/app/{name}", f"/app/{name}: {answer.status} {walk.admin.page.url}"


def a_sign_out_ends_the_session(walk):
    copied = walk.admin.context.cookies()
    walk.admin.sign_out()
    thief = Person(walk)
    thief.context.add_cookies(copied)
    assert not walk.admin.signed_in() and not thief.signed_in(), "a session works after sign-out"


def only_the_right_verified_passkey_signs_in(walk):
    walk.admin.use_passkey("/app/settings")
    walk.admin.at("/app/settings")
    walk.admin.sign_out()
    walk.admin.use_passkey("https://other.example/")
    walk.admin.page.get_by_role("heading", level=1, name="Signed in").wait_for()
    assert walk.admin.page.url.startswith(ORIGIN + "/"), "sign-in left the site"
    other = Person(walk)
    other.use_passkey()
    other.refused()
    # The administrator's own passkey, but the device did not check a PIN or a fingerprint.
    (credential,) = walk.admin.devtools.send("WebAuthn.getCredentials", {"authenticatorId": walk.admin.device})["credentials"]
    unverified = Person(walk, verified=False)
    unverified.devtools.send("WebAuthn.addCredential", {"authenticatorId": unverified.device, "credential": credential})
    unverified.use_passkey()
    unverified.refused()


def a_member_signs_in_with_an_email_code(walk):
    walk.staff_page = walk.add_member("Test Staff", STAFF)
    walk.staff = Person(walk)
    walk.staff.go("/login")
    expect(walk.staff.page.locator("#email")).to_have_count(0)  # Email is off.
    pilot.in_folder(walk.stack, EMAIL_ON)
    pilot.compose(walk.stack, "restart", "auth", "app")
    pilot.compose(walk.stack, "exec", "-T", "edge", "python3", "-c", pilot.PROBE)
    assert walk.admin.signed_in(), "a restart ended the session"
    walk.staff.ask_for_code(STAFF)
    code = walk.code(STAFF)
    walk.staff.use_code(f"{(int(code) + 1) % 10**8:08}")
    walk.staff.refused()
    walk.staff.use_code(code)
    walk.staff.at("/app/")


def an_unknown_address_looks_the_same_and_gets_no_email(walk):
    unknown = Person(walk)
    unknown.ask_for_code("nobody@example.invalid")
    # A later email arrives, so an earlier one would be here.
    known = Person(walk)
    known.ask_for_code(STAFF)
    end = time.monotonic() + 30
    while not walk.mailed(STAFF):
        assert time.monotonic() < end, "no email for the known address"
        time.sleep(0.2)
    assert not walk.mailed("nobody@example.invalid"), "an unknown address got an email"
    walk.code(STAFF)


def a_staff_member_cannot_open_admin(walk):
    for path in ("/app/admin", "/app/admin/people", "/app/admin/firm", walk.staff_page):
        assert walk.staff.go(path).status == 403, f"a staff member opened {path}"


def a_new_device_needs_a_passkey_or_a_recovery_code(walk):
    walk.staff.add_passkey()
    walk.staff.sign_out()
    walk.staff.use_passkey()
    walk.staff.at("/app/")
    second_page = walk.add_member("Test Second", SECOND, administrator=True)
    # Email is on now, so the new person gets an invitation. It has no code and no sign-in link.
    second_row = walk.admin.page.locator("tr", has_text=SECOND)
    expect(second_row).to_contain_text("Invited")
    (invitation,) = walk.mailed(SECOND)
    assert not re.search(r"\b\d{6,8}\b|/bootstrap", invitation["Snippet"]), "the invitation has a code or a sign-in link"
    second = Person(walk)
    second.ask_for_code(SECOND)
    second.use_code(walk.code(SECOND))
    second.at("/app/")
    assert second.go("/app/admin/people").status == 200, "a second administrator cannot open People"
    walk.admin.go("/app/admin/people")
    expect(second_row).to_contain_text("Active")
    second.add_passkey()
    walk.admin.go("/app/admin/people/policy/confirm?enabled=1")
    walk.admin.submit("/app/admin/people/policy")
    device = Person(walk)
    device.ask_for_code(STAFF)
    device.use_code(walk.code(STAFF))
    device.refused("requires a passkey")
    walk.admin.go(second_page)
    walk.admin.press("Issue recovery code")
    walk.admin.page.get_by_role("heading", level=1, name="Recovery code").wait_for()
    recovery = walk.admin.page.locator("code").first.inner_text()
    walk.secrets.append(recovery)
    device = Person(walk)
    device.ask_for_code(SECOND)
    device.use_code(walk.code(SECOND), recovery)
    device.at("/app/")
    again = Person(walk)
    again.ask_for_code(SECOND)
    again.use_code(walk.code(SECOND), recovery)
    again.refused("recovery code")


def a_disabled_member_is_out_until_enabled(walk):
    def change(action):
        walk.admin.go(f"{walk.staff_page}/state/confirm?action={action}")
        walk.admin.submit(walk.staff_page + "/state")
    change("disable")
    walk.staff.use_passkey()
    walk.staff.refused()
    change("enable")
    walk.staff.use_passkey()
    walk.staff.at("/app/")


def an_administrator_changes_the_firm_and_a_role(walk):
    admin, firm = walk.admin, "/app/admin/firm"
    page, details = admin.page, {"name": "Synthetic Firm LLP", "address": "1 Test Street\nToronto ON M5V 0A1"}
    lawyer = {"new.name": "Test Lawyer", "new.lso_number": "12345A", "new.phone": "416-555-0100", "new.email": "lawyer@example.invalid"}
    # One save for the firm and its lawyers.
    admin.go(firm)
    page.locator("summary", has_text="Add a lawyer").click()
    admin.submit(firm + "/save", **details, **lawyer)
    admin.shows(firm, "Test Lawyer")
    for label, value in (("Firm name", details["name"]), ("Address", details["address"])):
        expect(page.get_by_label(label, exact=True)).to_have_value(value)
    page.locator("summary[aria-label='Edit Test Lawyer']").click()
    page.locator("input[name^='lawyer.'][name$='.name']").fill("Changed Lawyer")
    admin.submit(firm + "/save")
    admin.shows(firm, "Changed Lawyer")
    # Only the removal of a lawyer asks again.
    page.get_by_role("link", name="Remove Changed Lawyer").click()
    admin.submit(firm + "/lawyer/remove")
    admin.shows(firm, "Changed Lawyer", shown=False)
    admin.go("/app/admin/onboarding")
    expect(page.locator("#step-firm > summary")).to_contain_text("Done")
    admin.go("/app/admin/recording")
    admin.submit("/app/admin/recording", notice="Synthetic recording notice")
    admin.shows("/app/admin/recording", "Synthetic recording notice")
    admin.go(walk.staff_page)
    admin.submit(walk.staff_page + "/role")
    admin.shows(walk.staff_page, "Change to Staff")
    assert walk.staff.go("/app/admin").status == 200, "a new administrator cannot open Admin"
    admin.page.get_by_role("link", name="Change to Staff").click()
    admin.submit(walk.staff_page + "/role")
    admin.shows(walk.staff_page, "Make administrator")
    assert walk.staff.go("/app/admin").status == 403, "the open session kept the old role"


def an_administrator_changes_the_mail_server_with_the_keyboard(walk):
    admin, page, earlier = walk.admin, walk.admin.page, walk.mail
    size, password = page.viewport_size, "synthetic-relay-password"
    walk.secrets.append(password)

    def fits():
        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth"), f"{page.url} is wider than a phone"

    page.set_viewport_size({"width": 360, "height": 640})
    admin.shows("/app/admin/email", "1025")
    fits()
    admin.tab_to(page.locator("summary", has_text="Change email server"))
    page.keyboard.press("Enter")
    expect(page.locator("#host")).to_be_visible()
    fits()
    for name, text in {"host": RELAY, "port": "1025", "username": "relay", "password": password, "from": "firm@example.invalid"}.items():
        admin.type_in(name, text)
    page.keyboard.press("Enter")
    expect(page.locator("#code")).to_be_visible(timeout=30_000)
    fits()
    admin.shows("/app/admin/email", "127.0.0.1")  # The change waits for the code.
    expect(page.locator("#code")).to_be_visible()
    walk.mail = walk.relay
    admin.type_in("code", walk.code(ADMIN, digits=6))
    page.keyboard.press("Enter")
    # The other address, ?done=email-no-notice, says that the earlier server did not take each notice.
    page.wait_for_url(ORIGIN + "/app/admin/email?done=email", timeout=30_000)
    expect(page.locator("main")).to_contain_text("Email is changed")
    page.set_viewport_size(size)
    admin.shows("/app/admin/email", RELAY)
    admin.shows("/app/admin/email", password, shown=False)
    assert not walk.mailed(ADMIN), "the notice went through the new server"
    walk.mail = earlier
    for address in (ADMIN, SECOND):
        assert any("email server" in message["Subject"] for message in walk.mailed(address)), f"no notice for {address}"
    # Without a restart, the next sign-in code comes from the new server.
    walk.mail = walk.relay
    walk.add_member("Test Third", THIRD)
    third = Person(walk)
    third.ask_for_code(THIRD)
    third.use_code(walk.code(THIRD))
    third.at("/app/")


def publish(walk, text):
    """Publish a file and note, or a note alone. Return the link and password, or None and the reason."""
    page = walk.staff.page
    walk.staff.go("/app/share")
    if text is not None:
        page.set_input_files("#share-files", {"name": "synthetic.txt", "mimeType": "text/plain", "buffer": text.encode()})
    page.fill("#share-note", "Synthetic note")
    page.click("#share-review")
    page.click("#share-publish")
    refusal = page.locator("#share-status").filter(has_text="Nothing was published")
    page.locator("#share-result").or_(refusal).filter(visible=True).first.wait_for(timeout=60_000)
    if refusal.is_visible():
        return None, refusal.inner_text()
    link, password = page.input_value("#share-link"), page.input_value("#share-password")
    walk.secrets += [link.split("#", 1)[1], password]
    return link, password


def a_recipient_opens_a_shared_file_once(walk):
    text = "synthetic file text"
    link, password = publish(walk, text)
    assert link and link.startswith(SHARE_ORIGIN + "/s/"), f"no link of the public device: {password if not link else ''}"
    recipient = Person(walk)
    recipient.page.goto(link)
    recipient.page.click("#open")
    recipient.page.get_by_label("Password", exact=True).fill(password)
    recipient.press("Open")
    expect(recipient.page.locator("#note")).to_have_text("Synthetic note")
    with recipient.page.expect_download() as download:
        recipient.page.locator("a[download]").click()
    assert download.value.path().read_text() == text, "the recipient got another file"
    late = Person(walk)
    with late.page.expect_response("**/v1/shares/**") as answer:
        late.page.goto(link)
        if late.page.locator("#open").is_visible():
            late.page.click("#open")
    assert answer.value.status >= 400, "a link opened two times"
    walk.staff.shows("/app/share/sent", "Opened")


def the_free_plan_publishes_files_and_notes_past_five(walk):
    for _ in range(5):
        link, password_or_reason = publish(walk, "synthetic file text")
        assert link, password_or_reason

    link, password = publish(walk, None)
    assert link, password
    recipient = Person(walk)
    recipient.page.goto(link)
    recipient.page.click("#open")
    recipient.page.get_by_label("Password", exact=True).fill(password)
    recipient.press("Open")
    expect(recipient.page.locator("#note")).to_have_text("Synthetic note")


def a_removed_passkey_does_not_sign_in(walk):
    walk.staff.go("/passkeys")
    walk.staff.page.get_by_role("button", name="Remove passkey").first.click()
    expect(walk.staff.page.get_by_text("No passkeys are registered")).to_be_visible()
    walk.staff.sign_out()
    walk.staff.use_passkey()
    walk.staff.refused()


# In this order: each step uses the people that the steps before it made.
STEPS = (the_first_link_makes_one_administrator, an_administrator_opens_each_page, a_sign_out_ends_the_session,
         only_the_right_verified_passkey_signs_in, a_member_signs_in_with_an_email_code,
         an_unknown_address_looks_the_same_and_gets_no_email, a_staff_member_cannot_open_admin,
         a_new_device_needs_a_passkey_or_a_recovery_code, a_disabled_member_is_out_until_enabled,
         an_administrator_changes_the_firm_and_a_role, an_administrator_changes_the_mail_server_with_the_keyboard, a_recipient_opens_a_shared_file_once,
         the_free_plan_publishes_files_and_notes_past_five, a_removed_passkey_does_not_sign_in)


def use(walk, evidence, steps):
    for step in steps:
        name = step.__name__.replace("_", " ")
        try:
            step(walk)
            assert not walk.problems, walk.problems
        except Exception:
            for number, page in enumerate(page for context in walk.browser.contexts for page in context.pages):
                page.screenshot(path=evidence / f"failed-{number}.png")
            print(f"FAILED - {name}", flush=True)
            raise
        print(f"ok - {name}", flush=True)
    logs = pilot.compose(walk.stack, "logs")
    assert not any(secret in logs for secret in walk.secrets), "a link, code or password is in the container logs"
    print("ok - no link, code or password is in the container logs")


def main(description=__doc__, steps=STEPS, overlay="", options=(), before_setup=None, after_setup=None):
    """Another rehearsal can use other steps. It can also change the stack folder before and after setup."""
    parser = argparse.ArgumentParser(description=description, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("download", type=Path, help="the ZIP of make-pilot-zip.py")
    parser.add_argument("--chromium", required=True)
    parser.add_argument("--evidence", required=True, type=Path, help="folder for pictures of a failure")
    for name, meaning in options:
        parser.add_argument(name, required=True, help=meaning)
    args = parser.parse_args()
    args.evidence.mkdir(parents=True, exist_ok=True)
    pilot.forget_other_stacks()
    with tempfile.TemporaryDirectory(dir=Path.home()) as directory:
        stack = pilot.unpack(args.download, directory, f"browser-rehearsal-{os.getpid()}", OVERLAY + overlay)
        accepted = certificate(stack / "front", pilot.HOST, pilot.SHARE_HOST)
        (stack / "front/front.py").write_text(FRONT)
        certificate(stack / "relay", RELAY)
        if before_setup:
            before_setup(stack, args)
        try:
            pilot.compose(stack, "up", "-d")
            link = pilot.token(pilot.in_terminal(stack, ["init"], pilot.ANSWERS))
            if after_setup:
                after_setup(stack)
            pilot.compose(stack, "up", "-d")
            pilot.compose(stack, "exec", "-T", "edge", "python3", "-c", pilot.PROBE)
            pilot.compose(stack, "exec", "-T", "share-edge", "python3", "-c", pilot.SHARE_PROBE)
            front, mail, relay = (pilot.compose(stack, "port", *place).strip() for place in (("net", "9443"), ("net", "8025"), ("relay", "8025")))
            with sync_playwright() as playwright:
                browser = playwright.chromium.launch(executable_path=args.chromium, args=[
                    "--no-sandbox", f"--ignore-certificate-errors-spki-list={accepted}",
                    f"--host-resolver-rules=MAP {pilot.HOST}:443 {front},MAP {pilot.SHARE_HOST}:443 {front}"])
                use(Walk(browser, stack, link, f"http://{mail}", f"http://{relay}"), args.evidence, steps)
                browser.close()
        finally:
            pilot.compose(stack, "--profile", "setup", "down", "-v")
            pilot.in_folder(stack, "find /data -mindepth 1 -delete")
    print("Browser rehearsal passed.")


if __name__ == "__main__":
    main()
