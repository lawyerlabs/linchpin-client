#!/usr/bin/env python3
"""Synthetic Auth–Share–Admin management rehearsal; no external services."""

import argparse
import contextlib
import http.client
import http.cookiejar
import http.server
import importlib.util
import json
import os
import pathlib
import re
import sqlite3
import subprocess
import tempfile
import threading
import urllib.request
import uuid

rootrepo = pathlib.Path(__file__).resolve().parent.parent
parser = argparse.ArgumentParser(description=__doc__)
for name in ("auth", "share", "admin", "share-cli", "viewer"):
    parser.add_argument(
        "--" + name,
        required=True,
        type=lambda value: str(pathlib.Path(value).resolve()),
    )
parser.add_argument("--native-evidence", type=lambda value: str(pathlib.Path(value).resolve()))
args = parser.parse_args()
spec = importlib.util.spec_from_file_location(
    "rehearsal", rootrepo / "scripts/test-plan-usage.py"
)
p = importlib.util.module_from_spec(spec)
spec.loader.exec_module(p)
authbin = args.auth
sharebin = args.share
adminbin = args.admin
viewer = args.viewer


@contextlib.contextmanager
def withhold_one_write(tls, backend, suffix="/disable"):
    class Proxy(http.server.BaseHTTPRequestHandler):
        writes = 0

        def log_message(self, *_):
            pass

        def forward(self):
            body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
            conn = http.client.HTTPConnection("127.0.0.1", backend, timeout=10)
            try:
                conn.request(self.command, self.path, body, dict(self.headers))
                reply = conn.getresponse()
                data = reply.read()
                status = reply.status
                if (
                    self.command == "POST"
                    and self.path.endswith(suffix)
                    and status == 200
                ):
                    Proxy.writes += 1
                    status = 403
                    data = b'{"error":"result_withheld"}'
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
            finally:
                conn.close()

        do_GET = do_POST = forward

    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Proxy) as server:
        server.socket = tls.wrap_socket(server.socket, server_side=True)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"https://{p.HOST}:{server.server_port}", Proxy
        finally:
            server.shutdown()
            thread.join()


