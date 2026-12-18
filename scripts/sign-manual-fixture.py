#!/usr/bin/env python3
"""Opt-in, bounded synthetic Sign fixture for an approved manual rehearsal.

All listeners bind loopback. This is not a real login or a production service.
The public CA and synthetic picker PDF are written to an empty output directory;
private keys, synthetic credentials and state remain in a temporary directory.
"""

import argparse
import contextlib
import hashlib
import http.client
import http.server
import importlib.util
import os
from pathlib import Path
import signal
import ssl
import subprocess
import tempfile
import threading


def load():
    spec = importlib.util.spec_from_file_location("staff_browser_fixture", Path(__file__).with_name("test-sign-staff-browser.py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


@contextlib.contextmanager
def front(tls, port, staff_port, session):
    class Proxy(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def forward(self):
            if self.headers.get("Host") != f"auth.localhost:{port}":
                self.send_error(421)
                return
            if self.path == "/bootstrap" and self.command == "GET":
                self.send_response(303)
                self.send_header("Set-Cookie", f"__Host-auth-session={session}; Secure; HttpOnly; Path=/; SameSite=Strict")
                self.send_header("Location", "/app/sign")
                self.send_header("Cache-Control", "no-store")
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            if not self.path.startswith("/app/"):
                self.send_error(404)
                return
            length = int(self.headers.get("Content-Length", "0"))
            if length > 16 * 1024 * 1024:
                self.send_error(413)
                return
            body = self.rfile.read(length)
            headers = {k: v for k, v in self.headers.items() if k.lower() not in {"connection", "transfer-encoding"}}
            connection = http.client.HTTPConnection("127.0.0.1", staff_port, timeout=30)
            try:
                connection.request(self.command, self.path, body, headers)
                response = connection.getresponse()
                data = response.read()
                self.send_response(response.status)
                for key, value in response.getheaders():
                    if key.lower() not in {"connection", "transfer-encoding", "content-length"}:
                        self.send_header(key, value)
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
            finally:
                connection.close()

        do_GET = do_POST = do_PUT = do_DELETE = forward

    with http.server.ThreadingHTTPServer(("127.0.0.1", port), Proxy) as server:
        server.socket = tls.wrap_socket(server.socket, server_side=True)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield
        finally:
            server.shutdown()
            thread.join()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--linchpin-web", required=True, type=Path)
    parser.add_argument("--module-dir", required=True, type=Path)
    parser.add_argument("--work-dir", required=True, type=Path)
    parser.add_argument("--public-dir", required=True, type=Path, help="existing empty private directory for public CA and PDF")
    parser.add_argument("--port", required=True, type=int)
    parser.add_argument("--seconds", type=int, default=600)
    parser.add_argument("--scenario", choices=("accepted", "recovery"), default="recovery")
    args = parser.parse_args()
    if not 1024 <= args.port <= 65535 or not 1 <= args.seconds <= 1800:
        parser.error("port must be 1024..65535 and lifetime 1..1800 seconds")
    if not args.public_dir.is_dir() or any(args.public_dir.iterdir()) or args.public_dir.stat().st_mode & 0o077:
        parser.error("public-dir must be an existing, empty, mode-0700 directory")
    args.work_dir.mkdir(parents=True, exist_ok=True)
    fixture = load()
    pu = fixture.pu
    public_ca = args.public_dir / "synthetic-ca.pem"
    pdf = args.public_dir / "synthetic.pdf"
    with tempfile.TemporaryDirectory(prefix="sign-manual-", dir=args.work_dir) as temporary, contextlib.ExitStack() as stack:
        root = Path(temporary)
        tls, _, ca = pu.tls_contexts(root)
        # Expose no generated keys, credentials, state or message captures.
        public_ca.write_bytes(ca.read_bytes())
        stack.callback(public_ca.unlink, missing_ok=True)
        pdf.write_bytes(fixture.fixture.synthetic_pdf())
        stack.callback(pdf.unlink, missing_ok=True)
        fingerprint = hashlib.sha256(ssl.PEM_cert_to_DER_cert(public_ca.read_text())).hexdigest()
        state = fixture.Stub(args.scenario == "recovery")
        upstream = stack.enter_context(fixture.stub_server(tls, state))
        staff_port = pu.tcp_port()
        stack.enter_context(front(tls, args.port, staff_port, fixture.SESSION))
        cred = root / "auth.cred"
        cred.write_text("1" * 64)
        cred.chmod(0o600)
        mailbox = root / "mail"
        mailbox.mkdir(mode=0o700)
        mta = root / "sendmail"
        mta.write_text('#!/bin/sh\nset -eu\numask 077\nf=$(mktemp "$SYNTHETIC_MAIL/message.XXXXXX")\ncat > "$f"\nmv "$f" "$f.ready"\n')
        mta.chmod(0o700)
        config = {
            "listen": f"127.0.0.1:{staff_port}", "auth_origin": upstream, "auth_installation_id": fixture.ISSUER,
            "audience": "linchpin:web:session", "service_credential_file": str(cred),
            "expected_hostname": f"auth.localhost:{args.port}",
            "plan": {"sign_origin": upstream, "share_origin": upstream, "sign_credential_file": str(cred), "share_credential_file": str(cred),
                     "admission": {"sign_installation_id": fixture.INSTALLATION, "share_installation_id": fixture.INSTALLATION}},
            "licence": {"origin": upstream, "deployment_id": "123e4567-e89b-12d3-a456-426614174000", "credential_file": str(root / "firm.cred")},
            "sign": {"module_dir": str(args.module_dir), "state_dir": str(root / "drafts"), "firm_origin": upstream,
                     "credential_file": str(cred), "installation_id": fixture.INSTALLATION, "mail": {"executable": str(mta)}},
        }
        config_file = pu.write_json(root / "staff.json", config)
        env = {key: value for key, value in os.environ.items() if not key.lower().endswith("_proxy")}
        env.update(SSL_CERT_FILE=str(ca), NO_PROXY="auth.localhost,127.0.0.1", SYNTHETIC_MAIL=str(mailbox))
        with (root / "staff.log").open("wb") as log:
            child = stack.enter_context(subprocess.Popen([str(args.linchpin_web), "--config", str(config_file)], stdout=log, stderr=log, env=env))
            stack.callback(lambda: child.terminate() if child.poll() is None else None)
            pu.wait_for_port(staff_port)
            print(f"Synthetic fixture: https://auth.localhost:{args.port}/bootstrap", flush=True)
            print(f"Public CA: {public_ca}; SHA-256 certificate fingerprint: {fingerprint}", flush=True)
            print(f"Synthetic PDF: {pdf}; recipient: signer@example.test; scenario: {args.scenario}", flush=True)
            print(f"One synthetic Send per run; stops after {args.seconds} seconds or Ctrl-C.", flush=True)
            try:
                child.wait(timeout=args.seconds)
                raise RuntimeError(f"linchpin-web exited early with status {child.returncode}")
            except subprocess.TimeoutExpired:
                pass
            finally:
                print(f"Synthetic counts: firm POST={state.posts}, firm status GET={state.gets}, fake MTA acceptances={len(list(mailbox.glob('*.ready')))}", flush=True)


if __name__ == "__main__":
    def stop(_signum, _frame):
        raise KeyboardInterrupt

    signal.signal(signal.SIGTERM, stop)
    try:
        main()
    except KeyboardInterrupt:
        print("Synthetic fixture stopped.", flush=True)
