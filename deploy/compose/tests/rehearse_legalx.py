#!/usr/bin/env python3
"""Use the LegalX plugin in a real browser, from approval to a removed key. A synthetic server takes the place of LegalX.

It installs the download with compose.legalx.yaml, in real containers, as rehearse_browser.py does. All data and keys
are synthetic. CI does not run it, because the image of the plugin is private. The published image trusts only public
certificates. Thus --image must be a test build that trusts the certificate in SSL_CERT_FILE.
"""

import json
from pathlib import Path
import re

from playwright.sync_api import expect

import rehearse_browser as rehearsal
import rehearse_pilot_zip as pilot
from rehearse_browser import Person

RECEIPTS = Path(__file__).resolve().parents[3] / "services/app/tests/it/plugin-activation-receipts.json"
PACKAGE, HOST = "firm.legalx", "mcp.legalx.ca"
PAGE, ADMIN = f"/app/plugins/{PACKAGE}", f"/app/admin/plugins/packages/{PACKAGE}"
KEY, REVOKED = ("lxf_" + (word * 9)[:43] for word in ("works", "revoked"))
ACT, PROVISION, WORDS, NOTICE = "invented-act", "s. 1", "Invented words of the provision", "Invented disclaimer"
OVERLAY = f"""
  legalx:
    environment: {{SSL_CERT_FILE: /synthetic/cert.pem}}
    volumes: ["./synthetic/cert.pem:/synthetic/cert.pem:ro"]
  synthetic-legalx:
    image: ${{LINCHPIN_IMAGE}}
    user: "0:0"
    init: true
    entrypoint: [python3, /synthetic/server.py]
    volumes: ["./synthetic:/synthetic"]
    networks:
      legalx-egress: {{aliases: [{HOST}]}}
"""
# It answers as the MCP library of LegalX does, and records each request.
SERVER = f"""
import json, ssl
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
ANSWER = {{"instrument_slug": "{ACT}", "instrument_title": "Invented Act", "canonical_ref": "{PROVISION}", "text": "{WORDS}",
          "children": [], "disclaimer": "{NOTICE}"}}
class Server(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *_): pass
    def answer(self):
        body = json.loads(self.rfile.read(int(self.headers.get("content-length") or 0)) or b"null")
        bearer = self.headers.get("authorization")
        with open("/synthetic/requests", "a") as log: log.write(json.dumps([self.command, self.path, bearer, body]) + "\\n")
        method, status, result = (body or {{}}).get("method"), 202, None
        if bearer != "Bearer {KEY}": status = 401
        elif method == "initialize": status, result = 200, {{"protocolVersion": "2025-06-18", "capabilities": {{}}}}
        elif method == "tools/call": status, result = 200, {{"content": [], "isError": False, "structuredContent": {{"result": ANSWER}}}}
        text = json.dumps({{"jsonrpc": "2.0", "id": body["id"], "result": result}}).encode() if result else b""
        self.send_response(status)
        for name, value in (("content-type", "application/json"), ("mcp-session-id", "synthetic"), ("content-length", str(len(text)))):
            self.send_header(name, value)
        self.end_headers()
        self.wfile.write(text)
    do_POST = do_DELETE = answer
server = ThreadingHTTPServer(("", 443), Server)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain("/synthetic/cert.pem", "/synthetic/key.pem")
server.socket = context.wrap_socket(server.socket, server_side=True, do_handshake_on_connect=False)
server.serve_forever()
"""
# On the network of the plugin service, with its token: another tool of LegalX.
OTHER_TOOL = """
import json, ssl, sys, urllib.request
context = ssl.create_default_context(cafile="/config/ca.pem")
context.verify_flags &= ~ssl.VERIFY_X509_STRICT
body = json.dumps({"version": 2, "operation": "legalx.search_canlii", "inputs": {"case_words": "invented"}}).encode()
request = urllib.request.Request("https://legalx-proxy:8443/v2/action", data=body, headers={
    "Authorization": "Bearer " + open("/config/legalx/token").read(), "Content-Type": "application/json"})
try: answer = urllib.request.urlopen(request, timeout=5, context=context).read()
except urllib.error.HTTPError as reply: answer = reply.read()
if b"operation_unavailable" not in answer: sys.exit(f"unexpected answer: {answer}")
"""


