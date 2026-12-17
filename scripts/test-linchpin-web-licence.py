#!/usr/bin/env python3
"""Local #305 rehearsal of annual licence delivery through linchpin-web.

Runs real Auth, Sign, Share, the licensing authority (throwaway Postgres in
Docker) and linchpin-web over loopback TLS with a private CA. All users, keys,
codes and stores are synthetic and temporary. No provider, mail or network
service outside loopback is used. The front proxy routes /app/ to linchpin-web and
everything else except /internal/ to Auth, as tailscale serve does.

With --evidence, Chromium (Playwright) captures /app/admin screenshots, each
paired with its ARIA snapshot and axe-core results, and records a keyboard pass.
This is browser automation, not a human screen-reader qualification.
"""

import argparse
import base64
import contextlib
import hashlib
import http.client
import http.cookiejar
import http.server
import importlib.util
import json
import os
from pathlib import Path
import re
import secrets
import socket
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.request
import uuid

spec = importlib.util.spec_from_file_location("plan_usage", Path(__file__).with_name("test-plan-usage.py"))
pu = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pu)
HOST = pu.HOST
KEY_ID = "lp2-rehearsal"


def check(condition, message):
    if not condition:
        raise RuntimeError(message)
    print(f"PASS: {message}")


@contextlib.contextmanager
def logged(name, logs, *command, env):
    with open(logs / f"{name}.log", "ab") as log, subprocess.Popen(command, stdout=log, stderr=log, env=env) as child:
        try:
            yield child
        finally:
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    child.kill()


@contextlib.contextmanager
def front(tls, routes, exact=None):
    """Loopback test proxy; None refuses a route or leaves TLS to an outer edge."""
    class Proxy(http.server.BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def forward(self):
            path = urllib.parse.urlsplit(self.path).path
            backend = (exact or {}).get(path, next((port for prefix, port in routes if path.startswith(prefix)), None))
            body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
            if backend is None:
                self.send_response(404)
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            headers = {k: v for k, v in self.headers.items() if k.lower() not in {"connection", "transfer-encoding"}}
            connection = http.client.HTTPConnection("127.0.0.1", backend, timeout=30)
            try:
                connection.request(self.command, self.path, body, headers)
                response = connection.getresponse()
                data = response.read()
            except OSError:
                data, response = b"backend unavailable", None
            finally:
                connection.close()
            self.send_response(response.status if response else 502)
            for key, value in (response.getheaders() if response else []):
                if key.lower() not in {"connection", "transfer-encoding", "content-length"}:
                    self.send_header(key, value)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        do_GET = do_HEAD = do_POST = do_PUT = do_DELETE = forward

    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Proxy) as server:
        if tls is not None:
            server.socket = tls.wrap_socket(server.socket, server_side=True)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            scheme = "https" if tls is not None else "http"
            yield f"{scheme}://{HOST}:{server.server_port}"
        finally:
            server.shutdown()
            thread.join()


def call(client, origin, path, form=None, origin_header=None, csrf=None, expected=200):
    """GET, or a same-origin form POST. Returns the body text."""
    headers, data = {}, None
    if form is not None:
        data = urllib.parse.urlencode(form).encode()
        headers = {"Origin": origin_header or origin, "Content-Type": "application/x-www-form-urlencoded"}
        if csrf is not None:
            headers["X-CSRF-Token"] = csrf
    try:
        response = client.open(urllib.request.Request(origin + path, data, headers), timeout=60)
    except urllib.error.HTTPError as error:
        response = error
    with response:
        body = response.read().decode()
        if response.status != expected:
            raise RuntimeError(f"{path} returned HTTP {response.status}, expected {expected}")
        return body


def plans(page):
    return re.findall(r"<strong>Plan:</strong> ([^<]+)</p>", page)


def require_free(port):
    with socket.socket() as listener:
        try:
            listener.bind(("127.0.0.1", port))
        except OSError as error:
            raise RuntimeError(f"the isolated rehearsal requires 127.0.0.1:{port} to be free") from error


def expiries(page):
    return re.findall(r"<strong>Receipt expiry:</strong> ([^<]+)</p>", page)