with (
    tempfile.TemporaryDirectory(prefix="lp257-", dir=os.environ.get("TMPDIR")) as temp,
    contextlib.ExitStack() as stack,
):
    r = pathlib.Path(temp)
    (r / "owned-admin-share-rehearsal").touch(mode=0o600)
    tls, client_tls, ca = p.tls_contexts(r)
    env = {k: v for k, v in os.environ.items() if not k.lower().endswith("_proxy")}
    env["SSL_CERT_FILE"] = str(ca)
    env["NO_PROXY"] = "auth.localhost,127.0.0.1"
    mail = r / "mail"
    mail.mkdir(mode=0o700)
    env["SYNTHETIC_MAIL"] = str(mail)
    stub = r / "sendmail"
    stub.write_text(
        '#!/bin/sh\nset -eu\numask 077\nfile=$(mktemp "$SYNTHETIC_MAIL/delivery.XXXXXX")\ncat > "$file"\nmv "$file" "$file.ready"\n'
    )
    stub.chmod(0o700)
    authport, publicport, managementport, publicport2, managementport2 = (
        p.tcp_port() for _ in range(5)
    )
    authorigin = stack.enter_context(p.proxy(tls, authport))
    public = stack.enter_context(p.proxy(tls, publicport))
    private = stack.enter_context(p.proxy(tls, managementport))
    public2 = stack.enter_context(p.proxy(tls, publicport2))
    private2 = stack.enter_context(p.proxy(tls, managementport2))
    data = r / "auth"
    email = "admin@example.invalid"
    p.run(
        authbin,
        "bootstrap",
        "--data-dir",
        data,
        "--admin-email",
        email,
        "--admin-name",
        "Synthetic Admin",
    )
    issuer = (
        p.run(authbin, "installation", "init", "--data-dir", data)
        .decode()
        .strip()
        .split()[-1]
    )
    product = "lps_" + uuid.uuid4().hex
    credential = r / "share.secret"
    p.run(
        authbin,
        "admission",
        "credential",
        "--data-dir",
        data,
        "--audience",
        "linchpin:share:management",
        "--product-installation-id",
        product,
        "--out",
        credential,
    )
    product2 = "lps_" + uuid.uuid4().hex
    credential2 = r / "share2.secret"
    p.run(
        authbin,
        "admission",
        "credential",
        "--data-dir",
        data,
        "--audience",
        "linchpin:share:management",
        "--product-installation-id",
        product2,
        "--out",
        credential2,
    )
    authconfig = p.write_json(
        r / "auth.json",
        {
            "server_address": authorigin,
            "rp_id": p.HOST,
            "allowed_origins": [authorigin],
            "tls": "reverse_proxy",
            "bind_address": f"127.0.0.1:{authport}",
            "data_directory": str(data),
            "email_delivery": {"executable": str(stub)},
        },
    )
    db = r / "share.sqlite"
    p.run(sharebin, "admin", "--db", db, "sender", "list", env=env)
    deployment = str(uuid.uuid4())
    plan = p.write_json(r / "plan.json", {"deployment_id": deployment, "keys": {}})
    p.run(sharebin, "admin", "--db", db, "plan", "provision", deployment, env=env)
    p.run(
        sharebin,
        "admin",
        "--db",
        db,
        "management",
        "bind",
        "--share-installation",
        product,
        "--auth-installation",
        issuer,
        env=env,
    )
    sharecfg = p.write_json(
        r / "share.json",
        {
            "listen": f"127.0.0.1:{managementport}",
            "auth_origin": authorigin,
            "auth_installation_id": issuer,
            "product_installation_id": product,
            "binding_firm_id": "firm",
            "service_credential_file": str(credential),
        },
    )
    db2 = r / "share2.sqlite"
    p.run(
        sharebin,
        "admin",
        "--db",
        db2,
        "management",
        "bind",
        "--share-installation",
        product2,
        "--auth-installation",
        issuer,
        env=env,
    )
    sharecfg2 = p.write_json(
        r / "share2.json",
        {
            "listen": f"127.0.0.1:{managementport2}",
            "auth_origin": authorigin,
            "auth_installation_id": issuer,
            "product_installation_id": product2,
            "binding_firm_id": "firm",
            "service_credential_file": str(credential2),
        },
    )
    authproc = stack.enter_context(
        p.started(authbin, "serve", "--config", authconfig, "--admission", env=env)
    )
    stack.enter_context(
        p.started(
            sharebin,
            "serve",
            "--db",
            db,
            "--blobs",
            r / "blobs",
            "--listen",
            f"127.0.0.1:{publicport}",
            "--public-url",
            public,
            "--viewer-dir",
            viewer,
            "--plan-config",
            plan,
            "--sender-management-config",
            sharecfg,
            env=env,
        )
    )
    stack.enter_context(
        p.started(
            sharebin,
            "serve",
            "--db",
            db2,
            "--blobs",
            r / "blobs2",
            "--listen",
            f"127.0.0.1:{publicport2}",
            "--public-url",
            public2,
            "--viewer-dir",
            viewer,
            "--sender-management-config",
            sharecfg2,
            env=env,
        )
    )
    p.wait_for_port(authport)
    p.wait_for_port(managementport)
    p.wait_for_port(managementport2)
    client = urllib.request.build_opener(
        urllib.request.ProxyHandler({}),
        urllib.request.HTTPSHandler(context=client_tls),
        urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()),
    )
    staff = p.login(client, authorigin, mail, email)
    p.request(
        client, public, f"/manage/v2/installations/{product}/senders", expected=404
    )
    p.request(
        client, public, f"/manage/v2/installations/{product}/verification/synthetic", {}, expected=404
    )
    adminenv = p.admin_environment(
        stack, r, env, authorigin, issuer, {"sign": private, "share": private}
    )
    p.admin_sign_in(adminbin, client, authorigin, adminenv)
    adminenv["LINCHPIN_ADMIN_SHARE_CONFIG"] = str(
        p.write_json(
            r / "admin-share.json",
            {
                "auth_origin": authorigin,
                "auth_installation_id": issuer,
                "share_management_origin": private,
                "share_installation_id": product,
            },
        )
    )
    session = json.loads(
        p.request(client, authorigin, "/native/session", token=staff["access_token"])[0]
    )
    user = session["user_id"]
    page, _ = p.request(client, authorigin, "/admin")
    csrf = re.search(rb'action="/admin/users" data-csrf="([^"]+)"', page)[1].decode()
    for mailaddr, role in [
        ("member@example.invalid", "0"),
        ("admin2@example.invalid", "1"),
    ]:
        p.request(
            client,
            authorigin,
            "/admin/users",
            {"email": mailaddr, "display_name": "Synthetic person", "is_admin": role},
            csrf=csrf,
        )
    member = urllib.request.build_opener(
        urllib.request.ProxyHandler({}),
        urllib.request.HTTPSHandler(context=client_tls),
        urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()),
    )
    member_session = p.login(member, authorigin, mail, "member@example.invalid")
    memberroot = r / "member"
    memberroot.mkdir(mode=0o700)
    memberenv = p.admin_environment(
        stack, memberroot, env, authorigin, issuer, {"sign": private, "share": private}
    )
    p.admin_sign_in(adminbin, member, authorigin, memberenv)
    memberenv["LINCHPIN_ADMIN_SHARE_CONFIG"] = str(
        p.write_json(
            memberroot / "admin-share.json",
            {
                "auth_origin": authorigin,
                "auth_installation_id": issuer,
                "share_management_origin": private,
                "share_installation_id": product,
            },
        )
    )
    denied = subprocess.run(
        [adminbin, "share-management", "list"],
        env=memberenv,
        capture_output=True,
        timeout=30,
        check=False,
    )
    assert denied.returncode and not denied.stdout and b"Denied" in denied.stderr
    denied_verification = subprocess.run(
        [adminbin, "share-management", "verify"],
        env=memberenv,
        capture_output=True,
        timeout=30,
        check=False,
    )
    assert denied_verification.returncode and not denied_verification.stdout
    member_delegation = json.loads(
        p.request(member, authorigin, "/native/delegate", {"audience": "linchpin:share:management"}, token=member_session["access_token"])[0]
    )["delegated_token"]
    p.request(
        member, private, f"/manage/v2/installations/{product}/verification/synthetic", {}, token=member_delegation, expected=403
    )
    verification = p.run(adminbin, "share-management", "verify", env=adminenv)
    assert b"test share was received and checked" in verification
    assert b"Backup and restore remain unverified" in verification
    assert b"verification.txt" not in verification and b"Linchpin Share verification." not in verification
    if args.native_evidence:
        native_env = {**adminenv, "NO_AT_BRIDGE": "0", "ACCESSKIT_UNIX_FORCE_ENABLE": "1"}
        subprocess.run(
            ["/usr/bin/python3", rootrepo / "scripts/test-admin-share-native.py", "--admin", adminbin, "--evidence", args.native_evidence, "--state", r],
            env=native_env,
            check=True,
            timeout=180,
        )
    with sqlite3.connect(db) as share_db:
        assert share_db.execute("SELECT COUNT(*) FROM publication_usage").fetchone()[0] == 0
        assert share_db.execute("SELECT COUNT(*) FROM verification_runs").fetchone()[0] == 0
        events = share_db.execute("SELECT kind, detail_json FROM events").fetchall()
        assert any(json.loads(detail).get("synthetic_verification") is True for _, detail in events)
        audit = repr(events)
        assert "verification.txt" not in audit and "Linchpin Share verification." not in audit
        assert "https://" not in audit and "Bearer " not in audit
    with withhold_one_write(tls, managementport, "/verification/synthetic") as (withheld_origin, proxy):
        withheld = dict(adminenv)
        withheld["LINCHPIN_ADMIN_SHARE_CONFIG"] = str(
            p.write_json(
                r / "withheld-verification.json",
                {
                    "auth_origin": authorigin,
                    "auth_installation_id": issuer,
                    "share_management_origin": withheld_origin,
                    "share_installation_id": product,
                },
            )
        )
        result = subprocess.run(
            [adminbin, "share-management", "verify"],
            env=withheld,
            capture_output=True,
            timeout=30,
            check=False,
        )
        assert result.returncode and not result.stdout and b"may have completed" in result.stderr and proxy.writes == 1
        with sqlite3.connect(db) as share_db:
            assert share_db.execute("SELECT COUNT(*) FROM publication_usage").fetchone()[0] == 0
            assert share_db.execute("SELECT COUNT(*) FROM verification_runs").fetchone()[0] == 0
    denied_people = subprocess.run(
        [adminbin, "share-management", "people"],
        env=memberenv,
        capture_output=True,
        timeout=30,
        check=False,
    )
    assert denied_people.returncode and not denied_people.stdout
    people = p.run(adminbin, "share-management", "people", env=adminenv)
    assert b"member@example.invalid" in people
    assert p.run(adminbin, "share-management", "list", env=adminenv) == b""
    p.run(adminbin, "share-management", "add", user, "Synthetic Sender", env=adminenv)
    output = p.run(adminbin, "share-management", "list", env=adminenv).decode()
    sender = output.split("\t")[0]
    assert "Synthetic Sender" in output and sender.startswith("snd_")
    assert p.run(adminbin, "share-management", "devices", sender, env=adminenv) == b""
    readfd, writefd = os.pipe()
    child = subprocess.Popen(
        [
            adminbin,
            "share-management",
            "issue-code",
            sender,
            "--secret-fd",
            str(writefd),
        ],
        env=adminenv,
        pass_fds=(writefd,),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    os.close(writefd)
    code = os.read(readfd, 256)
    os.close(readfd)
    stdout, stderr = child.communicate(timeout=30)
    assert (
        child.returncode == 0 and code.strip() and code.strip() not in stdout + stderr
    )
    cli = args.share_cli
    deviceenv = {**env, "LINCHPIN_SHARE_CREDENTIALS": str(r / "device.json")}
    p.run(
        cli,
        "enrol",
        "--server",
        public,
        "--code",
        "-",
        "--name",
        "Synthetic device",
        env=deviceenv,
        stdin=code,
    )
    listing = p.run(
        adminbin, "share-management", "devices", sender, env=adminenv
    ).decode()
    device = listing.split("\t")[0]
    assert (
        device.startswith("dev_")
        and "Synthetic device" in listing
        and "active" in listing
    )
    p.run(adminbin, "share-management", "revoke", device, env=adminenv)
    assert b"revoked" in p.run(
        adminbin, "share-management", "devices", sender, env=adminenv
    )
    secondenv = dict(adminenv)
    secondenv["LINCHPIN_ADMIN_SHARE_CONFIG"] = str(
        p.write_json(
            r / "second.json",
            {
                "auth_origin": authorigin,
                "auth_installation_id": issuer,
                "share_management_origin": private2,
                "share_installation_id": product2,
            },
        )
    )
    p.run(
        adminbin,
        "share-management",
        "add",
        user,
        "Second Synthetic Sender",
        env=secondenv,
    )
    sender2 = (
        p.run(adminbin, "share-management", "list", env=secondenv)
        .decode()
        .split("\t")[0]
    )
    wrong_route = dict(adminenv)
    wrong_route["LINCHPIN_ADMIN_SHARE_CONFIG"] = str(
        p.write_json(
            r / "misroute.json",
            {
                "auth_origin": authorigin,
                "auth_installation_id": issuer,
                "share_management_origin": private2,
                "share_installation_id": product,
            },
        )
    )
    result = subprocess.run(
        [adminbin, "share-management", "disable", sender2],
        env=wrong_route,
        capture_output=True,
        timeout=30,
        check=False,
    )
    assert result.returncode and b"disabled" not in p.run(
        adminbin, "share-management", "list", env=secondenv
    )
    wrong_product = dict(adminenv)
    wrong_product["LINCHPIN_ADMIN_SHARE_CONFIG"] = str(
        p.write_json(
            r / "wrong-product.json",
            {
                "auth_origin": authorigin,
                "auth_installation_id": issuer,
                "share_management_origin": private,
                "share_installation_id": "lps_" + "0" * 32,
            },
        )
    )
    wrong_write = subprocess.run(
        [adminbin, "share-management", "disable", sender],
        env=wrong_product,
        capture_output=True,
        timeout=30,
        check=False,
    )
    assert wrong_write.returncode and b"disabled" not in p.run(
        adminbin, "share-management", "list", env=adminenv
    )
    wrong_check = subprocess.run(
        [adminbin, "share-management", "verify"],
        env=wrong_product,
        capture_output=True,
        timeout=30,
        check=False,
    )
    assert wrong_check.returncode and not wrong_check.stdout
    wrong = dict(adminenv)
    wrong["LINCHPIN_ADMIN_SHARE_CONFIG"] = str(
        p.write_json(
            r / "wrong.json",
            {
                "auth_origin": authorigin,
                "auth_installation_id": "lpa_" + "0" * 32,
                "share_management_origin": private,
                "share_installation_id": product,
            },
        )
    )
    denied = subprocess.run(
        [adminbin, "share-management", "list"],
        env=wrong,
        capture_output=True,
        timeout=30,
        check=False,
    )
    assert denied.returncode and not denied.stdout
    authproc.terminate()
    authproc.wait(timeout=5)
    offline = subprocess.run(
        [adminbin, "share-management", "list"],
        env=adminenv,
        capture_output=True,
        timeout=30,
        check=False,
    )
    assert offline.returncode and not offline.stdout
    offline_check = subprocess.run(
        [adminbin, "share-management", "verify"],
        env=adminenv,
        capture_output=True,
        timeout=30,
        check=False,
    )
    assert offline_check.returncode and not offline_check.stdout
    authproc = stack.enter_context(
        p.started(authbin, "serve", "--config", authconfig, "--admission", env=env)
    )
    p.wait_for_port(authport)
    assert b"Synthetic Sender" in p.run(
        adminbin, "share-management", "list", env=adminenv
    )
    with withhold_one_write(tls, managementport) as (withheld_origin, proxy):
        withheld = dict(adminenv)
        withheld["LINCHPIN_ADMIN_SHARE_CONFIG"] = str(
            p.write_json(
                r / "withheld.json",
                {
                    "auth_origin": authorigin,
                    "auth_installation_id": issuer,
                    "share_management_origin": withheld_origin,
                    "share_installation_id": product,
                },
            )
        )
        result = subprocess.run(
            [adminbin, "share-management", "disable", sender],
            env=withheld,
            capture_output=True,
            timeout=30,
            check=False,
        )
        assert (
            result.returncode
            and b"may have completed" in result.stderr
            and proxy.writes == 1
        )
    assert b"disabled" in p.run(adminbin, "share-management", "list", env=adminenv)
    second = urllib.request.build_opener(
        urllib.request.ProxyHandler({}),
        urllib.request.HTTPSHandler(context=client_tls),
        urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()),
    )
    p.login(second, authorigin, mail, "admin2@example.invalid")
    page, _ = p.request(second, authorigin, "/admin")
    csrf = re.search(rb'action="/admin/users" data-csrf="([^"]+)"', page)[1].decode()
    p.request(second, authorigin, "/admin/users/disable", {"user": user}, csrf=csrf)
    revoked = subprocess.run(
        [adminbin, "share-management", "list"],
        env=adminenv,
        capture_output=True,
        timeout=30,
        check=False,
    )
    assert revoked.returncode and not revoked.stdout
    revoked_check = subprocess.run(
        [adminbin, "share-management", "verify"],
        env=adminenv,
        capture_output=True,
        timeout=30,
        check=False,
    )
    assert revoked_check.returncode and not revoked_check.stdout
    print(
        "PASS: Synthetic Auth, Share and Admin sender management and recipient verification, allowance exemption, direct API denial, wrong installation, offline recovery, withheld results, and Auth account revocation."
    )