def add_legalx(stack, args):
    settings = stack / ".env"
    text = settings.read_text().replace(":rehearsal.yaml", ":compose.legalx.yaml:rehearsal.yaml")
    settings.write_text(f"{text}\nLINCHPIN_LEGALX_IMAGE={args.image}\n")
    rehearsal.certificate(stack / "synthetic", HOST)
    (stack / "synthetic/server.py").write_text(SERVER)
    (stack / "synthetic/requests").touch()
    (stack / "synthetic/manifest.json").write_bytes(Path(args.manifest).read_bytes())


def activate(stack):
    """Use the public synthetic receipt, as the test stack does."""
    receipts, path = json.loads(RECEIPTS.read_text()), stack / "data/plugins-config/plugins.json"
    settings = json.loads(path.read_text()) | {"deployment_id": receipts["deployment"],
                                               "receipt_keys": {receipts["key_id"]: receipts["public_key"]}}
    path.write_text(json.dumps(settings))
    (stack / "data/plugins-state/receipt/module.lm1").write_text(receipts["first"])
    pilot.compose(stack, "restart", "plugins")  # It can already run with the settings from setup.


def requests(walk):
    """The requests since the last call."""
    path = walk.stack / "synthetic/requests"
    found = [json.loads(line) for line in path.read_text().splitlines()]
    new = found[getattr(walk, "seen", 0):]
    walk.seen = len(found)
    return new


def look_up(walk):
    walk.staff.go(PAGE)
    walk.staff.page.get_by_label("Act ID").fill(ACT)
    walk.staff.page.get_by_label("Provision", exact=False).first.fill(PROVISION)
    with walk.staff.page.expect_navigation():
        walk.staff.press("Read provision")
    return walk.staff.page.locator("main").inner_text()


def open_package(walk):
    """Auth has 2 seconds for each check. On a busy computer, the page can ask the administrator to load it again."""
    for _ in range(3):
        walk.admin.go(ADMIN)
        if "Load the page again" not in walk.admin.page.locator("main").inner_text():
            return
    raise AssertionError("the package page cannot be read")


def give_access(walk, allow):
    open_package(walk)
    with walk.admin.page.expect_navigation():
        walk.admin.page.get_by_role("button", name=re.compile(f"^{'Give access to' if allow else 'Remove access for'} Test Staff")).click()


def save_key(walk, key):
    walk.secrets.append(key)
    open_package(walk)
    walk.admin.submit(f"{ADMIN}/keys/api_key", value=key)
    walk.admin.shows(ADMIN, "Configured")
    assert key not in walk.admin.page.content(), "the page shows the key"


def an_administrator_approves_the_plugin(walk):
    admin = walk.admin
    admin.go("/app/admin/plugins/upload")
    admin.submit("/app/admin/plugins/upload", manifest=(walk.stack / "synthetic/manifest.json").read_text())
    admin.page.get_by_role("link", name="Review this version").click()
    expect(admin.page.locator("main")).to_contain_text("https://legalx-proxy:8443/v2/action")
    admin.press("Approve this version")
    admin.page.locator("form[action$='/enable'] button").click()
    expect(admin.page.locator("main")).to_contain_text("Enabled. Add the keys")


def staff_without_access_see_nothing(walk):
    walk.staff.shows("/app/plugins", "LegalX", shown=False)
    assert walk.staff.go(PAGE).status >= 400, "staff without access opened the plugin"
    assert not requests(walk), "the server got a request"


def without_a_key_there_is_no_lookup(walk):
    give_access(walk, True)
    walk.staff.shows(PAGE, "Key missing")
    expect(walk.staff.page.get_by_role("button", name="Read provision")).to_be_disabled()
    assert not requests(walk), "the server got a request"