def main(args):
    require_free(8092)
    pg = None
    with tempfile.TemporaryDirectory(prefix="lp-305-") as temporary, contextlib.ExitStack() as stack:
        root = Path(temporary)
        logs = root / "logs"
        logs.mkdir()
        tls, client_tls, ca = pu.tls_contexts(root)
        env = {k: v for k, v in os.environ.items() if not k.lower().endswith("_proxy")}
        env.update(SSL_CERT_FILE=str(ca), NO_PROXY=f"{HOST},127.0.0.1")

        # Throwaway Postgres for the licensing authority.
        pg = subprocess.run(["docker", "run", "-d", "--rm", "-e", "POSTGRES_PASSWORD=synthetic", "-p", "127.0.0.1:0:5432",
                             "postgres:17-alpine"], capture_output=True, text=True, check=True).stdout.strip()
        stack.callback(subprocess.run, ["docker", "rm", "-f", pg], capture_output=True)
        pg_port = subprocess.run(["docker", "port", pg, "5432/tcp"], capture_output=True, text=True, check=True).stdout.split(":")[-1].strip()
        db_url = f"postgres://postgres:synthetic@127.0.0.1:{pg_port}/postgres?sslmode=disable"
        for _ in range(120):
            if subprocess.run(["docker", "exec", pg, "pg_isready", "-U", "postgres"], capture_output=True).returncode == 0:
                break
            time.sleep(0.5)
        time.sleep(1)

        licensing = str(args.licensing)
        seed = re.search(r"LINCHPIN_LICENSING_SIGNING_SEED=(\S+)", pu.run(licensing, "keygen").decode())[1]
        lp2 = pu.run(licensing, "bundle", "keygen").decode()
        lp2_seed = re.search(r"LINCHPIN_LICENSING_LP2_SEED=(\S+)", lp2)[1]
        lp2_public = re.search(r"LINCHPIN_LICENSING_LP2_PUBLIC_KEY=(\S+)", lp2)[1]
        cli_env = {**env, "LINCHPIN_LICENSING_DATABASE_URL": db_url, "LINCHPIN_LICENSING_LP2_SEED": lp2_seed,
                   "LINCHPIN_LICENSING_LP2_KEY_ID": KEY_ID}

        def bundle(*words):
            return subprocess.run([licensing, "bundle", *words], env=cli_env, capture_output=True, text=True, check=True, timeout=30).stdout

        def new_code(note):
            out = bundle("code", "create", "--note", note)
            return re.search(r"^BUNDLE_CODE_ID=(\S+)$", out, re.M)[1], re.search(r"^BUNDLE_CODE=(\S+)$", out, re.M)[1]

        def code_status(code_id):
            row = next(line for line in bundle("code", "list").splitlines() if line.startswith(code_id))
            return row.split()[1]

        ports = {name: pu.tcp_port() for name in ("auth", "share", "share_mgmt", "staff", "licensing")}
        routes = [("/internal/", None), ("/app/", ports["staff"]), ("/", ports["auth"])]
        origin = stack.enter_context(front(tls, routes))
        auth_internal = stack.enter_context(pu.proxy(tls, ports["auth"]))
        sign_origin = stack.enter_context(pu.proxy(tls, 8092))
        share_origin = stack.enter_context(pu.proxy(tls, ports["share_mgmt"]))
        share_public = stack.enter_context(pu.proxy(tls, ports["share"]))
        licence_origin = stack.enter_context(pu.proxy(tls, ports["licensing"]))
        licensing_env = {**cli_env, "LINCHPIN_LICENSING_LISTEN": f"127.0.0.1:{ports['licensing']}",
                         "LINCHPIN_LICENSING_SIGNING_SEED": seed, "LINCHPIN_BILLING_EVENT_SECRET": secrets.token_urlsafe(48)}

        def start_licensing():
            child = stack.enter_context(logged("licensing", logs, licensing, env=licensing_env))
            pu.wait_for_port(ports["licensing"])
            return child

        authority = start_licensing()

        # Auth with stub mail, and every service credential.
        mail = root / "mail"
        mail.mkdir(mode=0o700)
        env["SYNTHETIC_MAIL"] = str(mail)
        stub = root / "sendmail"
        stub.write_text('#!/bin/sh\nset -eu\numask 077\nfile=$(mktemp "$SYNTHETIC_MAIL/delivery.XXXXXX")\ncat > "$file"\nmv "$file" "$file.ready"\n')
        stub.chmod(0o700)
        auth_data = root / "auth"
        admin_email = "admin@example.invalid"
        pu.run(args.auth, "bootstrap", "--data-dir", auth_data, "--admin-email", admin_email, "--admin-name", "Synthetic Admin")
        issuer = pu.run(args.auth, "installation", "init", "--data-dir", auth_data).decode().split()[-1]
        auth_config = pu.write_json(root / "auth.json", {
            "server_address": origin, "rp_id": HOST, "allowed_origins": [origin], "tls": "reverse_proxy",
            "bind_address": f"127.0.0.1:{ports['auth']}", "data_directory": str(auth_data), "email_delivery": {"executable": str(stub)}})

        def credential(audience, installation, name):
            path = root / name
            pu.run(args.auth, "admission", "credential", "--data-dir", auth_data, "--audience", audience,
                   "--product-installation-id", installation, "--out", path)
            return path

        installations = {name: "lps_" + uuid.uuid4().hex for name in ("sign", "share")}
        management = {}
        for name in ("sign", "share"):
            audience = f"linchpin:{name}:management"
            management[name] = {"auth_origin": auth_internal, "auth_installation_id": issuer, "product_installation_id": installations[name],
                                "service_credential_file": str(credential(audience, installations[name], f"{name}.service"))}
        staff_plan = {name: credential(f"linchpin:{name}:management", installations[name], f"{name}.linchpin-web") for name in ("sign", "share")}
        staff_session = credential("linchpin:web:session", issuer, "linchpin-web.session")
        stack.enter_context(logged("auth", logs, args.auth, "serve", "--config", auth_config, "--admission", env=env))

        # Sign and Share trust only the synthetic LP2 key for one deployment.
        deployment = str(uuid.uuid4())
        (root / "sign").mkdir(mode=0o700)
        sign_env = {**env, "SIGNING_PLAN_DEPLOYMENT_ID": deployment, "SIGNING_PLAN_TRUSTED_KEYS": f"{KEY_ID}={lp2_public}",
                    "SIGNING_STATE_DIR": str(root / "sign"),
                    "SIGNING_PLAN_MANAGEMENT_CONFIG": str(pu.write_json(root / "sign-management.json", management["sign"])),
                     "SIGNING_CALLER_TOKEN": secrets.token_hex(32), "SIGNING_DOCUMENSO_BASE_URL": "http://127.0.0.1:1",
                    "SIGNING_DOCUMENSO_TOKEN": secrets.token_hex(32), "SIGNING_DOCUMENSO_TEAM_ID": "1"}
        pu.run(args.sign, "plan-provision", env=sign_env)
        stack.enter_context(logged("sign", logs, args.sign, env=sign_env))
        database = root / "share.sqlite"
        pu.run(args.share, "admin", "--db", database, "plan", "provision", deployment)
        share_args = (args.share, "serve", "--db", database, "--blobs", root / "blobs", "--listen", f"127.0.0.1:{ports['share']}",
                      "--public-url", share_public, "--viewer-dir", args.viewer,
                      "--plan-config", pu.write_json(root / "share-plan.json", {"deployment_id": deployment, "keys": {KEY_ID: lp2_public}}),
                      "--plan-management-config",
                      pu.write_json(root / "share-management.json", {**management["share"], "listen": f"127.0.0.1:{ports['share_mgmt']}"}))
        share = stack.enter_context(logged("share", logs, *share_args, env=env))

        host = origin.removeprefix("https://")
        licence_file = root / "linchpin-web" / "licence.credential"
        licence_file.parent.mkdir(mode=0o700)
        staff_config = pu.write_json(root / "linchpin-web.json", {
            "listen": f"127.0.0.1:{ports['staff']}", "auth_origin": auth_internal, "auth_installation_id": issuer,
            "audience": "linchpin:web:session", "service_credential_file": str(staff_session), "expected_hostname": host,
            "plan": {"sign_origin": sign_origin, "sign_credential_file": str(staff_plan["sign"]),
                     "share_origin": share_origin, "share_credential_file": str(staff_plan["share"]),
                     "admission": {"sign_installation_id": installations["sign"], "share_installation_id": installations["share"]}},
            "licence": {"origin": licence_origin, "deployment_id": deployment, "credential_file": str(licence_file)}})

        def start_staff():
            child = stack.enter_context(logged("linchpin-web", logs, args.linchpin_web, "--config", staff_config, env=env))
            pu.wait_for_port(ports["staff"])
            return child

        staff = start_staff()
        for port in (ports["auth"], ports["share"], ports["share_mgmt"], 8092):
            pu.wait_for_port(port)

        raw = base64.urlsafe_b64decode(licence_file.read_text().strip() + "=")
        fingerprint = hashlib.sha256(raw).hexdigest()[:16]
        check(len(raw) == 32 and (licence_file.stat().st_mode & 0o777) == 0o600, "linchpin-web created a 32-byte licence credential with mode 0600")

        def authority_post(path, body, expected):
            request = urllib.request.Request(licence_origin + path, json.dumps(body).encode(), {"Content-Type": "application/json"})
            opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), urllib.request.HTTPSHandler(context=client_tls))
            try:
                status = opener.open(request, timeout=30).status
            except urllib.error.HTTPError as error:
                status = error.code
            check(status == expected, f"authority {path} answered {expected}")

        # The setup app's enrolment step (ADR 0015 §4), with Free status.
        authority_post("/v1/firm/enrol", {"deployment": deployment, "credential": licence_file.read_text().strip()}, 204)

        def browser():
            return urllib.request.build_opener(urllib.request.ProxyHandler({}), urllib.request.HTTPSHandler(context=client_tls),
                                               urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))

        anonymous = browser()
        call(anonymous, origin, "/app/admin", expected=401)
        check(True, "/app/admin without a session is 401")
        wrong_host = http.client.HTTPConnection("127.0.0.1", ports["staff"], timeout=10)
        wrong_host.request("GET", "/app/admin", headers={"Host": "other.invalid"})
        check(wrong_host.getresponse().status == 421, "a wrong Host is 421 Misdirected Request")
        wrong_host.close()
        call(anonymous, origin, "/internal/v1/session/delegate", form={}, expected=404)
        check(True, "the front door does not mount Auth /internal/")

        admin = browser()
        pu.login(admin, origin, mail, admin_email)
        page = call(admin, origin, "/app/admin")
        check(plans(page) == ["Free", "Free"] and page.count("5 remaining of 5") == 2, "admin sees Sign and Share on Free with 5 of 5 each")
        check(f"<code>{fingerprint}</code>" in page, "admin page shows the credential fingerprint")

        # A non-admin member cannot spend a code.
        code1_id, code1 = new_code("rehearsal-first")
        auth_admin = pu.request(admin, origin, "/admin")[0]
        csrf = re.search(rb'action="/admin/users" data-csrf="([^"]+)"', auth_admin)[1].decode()
        pu.request(admin, origin, "/admin/users", {"email": "member@example.invalid", "display_name": "Synthetic Staff"}, csrf=csrf)
        member = browser()
        pu.login(member, origin, mail, "member@example.invalid")
        denied = call(member, origin, "/app/admin/licence/code", form={"code": code1}, expected=403)
        check("requires a firm administrator" in denied and code_status(code1_id) == "unused", "a non-admin is refused 403 and the code stays unused")
        call(admin, origin, "/app/admin/licence/code", form={"code": code1}, origin_header="https://evil.invalid", expected=403)
        check(code_status(code1_id) == "unused", "a cross-origin POST is refused 403 and the code stays unused")

        page = call(admin, origin, "/app/admin/licence/check", form={}, expected=422)
        check("No licence is available" in page, "Check for licence before purchase reports no licence")

        other = hashlib.sha256(secrets.token_bytes(32)).hexdigest()
        authority_post("/v1/bundle/activate", {"deployment": deployment, "code": code1, "credential_sha256": other}, 409)
        check(code_status(code1_id) == "unused", "a code sent with another credential is refused and stays unused (#332)")

        page = call(admin, origin, "/app/admin/licence/code", form={"code": code1})
        check("Licence applied to Sign and Share. Revision 1." in page and plans(page) == ["Paid", "Paid"], "first code activates Paid on Sign and Share")
        first_expiry = expiries(page)
        check(code_status(code1_id) == "used", "the first code is used")
        page = call(admin, origin, "/app/admin/licence/code", form={"code": code1})
        check("Revision 1." in page and expiries(page) == first_expiry, "an exact retry returns revision 1 and does not extend the term")
        page = call(admin, origin, "/app/admin/licence/check", form={})
        check("Revision 1." in page, "Check for licence fetches revision 1 with the server credential")
        page = call(admin, origin, "/app/admin/licence/code", form={"code": "0000-0000-0000-0000-0000"}, expected=422)
        check("licence code was refused" in page and plans(page) == ["Paid", "Paid"], "a wrong code is refused and the plans stay Paid")

        shots = {}

        def capture(name, cookies_from, path="/app/admin", width=1280, height=900, action=None):
            if not args.evidence:
                return None
            from playwright.sync_api import sync_playwright
            jar = next(h for h in cookies_from.handlers if isinstance(h, urllib.request.HTTPCookieProcessor)).cookiejar
            cookies = [{"name": c.name, "value": c.value, "url": origin, "secure": True, "httpOnly": True, "sameSite": "Strict"} for c in jar]
            with sync_playwright() as p:
                chromium = p.chromium.launch(executable_path=str(args.chromium))
                context = chromium.new_context(viewport={"width": width, "height": height}, ignore_https_errors=True, bypass_csp=True)
                context.add_cookies(cookies)
                tab = context.new_page()
                tab.goto(origin + path)
                check(tab.get_by_role("heading", name="Admin: plan and usage").count() == 1,
                      f"browser capture {name} reaches Admin")
                status = action(tab) if action else None
                args.evidence.mkdir(parents=True, exist_ok=True)
                tab.screenshot(path=str(args.evidence / f"{name}.png"), full_page=True)
                (args.evidence / f"{name}.a11y.txt").write_text(tab.locator("body").aria_snapshot() + "\n")
                tab.evaluate(args.axe.read_text())
                audit = tab.evaluate("async () => await axe.run(document, {runOnly: {type: 'tag', values: ['wcag2a','wcag2aa','wcag21aa']}})")
                (args.evidence / f"{name}.axe.json").write_text(json.dumps(audit["violations"], indent=2) + "\n")
                shots[name] = {"viewport": f"{width}x{height}", "axe_violations": len(audit["violations"])}
                chromium.close()
                return status

        capture("free-member-denied", member)
        capture("paid-wide", admin)
        # Each page load asks Auth to delegate a short-lived token. Use another
        # synthetic session so narrow evidence never depends on prior captures.
        evidence_admin = browser()
        pu.login(evidence_admin, origin, mail, admin_email)
        capture("paid-narrow", evidence_admin, width=390, height=760)

        # Licensing offline: the page reports the authority outage. Product plan
        # reads may truthfully be unavailable because they separately require Auth.
        # Browser evidence also traverses the session bridge, so isolate this
        # authority-only assertion from Auth's per-session delegation cap.
        admin = browser()
        pu.login(admin, origin, mail, admin_email)
        authority.terminate()
        authority.wait(timeout=5)
        page = call(admin, origin, "/app/admin/licence/check", form={}, expected=503)
        check("licensing service is unavailable" in page, "with the authority offline, Check reports the outage")
        authority = start_licensing()
        # Each protected request delegates a short-lived Auth token. This
        # intentionally broad rehearsal crosses Auth's per-session delegation
        # cap, so reuse a separate session established for narrow capture.
        admin = evidence_admin
        check("You are signed in." in call(admin, origin, "/app/profile"), "a fresh admin session restores access after the authority restart")

        # Partial activation: Share is down during an early renewal, then recovered by Check.
        share.terminate()
        share.wait(timeout=5)
        code2_id, code2 = new_code("rehearsal-renewal")

        def keyboard_activate(tab):
            order = []
            for _ in range(30):
                tab.keyboard.press("Tab")
                focused = tab.evaluate("() => { const e = document.activeElement; return (e.id || e.textContent.trim().slice(0, 40) || e.tagName) + ' [' + e.tagName.toLowerCase() + ']'; }")
                order.append(focused)
                if focused.startswith("licence-code"):
                    break
            outline = tab.evaluate("() => getComputedStyle(document.activeElement).outlineStyle")
            tab.keyboard.type(code2)
            with tab.expect_response(lambda r: r.url.endswith("/app/admin/licence/code")) as response:
                tab.keyboard.press("Enter")
            tab.wait_for_load_state()
            shots["keyboard"] = {"tab_order_to_code_field": order, "focus_outline": outline, "submit": "Enter in the code field"}
            return response.value.status

        if args.evidence:
            status = capture("partial-keyboard", admin, action=keyboard_activate)
            check(status == 502, "keyboard-only renewal with Share down returns 502")
            page = call(admin, origin, "/app/admin")
        else:
            try:
                page = call(admin, origin, "/app/admin/licence/code", form={"code": code2}, expected=502)
            except RuntimeError:
                raise RuntimeError("renewal with Share down did not return 502") from None
            check("applied to Sign but not to Share" in page, "renewal with Share down names the failed product")
        check(code_status(code2_id) == "used", "the renewal code is spent once even though Share missed it")
        share = stack.enter_context(logged("share", logs, *share_args, env=env))
        pu.wait_for_port(ports["share_mgmt"])
        page = call(admin, origin, "/app/admin/licence/check", form={})
        renewed = expiries(page)
        check("Revision 2." in page and plans(page) == ["Paid", "Paid"] and len(renewed) == 2 and len(set(renewed)) == 1 and renewed[0] > first_expiry[0],
              "Check for licence recovers Share to revision 2; both expiries are one year later")

        # linchpin-web restart keeps the credential.
        staff.terminate()
        staff.wait(timeout=5)
        staff = start_staff()
        page = call(admin, origin, "/app/admin/licence/check", form={})
        check(f"<code>{fingerprint}</code>" in page and "Revision 2." in page, "after a linchpin-web restart the same credential fetches revision 2")

        # Owner revokes the grant (§12): fetch refuses, installed receipts stay valid offline.
        bundle("revoke", deployment)
        page = call(admin, origin, "/app/admin/licence/check", form={}, expected=422)
        check("cannot be renewed or fetched" in page and plans(page) == ["Paid", "Paid"], "after bundle revoke, Check refuses and installed receipts stay Paid")

        # Sign-out ends access.
        # Auth is configured for the public front-door origin. The direct
        # private proxy preserves that Host/Origin contract for this form.
        signed_in = pu.request(admin, auth_internal, "/")[0]
        csrf = re.search(rb'data-csrf="([^"]+)"', signed_in)
        if csrf is None:
            raise RuntimeError("missing sign-out CSRF proof")
        call(admin, auth_internal, "/sign-out", form={}, origin_header=origin, csrf=csrf[1].decode())
        call(admin, origin, "/app/admin", expected=401)
        check(True, "after sign-out /app/admin is 401")

        for child in (staff, share, authority):
            child.terminate()
        time.sleep(1)
        secrets_seen = [code1, code2, licence_file.read_text().strip(), hashlib.sha256(raw).hexdigest(), lp2_seed, seed]
        leaked = [log.name for log in logs.iterdir() if any(s in log.read_text(errors="replace") for s in secrets_seen)]
        check(not leaked, f"no service log contains a code, the credential, its digest or a seed ({len(list(logs.iterdir()))} logs scanned)")
        if args.evidence:
            (args.evidence / "summary.json").write_text(json.dumps(shots, indent=2) + "\n")
        print("PASS: linchpin-web licence rehearsal complete.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for component in ("auth", "share", "sign", "linchpin-web", "licensing", "viewer"):
        parser.add_argument(f"--{component}", type=lambda path: Path(path).resolve(), required=True)
    parser.add_argument("--evidence", type=lambda path: Path(path).resolve(), help="write screenshots, ARIA snapshots and axe results here")
    parser.add_argument("--chromium", type=Path, help="Chromium executable (with --evidence)")
    parser.add_argument("--axe", type=Path, help="axe.min.js (with --evidence)")
    options = parser.parse_args()
    if options.evidence and not (options.chromium and options.axe):
        parser.error("--evidence requires --chromium and --axe")
    main(options)
