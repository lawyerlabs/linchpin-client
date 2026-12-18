#!/usr/bin/env python3
"""Full synthetic stack for manual Windows/Edge testing of issue #280.

Runs real Auth, Share, Sign (Go stub), and linchpin-web over loopback TLS
with a private ephemeral CA on a fixed port.  All listeners bind 127.0.0.1.
No real accounts, secrets, provider calls, or email are used.

After setup the stack holds open and prints:
  - HTTPS origin and bootstrap URLs
  - synthetic user credentials (admin, member) and how to obtain OTP codes
  - CA fingerprint for Windows trust-store import
  - observable Sign-stub dispatch count

Pass --sign-module-dir and --share-module-dir to enable browser Sign and Share.
--licensing is required: it generates the real LP2 key pair used to provision
Sign and Share plans.  A throwaway Postgres in Docker is started automatically.

Control (plain HTTP on the control port printed at startup, loopback only):
  Ctrl-C or SIGTERM -- graceful shutdown and CA/key deletion.
  GET /test/toggle-net-failure -- toggle a synthetic 503 between linchpin-web
                                   and the hosted Sign firm stub and the Share
                                   public origin.  The Share staff listener is
                                   not covered.  To cut the browser's own path,
                                   stop the SSH forward instead.

Revocation: sign in to <origin>/admin as the administrator and choose
"Disable Synthetic Staff".  The member's next protected request returns 401
and the page returns to sign-in.  Re-enable restores access after sign-in.

Gaps documented here:
  - SW update version: the running sw.js __VERSION__ is the compiled crate
    version.  To serve a "new" worker, rebuild with a patched Cargo.toml version
    bump, run a second stack on a different port, or proxy /app/sw.js to a
    local file with a different CACHE name.  No machinery for this is in scope
    here; the RUNBOOK documents the manual step.
  - Narrator / JAWS (#356): out of scope for this run; a human operator with a
    screen reader must complete that matrix row separately.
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
import signal
import socket
import ssl
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid


# ---------------------------------------------------------------------------
# Bootstrap helpers from the existing shared modules
# ---------------------------------------------------------------------------

def _load(name, filename):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(filename))
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


pu = _load("plan_usage", "test-plan-usage.py")
licence_helpers = _load("licence_helpers", "test-linchpin-web-licence.py")
firm_fixture = _load("sign_staff_browser", "test-sign-staff-browser.py")

HOST = pu.HOST           # auth.localhost
KEY_ID = "lp2-manual"


def check(cond, msg):
    if not cond:
        raise RuntimeError(msg)
    print(f"PASS: {msg}", flush=True)


# ---------------------------------------------------------------------------
# Net-fail interposing proxy
# Sits between linchpin-web and the Sign / Share backends.
# When ctrl_state.net_fail is True every request returns 503.
# ---------------------------------------------------------------------------

class ControlState:
    """Mutable flags shared between the control HTTP handler and the net-fail proxy."""
    def __init__(self):
        self.net_fail = False
        self._lock = threading.Lock()

    def toggle_net_fail(self):
        with self._lock:
            self.net_fail = not self.net_fail
            return self.net_fail


@contextlib.contextmanager
def net_fail_proxy(tls, backend_port, ctrl_state, backend_tls=None):
    """TLS proxy to backend_port that returns 503 when ctrl_state.net_fail is set.
    backend_tls: client context when the backend itself serves TLS."""
    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def forward(self):
            if ctrl_state.net_fail:
                body = b'{"error":"synthetic network failure"}'
                self.send_response(503)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
                return
            headers = {k: v for k, v in self.headers.items()
                       if k.lower() not in {"connection", "transfer-encoding"}}
            raw = self.rfile.read(int(self.headers.get("Content-Length", 0)))
            conn = (http.client.HTTPSConnection(HOST, backend_port, timeout=30, context=backend_tls)
                    if backend_tls else http.client.HTTPConnection("127.0.0.1", backend_port, timeout=30))
            try:
                conn.request(self.command, self.path, raw, headers)
                resp = conn.getresponse()
                data = resp.read()
            except OSError:
                data, resp = b"backend unavailable", None
            finally:
                conn.close()
            self.send_response(resp.status if resp else 502)
            for k, v in (resp.getheaders() if resp else []):
                if k.lower() not in {"connection", "transfer-encoding", "content-length"}:
                    self.send_header(k, v)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        do_GET = do_HEAD = do_POST = do_PUT = do_DELETE = forward

    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        server.socket = tls.wrap_socket(server.socket, server_side=True)
        t = threading.Thread(target=server.serve_forever, daemon=True)
        t.start()
        try:
            yield f"https://{pu.HOST}:{server.server_port}"
        finally:
            server.shutdown()
            t.join()


# ---------------------------------------------------------------------------
# Fixed-port front TLS proxy (licence_helpers.front() always binds port 0)
# ---------------------------------------------------------------------------

@contextlib.contextmanager
def fixed_front(tls, port, routes):
    """Like licence_helpers.front() but binds the given port."""
    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def forward(self):
            path = urllib.parse.urlsplit(self.path).path
            backend = next((p for prefix, p in routes if path.startswith(prefix)), None)
            body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
            if backend is None:
                self.send_response(404)
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            headers = {k: v for k, v in self.headers.items()
                       if k.lower() not in {"connection", "transfer-encoding"}}
            conn = http.client.HTTPConnection("127.0.0.1", backend, timeout=30)
            try:
                conn.request(self.command, self.path, body, headers)
                resp = conn.getresponse()
                data = resp.read()
            except OSError:
                data, resp = b"backend unavailable", None
            finally:
                conn.close()
            self.send_response(resp.status if resp else 502)
            for k, v in (resp.getheaders() if resp else []):
                if k.lower() not in {"connection", "transfer-encoding", "content-length"}:
                    self.send_header(k, v)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        do_GET = do_HEAD = do_POST = do_PUT = do_DELETE = forward

    with http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler) as server:
        server.socket = tls.wrap_socket(server.socket, server_side=True)
        t = threading.Thread(target=server.serve_forever, daemon=True)
        t.start()
        try:
            yield f"https://{pu.HOST}:{server.server_port}"
        finally:
            server.shutdown()
            t.join()


# ---------------------------------------------------------------------------
# Control endpoint (plain HTTP, loopback only)
# ---------------------------------------------------------------------------

@contextlib.contextmanager
def control_server(port, ctrl_state):
    """Plain HTTP control endpoint on loopback."""
    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_GET(self):
            if self.path == "/test/toggle-net-failure":
                now = ctrl_state.toggle_net_fail()
                self._ok({"net_failure_active": now})
            else:
                self.send_error(404)

        def _ok(self, body):
            data = json.dumps(body).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    with http.server.HTTPServer(("127.0.0.1", port), Handler) as server:
        t = threading.Thread(target=server.serve_forever, daemon=True)
        t.start()
        try:
            yield
        finally:
            server.shutdown()
            t.join()


# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------

def main(args):
    if args.port and not 1024 <= args.port <= 65535:
        raise SystemExit("--port must be 1024..65535")

    # Scratch directory for public CA + PDF
    public_dir = Path(args.public_dir)
    public_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    if any(public_dir.iterdir()):
        raise SystemExit(f"--public-dir {public_dir} must be empty; remove its contents first")

    with tempfile.TemporaryDirectory(prefix="lp-280-manual-") as temporary, \
            contextlib.ExitStack() as stack:
        root = Path(temporary)
        logs = root / "logs"
        logs.mkdir()

        tls, client_tls, ca = pu.tls_contexts(root)
        env = {k: v for k, v in os.environ.items() if not k.lower().endswith("_proxy")}
        env.update(SSL_CERT_FILE=str(ca), NO_PROXY=f"{HOST},127.0.0.1")

        # --- CA fingerprint for the operator ---
        pem_text = ca.read_text()
        der_bytes = ssl.PEM_cert_to_DER_cert(pem_text)
        ca_fingerprint = hashlib.sha256(der_bytes).hexdigest()

        # Public CA file (operator copies this to Windows)
        public_ca = public_dir / "synthetic-ca.pem"
        public_ca.write_bytes(ca.read_bytes())
        stack.callback(public_ca.unlink, missing_ok=True)

        # --- Postgres for licensing (optional) ---
        pg = None
        if args.licensing:
            pg = subprocess.run(
                ["docker", "run", "-d", "--rm", "-e", "POSTGRES_PASSWORD=synthetic",
                 "-p", "127.0.0.1:0:5432", "postgres:17-alpine"],
                capture_output=True, text=True, check=True).stdout.strip()
            stack.callback(subprocess.run, ["docker", "rm", "-f", pg], capture_output=True)
            pg_port = subprocess.run(
                ["docker", "port", pg, "5432/tcp"], capture_output=True, text=True, check=True
            ).stdout.split(":")[-1].strip()
            db_url = f"postgres://postgres:synthetic@127.0.0.1:{pg_port}/postgres?sslmode=disable"
            for _ in range(120):
                if subprocess.run(["docker", "exec", pg, "pg_isready", "-U", "postgres"],
                                   capture_output=True).returncode == 0:
                    break
                time.sleep(0.5)
            time.sleep(1)

            lp_bin = str(args.licensing)
            seed = re.search(
                r"LINCHPIN_LICENSING_SIGNING_SEED=(\S+)",
                pu.run(lp_bin, "keygen").decode())[1]
            lp2 = pu.run(lp_bin, "bundle", "keygen").decode()
            lp2_seed = re.search(r"LINCHPIN_LICENSING_LP2_SEED=(\S+)", lp2)[1]
            lp2_public = re.search(r"LINCHPIN_LICENSING_LP2_PUBLIC_KEY=(\S+)", lp2)[1]
        else:
            seed = lp2_seed = lp2_public = None

        # --- Ports ---
        port_names = ["auth", "share", "share_mgmt", "linchpin_web", "control"]
        if args.licensing:
            port_names.append("licensing")
        ports = {name: pu.tcp_port() for name in port_names}
        front_port = args.port or pu.tcp_port()

        # --- Control state (shared with net-fail proxies and control server) ---
        ctrl_state = ControlState()

        # --- Routing: fixed-port front TLS proxy ---
        routes = [("/internal/", None), ("/app/", ports["linchpin_web"]), ("/", ports["auth"])]
        origin = stack.enter_context(fixed_front(tls, front_port, routes))
        auth_internal = stack.enter_context(pu.proxy(tls, ports["auth"]))
        # Net-fail proxies intercept linchpin-web → Sign / Share paths
        sign_proxy = stack.enter_context(net_fail_proxy(tls, 8092, ctrl_state))
        share_public = stack.enter_context(net_fail_proxy(tls, ports["share"], ctrl_state))
        share_mgmt_proxy = stack.enter_context(pu.proxy(tls, ports["share_mgmt"]))
        # Hosted firm signing: the Sign fixture's stub (one Send per run, recipient
        # signer@example.test).  The real signing binary above serves plan/usage only.
        firm_state = firm_fixture.Stub(args.sign_scenario == "recovery")
        firm_stub = stack.enter_context(firm_fixture.stub_server(tls, firm_state))
        firm_origin = stack.enter_context(net_fail_proxy(
            tls, int(firm_stub.rsplit(":", 1)[1]), ctrl_state, backend_tls=client_tls))
        stack.callback(lambda: print(
            f"Synthetic counts: firm POST={firm_state.posts}, firm status GET={firm_state.gets}", flush=True))

        licence_origin = None
        if args.licensing:
            licence_origin = stack.enter_context(pu.proxy(tls, ports["licensing"]))
            cli_env = {**env, "LINCHPIN_LICENSING_DATABASE_URL": db_url,
                       "LINCHPIN_LICENSING_LP2_SEED": lp2_seed,
                       "LINCHPIN_LICENSING_LP2_KEY_ID": KEY_ID}
            lp_env = {**cli_env,
                      "LINCHPIN_LICENSING_LISTEN": f"127.0.0.1:{ports['licensing']}",
                      "LINCHPIN_LICENSING_SIGNING_SEED": seed,
                      "LINCHPIN_BILLING_EVENT_SECRET": secrets.token_urlsafe(48)}
            stack.enter_context(licence_helpers.logged("licensing", logs, lp_bin, env=lp_env))
            pu.wait_for_port(ports["licensing"])

        # --- Fake sendmail ---
        mail = root / "mail"
        mail.mkdir(mode=0o700)
        env["SYNTHETIC_MAIL"] = str(mail)
        stub_mail = root / "sendmail"
        stub_mail.write_text(
            '#!/bin/sh\nset -eu\numask 077\n'
            'f=$(mktemp "$SYNTHETIC_MAIL/delivery.XXXXXX")\ncat > "$f"\nmv "$f" "$f.ready"\n')
        stub_mail.chmod(0o700)

        # --- Auth ---
        auth_data = root / "auth"
        admin_email = "admin@example.invalid"
        member_email = "member@example.invalid"

        pu.run(args.auth, "bootstrap",
               "--data-dir", auth_data,
               "--admin-email", admin_email,
               "--admin-name", "Synthetic Admin")
        issuer = pu.run(args.auth, "installation", "init",
                        "--data-dir", auth_data).decode().split()[-1]

        def credential(audience, installation, name):
            path = root / name
            pu.run(args.auth, "admission", "credential",
                   "--data-dir", auth_data, "--audience", audience,
                   "--product-installation-id", installation, "--out", path)
            return path

        deployment = str(uuid.uuid4())
        installations = {n: "lps_" + uuid.uuid4().hex for n in ("sign", "share")}
        management = {}
        for n in ("sign", "share"):
            aud = f"linchpin:{n}:management"
            management[n] = {
                "auth_origin": auth_internal,
                "auth_installation_id": issuer,
                "product_installation_id": installations[n],
                "service_credential_file": str(
                    credential(aud, installations[n], f"{n}.service")),
            }

        staff_plan = {n: credential(
            f"linchpin:{n}:management", installations[n], f"{n}.linchpin-web")
            for n in ("sign", "share")}
        staff_session = credential("linchpin:web:session", issuer, "linchpin-web.session")
        share_staff_cred = credential(
            "linchpin:share:staff", installations["share"], "share.staff")

        auth_config = pu.write_json(root / "auth.json", {
            "server_address": origin,
            "rp_id": HOST,
            "allowed_origins": [origin],
            "tls": "reverse_proxy",
            "bind_address": f"127.0.0.1:{ports['auth']}",
            "data_directory": str(auth_data),
            "email_delivery": {"executable": str(stub_mail)},
        })
        stack.enter_context(
            licence_helpers.logged("auth", logs, args.auth, "serve", "--config", auth_config,
                                   "--admission", env=env))

        # --- Sign (Go stub) ---
        sign_env = {**env,
                    "SIGNING_PLAN_DEPLOYMENT_ID": deployment,
                    "SIGNING_PLAN_TRUSTED_KEYS": f"{KEY_ID}={lp2_public}" if lp2_public else "none=none",
                    "SIGNING_STATE_DIR": str(root / "sign"),
                    "SIGNING_PLAN_MANAGEMENT_CONFIG": str(
                        pu.write_json(root / "sign-management.json", management["sign"])),
                    "SIGNING_CALLER_TOKEN": secrets.token_hex(32),
                    "SIGNING_DOCUMENSO_BASE_URL": "http://127.0.0.1:1",
                    "SIGNING_DOCUMENSO_TOKEN": secrets.token_hex(32),
                    "SIGNING_DOCUMENSO_TEAM_ID": "1"}
        (root / "sign").mkdir(mode=0o700)
        pu.run(args.sign, "plan-provision", env=sign_env)
        stack.enter_context(licence_helpers.logged("sign", logs, args.sign, env=sign_env))

        # --- Share ---
        share_db = root / "share.sqlite"
        pu.run(args.share, "admin", "--db", share_db, "plan", "provision", deployment)
        # Bind the management installation so the staff listener can verify it.
        pu.run(args.share, "admin", "--db", share_db, "management", "bind",
               "--share-installation", installations["share"],
               "--auth-installation", issuer)
        share_plan_config = pu.write_json(
            root / "share-plan.json",
            {"deployment_id": deployment,
             "keys": {KEY_ID: lp2_public} if lp2_public else {}})
        share_mgmt_config = pu.write_json(
            root / "share-management.json",
            {**management["share"],
             "listen": f"127.0.0.1:{ports['share_mgmt']}"})
        # Staff listener: plain HTTP loopback (linchpin-web checks staff_origin is http://)
        share_staff_port = pu.tcp_port()
        share_staff_config = pu.write_json(root / "share-staff.json", {
            "listen": f"127.0.0.1:{share_staff_port}",
            "auth_origin": auth_internal,
            "auth_installation_id": issuer,
            "product_installation_id": installations["share"],
            "binding_firm_id": "firm",
            "staff_service_credential_file": str(share_staff_cred),
        })
        # staff_origin is the plain-HTTP loopback URL; no TLS wrapper needed.
        share_staff_origin = f"http://127.0.0.1:{share_staff_port}"
        share_args = (args.share, "serve",
                      "--db", share_db,
                      "--blobs", root / "blobs",
                      "--listen", f"127.0.0.1:{ports['share']}",
                      "--public-url", share_public,
                      "--viewer-dir", args.viewer,
                      "--plan-config", share_plan_config,
                      "--plan-management-config", share_mgmt_config,
                      "--staff-config", share_staff_config)
        stack.enter_context(
            licence_helpers.logged("share", logs, *share_args, env=env))

        # --- linchpin-web config ---
        licence_web_dir = root / "linchpin-web"
        licence_web_dir.mkdir(mode=0o700)
        licence_cred_file = licence_web_dir / "licence.credential"

        lw_config = {
            "listen": f"127.0.0.1:{ports['linchpin_web']}",
            "auth_origin": auth_internal,
            "auth_installation_id": issuer,
            "audience": "linchpin:web:session",
            "service_credential_file": str(staff_session),
            "expected_hostname": origin.removeprefix("https://"),
            "plan": {
                "sign_origin": sign_proxy,
                "sign_credential_file": str(staff_plan["sign"]),
                "share_origin": share_mgmt_proxy,
                "share_credential_file": str(staff_plan["share"]),
                "admission": {
                    "sign_installation_id": installations["sign"],
                    "share_installation_id": installations["share"],
                },
            },
        }
        if args.sign_module_dir:
            sign_cred = credential(
                "linchpin:sign:staff", installations["sign"], "sign.staff")
            sign_mail = root / "sign-sendmail"
            sign_mail.write_text(
                '#!/bin/sh\nset -eu\numask 077\n'
                'f=$(mktemp "$SYNTHETIC_MAIL/sign-msg.XXXXXX")\ncat > "$f"\nmv "$f" "$f.ready"\n')
            sign_mail.chmod(0o700)
            lw_config["sign"] = {
                "module_dir": str(args.sign_module_dir),
                "state_dir": str(root / "sign-drafts"),
                "firm_origin": firm_origin,
                "credential_file": str(sign_cred),
                "installation_id": installations["sign"],
                "mail": {"executable": str(sign_mail)},
            }
        if args.share_module_dir:
            lw_config["share"] = {
                "staff_origin": share_staff_origin,
                "credential_file": str(share_staff_cred),
                "public_origin": share_public,
                "module_dir": str(args.share_module_dir),
            }
        if licence_origin:
            lw_config["licence"] = {
                "origin": licence_origin,
                "deployment_id": deployment,
                "credential_file": str(licence_cred_file),
            }

        lw_config_file = pu.write_json(root / "linchpin-web.json", lw_config)
        stack.enter_context(
            licence_helpers.logged("linchpin-web", logs, args.linchpin_web,
                                   "--config", lw_config_file, env=env))

        # --- Wait for all services ---
        for name, port in [("auth", ports["auth"]), ("share", ports["share"]),
                            ("sign", 8092), ("linchpin_web", ports["linchpin_web"])]:
            try:
                pu.wait_for_port(port)
                print(f"PASS: {name} ready on :{port}", flush=True)
            except RuntimeError as e:
                raise RuntimeError(f"{name} did not start: {e}") from e

        # --- Create synthetic users ---
        admin_client = urllib.request.build_opener(
            urllib.request.ProxyHandler({}),
            urllib.request.HTTPSHandler(context=client_tls),
            urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
        pu.login(admin_client, origin, mail, admin_email)

        # Create member user via Auth admin
        admin_page, _ = pu.request(admin_client, origin, "/admin")
        csrf_m = re.search(rb'action="/admin/users" data-csrf="([^"]+)"', admin_page)
        if csrf_m:
            pu.request(admin_client, origin, "/admin/users",
                       {"email": member_email, "display_name": "Synthetic Staff"},
                       csrf=csrf_m[1].decode())
            print("PASS: member user created", flush=True)
        else:
            print("NOTE: could not create member user (admin/users form not found)", flush=True)


        # Activate a free plan if licensing binary was given
        if args.licensing and licence_origin:
            # Enrol this deployment
            enrol_body = json.dumps(
                {"deployment": deployment,
                 "credential": licence_cred_file.read_text().strip()}).encode()
            enrol_req = urllib.request.Request(
                licence_origin + "/v1/firm/enrol",
                enrol_body, {"Content-Type": "application/json"})
            opener = urllib.request.build_opener(
                urllib.request.ProxyHandler({}),
                urllib.request.HTTPSHandler(context=client_tls))
            try:
                opener.open(enrol_req, timeout=10)
                print("PASS: licensing deployment enrolled (Free plan)", flush=True)
            except urllib.error.HTTPError as e:
                print(f"NOTE: licensing enrol returned {e.code}", flush=True)

        # --- Control server ---
        stack.enter_context(control_server(ports["control"], ctrl_state))

        app_port = _port_from_origin(origin)
        ctrl_port = ports["control"]

        # --- Print operator information ---
        print("\n" + "=" * 70, flush=True)
        print("SYNTHETIC STACK READY – hold mode", flush=True)
        print("=" * 70, flush=True)
        print(f"  Origin:          {origin}", flush=True)
        print(f"  Sign-in URL:     {origin}/login", flush=True)
        print(f"  Admin workspace: {origin}/app/admin", flush=True)
        print(f"  Sign workspace:  {origin}/app/sign", flush=True)
        print(f"  Share workspace: {origin}/app/share", flush=True)
        print(f"  PWA manifest:    {origin}/app/manifest.webmanifest", flush=True)
        print(f"  Service worker:  {origin}/app/sw.js", flush=True)
        print(f"", flush=True)
        print(f"  Sign-in method:  OTP via fake sendmail — NO real email sent.", flush=True)
        print(f"  Admin email:     {admin_email}", flush=True)
        print(f"  Member email:    {member_email}", flush=True)
        print(f"  Fake mail dir:   {mail}", flush=True)
        print(f"  To obtain an OTP for a user, watch for a new *.ready file:", flush=True)
        print(f"    watch ls -1t {mail}/", flush=True)
        print(f"  Then read it:", flush=True)
        print(f"    grep -o '[0-9]{{8}}' {mail}/*.ready | tail -1", flush=True)
        print(f"  The browser sign-in flow: navigate to {origin}/login,", flush=True)
        print(f"  enter the email, submit; then read the OTP from the mail dir", flush=True)
        print(f"  above and enter it in the browser.  No password is used.", flush=True)
        print(f"", flush=True)
        print(f"  CA PEM:          {public_ca}", flush=True)
        print(f"  CA SHA-256:      {ca_fingerprint}", flush=True)
        print(f"  Verify this fingerprint on a trusted channel before trusting the CA.", flush=True)
        print(f"", flush=True)
        print(f"  Control port:    127.0.0.1:{ctrl_port} (plain HTTP, loopback only — not forwarded)", flush=True)
        print(f"    Toggle network failure: curl http://127.0.0.1:{ctrl_port}/test/toggle-net-failure", flush=True)
        print(f"", flush=True)
        print(f"  Logs:            {logs}", flush=True)
        if args.sign_module_dir:
            print(f"  Sign module:     {args.sign_module_dir}", flush=True)
        else:
            print(f"  Sign module:     NOT configured (/app/sign will show 'unavailable')", flush=True)
        if args.share_module_dir:
            print(f"  Share module:    {args.share_module_dir}", flush=True)
        else:
            print(f"  Share module:    NOT configured (/app/share will show 'unavailable')", flush=True)
        print(f"", flush=True)
        print(f"  SSH reverse-forward (run on THIS Linux host, keep open during test):", flush=True)
        print(f"    ssh -N -R {app_port}:127.0.0.1:{app_port} 'azuread\\romeshhettiarachchi'@192.168.18.21", flush=True)
        print(f"  Edge on Windows then reaches https://{HOST}:{app_port}/login via its own loopback.", flush=True)
        print(f"  Control port {ctrl_port} is Linux-local only; do not forward it.", flush=True)
        print("=" * 70, flush=True)
        print("Press Ctrl-C to stop the stack and clean up.", flush=True)

        # --- Hold: wait for Ctrl-C / SIGTERM ---
        done = threading.Event()

        def _stop(_sig=None, _frame=None):
            done.set()

        signal.signal(signal.SIGTERM, _stop)
        try:
            done.wait()
        except KeyboardInterrupt:
            pass

        print("\nShutting down synthetic stack...", flush=True)
    # ExitStack unwinds: processes are terminated, temp dir removed
    # Public CA is deleted by its stack.callback before the tempdir goes
    print("Synthetic stack stopped. Temp dir and public CA removed.", flush=True)


def _port_from_origin(origin):
    """Extract port from https://host:port or return 443."""
    parsed = urllib.parse.urlsplit(origin)
    return parsed.port or 443


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--auth", required=True, type=Path, metavar="BINARY",
                        help="auth-server binary")
    parser.add_argument("--sign", required=True, type=Path, metavar="BINARY",
                        help="signing (Go) binary")
    parser.add_argument("--share", required=True, type=Path, metavar="BINARY",
                        help="share-server binary")
    parser.add_argument("--viewer", required=True, type=Path, metavar="DIR",
                        help="share viewer assets directory (viewer.js + viewer_bg.wasm)")
    parser.add_argument("--linchpin-web", required=True, type=Path, metavar="BINARY",
                        help="linchpin-web binary")
    parser.add_argument("--sign-module-dir", type=Path, metavar="DIR",
                        help="sign WASM assets dir (sign.js + sign_bg.wasm)")
    parser.add_argument("--share-module-dir", type=Path, metavar="DIR",
                        help="share WASM assets dir (share.js + share_bg.wasm)")
    parser.add_argument("--licensing", required=True, type=Path, metavar="BINARY",
                        help="licensing binary (requires Docker for Postgres; always required so plan provisioning has a real key pair)")
    parser.add_argument("--sign-scenario", choices=("accepted", "recovery"), default="accepted",
                        help="firm stub: accept Send, or record it and drop the response")
    parser.add_argument("--port", type=int, metavar="PORT",
                        help="fixed HTTPS port (default: random OS port)")
    parser.add_argument("--public-dir", required=True, metavar="DIR",
                        help="empty 0700 directory to write public CA PEM into")
    args = parser.parse_args()
    main(args)