def a_lookup_sends_only_the_typed_words(walk):
    save_key(walk, KEY)
    text = look_up(walk)
    assert WORDS in text and NOTICE in text, f"no result: {text}"
    sent = requests(walk)
    assert [(kind, path, bearer) for kind, path, bearer, _ in sent] == [(kind, "/mcp", f"Bearer {KEY}") for kind in ("POST", "POST", "POST", "DELETE")], \
        "unexpected requests"
    (call,) = [body["params"] for *_, body in sent if (body or {}).get("method") == "tools/call"]
    assert call == {"name": "get_provision", "arguments": {"slug": ACT, "canonical_ref": PROVISION}}, f"unexpected call: {call}"
    rest = json.dumps([body for *_, body in sent if (body or {}).get("method") != "tools/call"])
    assert not any(word in rest for word in (ACT, "Test Staff", rehearsal.STAFF, pilot.HOST)), "another request has firm data"


def another_tool_is_refused(walk):
    image = re.search(r"(?m)^LINCHPIN_IMAGE=(.*)$", (walk.stack / ".env").read_text())[1]
    pilot.run_beside(walk.stack, "net", image, OTHER_TOOL)
    assert not requests(walk), "the server got a request"


def the_key_comes_back_after_a_restart_and_is_only_in_memory(walk):
    pilot.compose(walk.stack, "restart", "plugins", "legalx")
    pilot.compose(walk.stack, "exec", "-T", "edge", "python3", "-c", pilot.PROBE)
    pilot.compose(walk.stack, "exec", "-T", "legalx", "grep", "-q", "^tmpfs /run/plugin-keys ", "/proc/mounts")
    assert WORDS in look_up(walk), "no result after a restart"
    requests(walk)
    pilot.in_folder(walk.stack, f"! grep -rqF {KEY} /data")


def a_revoked_key_gives_a_clear_state(walk):
    save_key(walk, REVOKED)
    text = look_up(walk)
    assert WORDS not in text and re.search("key|administrator", text), f"unexpected page: {text}"
    assert {bearer for _, _, bearer, _ in requests(walk)} == {f"Bearer {REVOKED}"}, "the backend used the earlier key"


def the_administrator_signs_in_again(walk):
    """Auth gives one session 32 tokens for the plugin pages in five minutes. The steps before this one use almost all of them."""
    walk.admin.sign_out()
    walk.admin.use_passkey()
    walk.admin.at("/app/")


def a_deleted_key_stops_lookups(walk):
    open_package(walk)
    walk.admin.submit_and_confirm(f"{ADMIN}/keys/api_key/delete")
    walk.staff.shows(PAGE, "Key missing")
    pilot.compose(walk.stack, "exec", "-T", "legalx", "test", "!", "-e", "/run/plugin-keys/api_key")
    give_access(walk, False)
    staff_without_access_see_nothing(walk)


def the_audit_list_has_no_key_and_no_words(walk):
    events = walk.admin.page.evaluate("path => fetch(path).then(answer => answer.text())", "/app/admin/plugins/audit")
    assert PACKAGE in events, "the audit list does not have the plugin"
    assert not any(word in events for word in (KEY, REVOKED, ACT, WORDS)), "the audit list has a key or words"
    walk.secrets += [ACT, WORDS]  # The container logs must not have them.


STEPS = (rehearsal.the_first_link_makes_one_administrator, rehearsal.a_member_signs_in_with_an_email_code,
         an_administrator_approves_the_plugin, staff_without_access_see_nothing, without_a_key_there_is_no_lookup,
         a_lookup_sends_only_the_typed_words, another_tool_is_refused,
         the_key_comes_back_after_a_restart_and_is_only_in_memory, a_revoked_key_gives_a_clear_state,
         the_administrator_signs_in_again, a_deleted_key_stops_lookups, the_audit_list_has_no_key_and_no_words)

if __name__ == "__main__":
    rehearsal.main(__doc__, STEPS, OVERLAY, (("--image", "test build of the plugin image"), ("--manifest", "manifest.json of the plugin")),
                   add_legalx, activate)
