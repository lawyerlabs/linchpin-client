import hashlib
import http.cookiejar
import importlib.util
import io
import json
import os
import select
import socket
import sqlite3
import stat
import struct
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.request
import uuid
from pathlib import Path

os.umask(0o077)
repo = Path(__file__).resolve().parents[3]
spec = importlib.util.spec_from_file_location(
    "plan_helpers", repo / "scripts/test-plan-usage.py"
)
p = importlib.util.module_from_spec(spec)
spec.loader.exec_module(p)
binroot = Path(os.environ["LINCHPIN_TEST_BIN_DIR"])
auth = binroot / "auth-server"
share = binroot / "share-server"
cli = binroot / "share-cli"
age = Path(os.environ["LINCHPIN_SERVICE_AGE_BINARY"])
spec = importlib.util.spec_from_file_location(
    "init_role", repo / "deploy/firm/init/role.py"
)
role = importlib.util.module_from_spec(spec)
spec.loader.exec_module(role)
root = Path(
    tempfile.mkdtemp(
        prefix="linchpin-360-synthetic-",
        dir=Path(os.environ["LINCHPIN_TEST_ROOT_PARENT"]),
    )
)
source = root / "source"
source.mkdir(mode=0o700)
backup = root / "backup"
backup.mkdir(mode=0o700)
keys = root / "separate-key"
keys.mkdir(mode=0o700)
work = root / "restore"
work.mkdir(mode=0o700)
for path in (source / "init", source / "share", source / "stack", root / "mail"):
    path.mkdir(mode=0o700)
env = {k: v for k, v in os.environ.items() if not k.lower().endswith("_proxy")}
env.update(
    NO_PROXY="auth.localhost,127.0.0.1",
    SYNTHETIC_MAIL=str(root / "mail"),
    LINCHPIN_SHARE_CREDENTIALS=str(root / "client.json"),
)


def run(*args, data=None, ok=True):
    r = subprocess.run(
        [str(x) for x in args],
        input=data,
        capture_output=True,
        check=False,
        env=env,
        timeout=30,
    )
    if ok and r.returncode:
        raise RuntimeError(f"{Path(args[0]).name} failed ({r.returncode})")
    return r


def admin(*args):
    return (
        run(share, "admin", "--db", source / "share/share.sqlite", *args)
        .stdout.decode()
        .strip()
    )


def child(args):
    log = (root / (Path(args[0]).name + ".log")).open("ab")
    return subprocess.Popen(
        [str(x) for x in args],
        stdin=subprocess.DEVNULL,
        stdout=log,
        stderr=log,
        env=env,
    )


def stop(proc):
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=10)
            raise RuntimeError("service did not stop cleanly")
    if proc.returncode not in (0, -15):
        raise RuntimeError(f"service stop returned {proc.returncode}")


def login(origin, ca):
    client = urllib.request.build_opener(
        urllib.request.ProxyHandler({}),
        urllib.request.HTTPSHandler(
            context=__import__("ssl").create_default_context(cafile=ca)
        ),
        urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()),
    )
    return p.login(client, origin, root / "mail", role.EMAIL)


procs = []
try:

    def initcmd(args):
        run(auth, *args)

    role.run(source / "init", initcmd)
    tls, client_tls, ca = p.tls_contexts(source / "stack")
    ext = source / "stack/extensions"
    ext.write_text(
        "subjectAltName=DNS:auth.localhost,IP:127.0.0.1\nextendedKeyUsage=serverAuth\n"
    )
    p.run(
        "openssl",
        "x509",
        "-req",
        "-in",
        source / "stack/tls.csr",
        "-CA",
        ca,
        "-CAkey",
        source / "stack/ca.key",
        "-CAcreateserial",
        "-extfile",
        ext,
        "-out",
        source / "stack/tls.pem",
        "-days",
        "1",
    )
    authport, staffport, shareport = p.tcp_port(), p.tcp_port(), p.tcp_port()
    origin = f"https://auth.localhost:{authport}"
    public = f"http://127.0.0.1:{shareport}"
    stub = source / "stack/sendmail"
    stub.write_text(
        '#!/bin/sh\nset -eu\numask 077\nf=$(mktemp "$SYNTHETIC_MAIL/delivery.XXXXXX")\ncat > "$f"\nmv "$f" "$f.ready"\n'
    )
    stub.chmod(0o700)
    viewer = source / "stack/viewer"
    viewer.mkdir()
    (viewer / "viewer.js").write_text("// synthetic viewer\n")
    (viewer / "viewer_bg.wasm").write_bytes(b"\x00asm\x01\x00\x00\x00")
    deployment = str(uuid.uuid4())
    plan = source / "stack/plan.json"
    plan.write_text(json.dumps({"deployment_id": deployment, "keys": {}}))
    admin("plan", "provision", deployment)
    sender = admin(
        "sender",
        "add",
        "--name",
        "Synthetic Sender",
        "--email",
        "sender@example.invalid",
    )
    readfd, writefd = os.pipe()
    proc = subprocess.Popen(
        [
            str(share),
            "admin",
            "--db",
            str(source / "share/share.sqlite"),
            "enrol",
            "--sender",
            sender,
            "--secret-fd",
            str(writefd),
        ],
        pass_fds=(writefd,),
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        env=env,
    )
    procs.append(proc)
    os.close(writefd)
    try:
        deadline = time.monotonic() + 15
        encoded = bytearray()
        while b"\n" not in encoded:
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not select.select([readfd], [], [], remaining)[0]:
                raise RuntimeError("synthetic enrolment timed out")
            chunk = os.read(readfd, 256)
            if not chunk:
                break
            encoded.extend(chunk)
            if len(encoded) > 256:
                raise RuntimeError("synthetic enrolment output too large")
        code = encoded.decode().strip()
        if proc.wait(timeout=max(0.01, deadline - time.monotonic())) or not code:
            raise RuntimeError("synthetic enrolment failed")
    except BaseException:
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=10)
        raise
    finally:
        os.close(readfd)
    procs.remove(proc)
    authconfig = source / "stack/auth.json"
    config = {
        "server_address": origin,
        "rp_id": "auth.localhost",
        "allowed_origins": [origin],
        "tls": "private_firm",
        "private_tls": {
            "certificate": str(source / "stack/tls.pem"),
            "ca": str(ca),
            "key": str(source / "stack/tls.key"),
        },
        "bind_address": f"127.0.0.1:{authport}",
        "staff_bind_address": f"127.0.0.1:{staffport}",
        "data_directory": str(source / "init/auth"),
        "email_delivery": {"executable": str(stub)},
    }
    authconfig.write_text(json.dumps(config))
    authconfig.chmod(0o600)

    def start(base):
        cfg = base / "stack/auth.json"
        sharepath = base / "share"
        a = child([auth, "serve", "--config", cfg])
        procs.append(a)
        s = child(
            [
                share,
                "serve",
                "--db",
                sharepath / "share.sqlite",
                "--blobs",
                sharepath / "blobs",
                "--listen",
                f"127.0.0.1:{shareport}",
                "--public-url",
                public,
                "--viewer-dir",
                base / "stack/viewer",
                "--plan-config",
                base / "stack/plan.json",
            ]
        )
        procs.append(s)
        try:
            p.wait_for_port(authport)
            p.wait_for_port(shareport)
        except RuntimeError:
            print("private log root:", root)
            raise
        if a.poll() is not None or s.poll() is not None:
            raise RuntimeError("service exited")
        return a, s

    a, s = start(source)
    before = login(origin, ca)
    run(cli, "enrol", "--server", public, "--code", "-", data=(code + "\n").encode())
    content = b"Synthetic document for recovery drill.\n"
    document = root / "synthetic.txt"
    document.write_bytes(content)
    out = run(
        cli,
        "create",
        "--note",
        "Synthetic recovery record",
        "--file",
        document,
        "--reusable",
        "--no-password",
        "--expires",
        "1h",
        "--yes",
    ).stdout.decode()
    link = next(
        x.removeprefix("Link: ") for x in out.splitlines() if x.startswith("Link: ")
    )
    intent = root / "backup-intent.json"
    with intent.open("x") as f:
        json.dump(
            {"purpose": "synthetic backup", "prior_running": ["auth", "share"]}, f
        )
        f.flush()
        os.fsync(f.fileno())
    directory_fd = os.open(root, os.O_RDONLY | os.O_DIRECTORY)
    os.fsync(directory_fd)
    os.close(directory_fd)
    for proc in (s, a):
        stop(proc)
    procs.clear()
    # Simulate a backup failure before publication and resume the old processes.
    failure = run(
        age, "encrypt", root / "missing-recipient", data=b"synthetic", ok=False
    )
    if failure.returncode == 0 or failure.stdout or list(backup.iterdir()):
        raise RuntimeError("backup failure not cleanly reported")
    a, s = start(source)
    login(origin, ca)
    resumed = root / "resumed"
    resumed.mkdir(mode=0o700)
    run(cli, "open", "-", "--out", resumed, data=(link + "\n").encode())
    if (resumed / "synthetic.txt").read_bytes() != content:
        raise RuntimeError("services did not resume")
    for proc in (s, a):
        stop(proc)
    procs.clear()

    def auth_identity(base):
        with sqlite3.connect(f"file:{base}/init/auth/auth.db?mode=ro", uri=True) as db:
            return (
                db.execute("select id from users").fetchall(),
                db.execute("select auth_installation_id from installation").fetchall(),
            )

    original_identity = auth_identity(source)

    def source_hashes(base):
        entries = {}
        for f in base.rglob("*"):
            info = f.lstat()
            rel = str(f.relative_to(base))
            if stat.S_ISDIR(info.st_mode):
                entries[rel] = ("directory", stat.S_IMODE(info.st_mode))
            elif (
                stat.S_ISREG(info.st_mode)
                and info.st_nlink == 1
                and info.st_size <= 16 * 1024 * 1024
            ):
                entries[rel] = (
                    "file",
                    stat.S_IMODE(info.st_mode),
                    hashlib.sha256(f.read_bytes()).digest(),
                )
            else:
                raise RuntimeError("unsupported fixture source entry")
        if len(entries) > 256:
            raise RuntimeError("fixture source too large")
        return entries

    original_hashes = source_hashes(source)
    # The runner owns every writer and stops it before archiving.
    recipient = root / "recipient"
    remote_recipient = os.environ.get("LINCHPIN_CUSTODY_RECIPIENT")
    remote_socket = os.environ.get("LINCHPIN_CUSTODY_SOCKET")
    if not remote_recipient or not remote_socket:
        raise RuntimeError("separate custody recipient and socket are required")
    key = None
    recipient.write_bytes(Path(remote_recipient).read_bytes())
    tarbytes = io.BytesIO()
    with tarfile.open(fileobj=tarbytes, mode="w") as tar:
        tar.add(source, arcname="firm", recursive=True)
    encrypted = run(age, "encrypt", recipient, data=tarbytes.getvalue()).stdout
    archive = backup / "firm.age"
    with archive.open("xb") as f:
        os.chmod(archive, 0o600)
        f.write(encrypted)
        f.flush()
        os.fsync(f.fileno())
    d = os.open(backup, os.O_RDONLY | os.O_DIRECTORY)
    os.fsync(d)
    os.close(d)
    wrong = keys / "wrong"
    run(age, "keygen", wrong)

    def remote_decrypt(blob):
        deadline = time.monotonic() + 25

        def set_remaining(conn):
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise RuntimeError("custody request timed out")
            conn.settimeout(remaining)

        def read_exact(conn, size):
            data = bytearray()
            while len(data) < size:
                set_remaining(conn)
                chunk = conn.recv(min(size - len(data), 65536))
                if not chunk:
                    raise RuntimeError("custody relay closed unexpectedly")
                data.extend(chunk)
            return bytes(data)

        if len(blob) > 17 * 1024 * 1024:
            raise RuntimeError("ciphertext exceeds fixture limit")
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as conn:
            set_remaining(conn)
            conn.connect(remote_socket)
            set_remaining(conn)
            conn.sendall(struct.pack(">I", len(blob)) + blob)
            status, size = struct.unpack(">BI", read_exact(conn, 5))
            if size > 16 * 1024 * 1024:
                raise RuntimeError("custody response exceeds fixture limit")
            if status == 2 or status not in (0, 1) or (status and size):
                raise RuntimeError("custody relay unavailable")
            return status, read_exact(conn, size)

    def restore(blob, secret, target):
        if secret is None:
            status, plaintext = remote_decrypt(blob)
        else:
            result = run(age, "decrypt", secret, data=blob, ok=False)
            if result.returncode not in (0, 10):
                raise RuntimeError("local fixture decryption unavailable")
            status, plaintext = (0 if result.returncode == 0 else 1), result.stdout
        if status:
            if plaintext:
                raise RuntimeError("unauthenticated plaintext released")
            return False
        with tarfile.open(fileobj=io.BytesIO(plaintext), mode="r:") as tar:
            members = tar.getmembers()
            names = set()
            if len(members) > 256 or sum(m.size for m in members) > 16 * 1024 * 1024:
                raise RuntimeError("archive bounds exceeded")
            for member in members:
                if (
                    member.name in names
                    or not (member.isdir() or member.isfile())
                    or not (member.name == "firm" or member.name.startswith("firm/"))
                    or ".." in Path(member.name).parts
                ):
                    raise RuntimeError("unsafe member")
                names.add(member.name)
            if target.exists():
                raise RuntimeError("target already exists")
            temporary = Path(tempfile.mkdtemp(prefix=".restore-", dir=target.parent))
            staging = temporary / "candidate"
            staging.mkdir(mode=0o700)
            tar.extractall(staging, filter="data")
            os.rename(staging, target)
        return True

    existing = work / "existing"
    existing.mkdir()
    sentinel = existing / "sentinel"
    sentinel.write_bytes(b"unchanged")
    for n, (secret, blob) in enumerate(
        (
            (wrong, encrypted),
            (key, encrypted[:-1] + bytes([encrypted[-1] ^ 1])),
            (key, encrypted[:-32]),
        )
    ):
        target = existing if n == 0 else work / f"rejected-{n}"
        if (
            restore(blob, secret, target)
            or (n != 0 and target.exists())
            or sentinel.read_bytes() != b"unchanged"
        ):
            raise RuntimeError("invalid restore changed target")
    try:
        restore(encrypted, key, existing)
    except RuntimeError as error:
        if str(error) != "target already exists":
            raise
    else:
        raise RuntimeError("existing target accepted")
    if sentinel.read_bytes() != b"unchanged":
        raise RuntimeError("existing target changed")
    malicious = io.BytesIO()
    with tarfile.open(fileobj=malicious, mode="w") as t:
        member = tarfile.TarInfo("firm/../escape")
        member.size = 1
        t.addfile(member, io.BytesIO(b"x"))
    wrong_recipient = root / "wrong-recipient"
    wrong_recipient.write_bytes(run(age, "recipient", wrong).stdout)
    invalid = run(age, "encrypt", wrong_recipient, data=malicious.getvalue()).stdout
    try:
        restore(invalid, wrong, work / "malicious")
    except RuntimeError as error:
        if str(error) != "unsafe member":
            raise
    else:
        raise RuntimeError("unsafe archive accepted")
    if (work / "malicious").exists():
        raise RuntimeError("unsafe restore created target")
    if source_hashes(source) != original_hashes:
        raise RuntimeError("source changed after rejected restore")
    if os.environ.get("LINCHPIN_DRIVER_PROTOCOL") == "yes":

        def reply(value):
            print(value, flush=True)

        if input() != "PREPARE":
            raise RuntimeError("invalid preparation command")
        if not restore(archive.read_bytes(), key, work / "verified"):
            raise RuntimeError("archive verification failed")
        if source_hashes(work / "verified/firm") != original_hashes:
            raise RuntimeError("archive verification mismatch")
        retained_hash = hashlib.sha256(archive.read_bytes()).hexdigest()
        reply("READY " + retained_hash)
        candidate = None
        candidate_share = None
        candidate_log_offset = None
        recovered = None
        for command in sys.stdin:
            command = command.strip()
            if command == "APPLY" and candidate is None:
                candidate = child([auth, "serve", "--config", authconfig])
                procs.append(candidate)
                p.wait_for_port(authport)
                if candidate.poll() is not None:
                    raise RuntimeError("candidate did not start")
                candidate_log_offset = (root / "share-server.log").stat().st_size
                candidate_share = child(
                    [
                        share,
                        "serve",
                        "--db",
                        source / "share/share.sqlite",
                        "--blobs",
                        source / "share/blobs",
                        "--listen",
                        f"127.0.0.1:{shareport}",
                        "--public-url",
                        "invalid",
                        "--viewer-dir",
                        source / "stack/viewer",
                        "--plan-config",
                        plan,
                    ]
                )
                procs.append(candidate_share)
                reply("APPLIED")
            elif command == "CHECK" and candidate is not None:
                if candidate_share is None or candidate_log_offset is None:
                    raise RuntimeError("candidate Share was not started")
                exit_code = candidate_share.wait(timeout=3)
                with (root / "share-server.log").open("rb") as log:
                    log.seek(candidate_log_offset)
                    diagnostic = log.read()
                with socket.socket() as probe:
                    probe.settimeout(1)
                    share_missing = probe.connect_ex(("127.0.0.1", shareport)) != 0
                if (
                    candidate.poll() is not None
                    or exit_code <= 0
                    or b"--public-url must use https://" not in diagnostic
                    or not share_missing
                ):
                    raise RuntimeError("candidate readiness case invalid")
                reply("UNHEALTHY")
            elif command == "ROLLBACK" and candidate is not None and recovered is None:
                stop(candidate)
                procs.remove(candidate)
                procs.remove(candidate_share)
                candidate = None
                retained = archive.read_bytes()
                if hashlib.sha256(retained).hexdigest() != retained_hash:
                    raise RuntimeError("retained archive changed")
                if not restore(retained, key, work / "driver-restored"):
                    raise RuntimeError("archive restore failed")
                recovered = work / "driver-restored/firm"
                if (
                    source_hashes(recovered) != original_hashes
                    or auth_identity(recovered) != original_identity
                ):
                    raise RuntimeError("driver restore mismatch")
                cfg = recovered / "stack/auth.json"
                cfg.write_text(cfg.read_text().replace(str(source), str(recovered)))
                a2, s2 = start(recovered)
                reply("RESTORED")
            elif command == "VERIFY" and recovered is not None:
                login(origin, recovered / "stack/ca.pem")
                opened = root / "driver-opened"
                opened.mkdir(mode=0o700)
                run(cli, "open", "-", "--out", opened, data=(link + "\n").encode())
                if (opened / "synthetic.txt").read_bytes() != content:
                    raise RuntimeError("driver recovered document mismatch")
                reply("HEALTHY")
            elif command == "CLOSE":
                reply("CLOSED")
                break
            else:
                raise RuntimeError("invalid driver command")
        raise SystemExit(0)
    # A synthetic candidate with a broken private TLS configuration must not become ready.
    bad_config = root / "candidate-auth.json"
    bad = dict(config)
    bad["private_tls"] = dict(config["private_tls"], ca=str(root / "missing-ca.pem"))
    bad_config.write_text(json.dumps(bad))
    bad_config.chmod(0o600)
    candidate = subprocess.run(
        [str(auth), "serve", "--config", str(bad_config)],
        stdin=subprocess.DEVNULL,
        capture_output=True,
        check=False,
        env=env,
        timeout=10,
    )
    if (
        candidate.returncode <= 0
        or b"cannot read private TLS CA" not in candidate.stderr
        or b"listening on" in candidate.stderr + candidate.stdout
    ):
        raise RuntimeError("candidate did not fail its TLS preflight")
    if source_hashes(source) != original_hashes:
        raise RuntimeError("candidate failure changed source")
    if not restore(archive.read_bytes(), key, work / "fresh"):
        raise RuntimeError("retained archive rejected")
    restored = work / "fresh/firm"
    cfg = restored / "stack/auth.json"
    if source_hashes(restored) != original_hashes:
        raise RuntimeError("restored file inventory or bytes differ")
    if auth_identity(restored) != original_identity:
        raise RuntimeError("restored Auth identity differs")
    cfg.write_text(cfg.read_text().replace(str(source), str(restored)))
    a, s = start(restored)
    after = login(origin, restored / "stack/ca.pem")
    opened = root / "opened"
    opened.mkdir(mode=0o700)
    run(cli, "open", "-", "--out", opened, data=(link + "\n").encode())
    if (opened / "synthetic.txt").read_bytes() != content:
        raise RuntimeError("restored document mismatch")
    if source_hashes(source) != original_hashes:
        raise RuntimeError("original changed during recovery")
    print(
        "PASS: failed synthetic configuration followed by archive restore and real Auth/Share recovery"
    )
    print("Archive SHA256:", hashlib.sha256(encrypted).hexdigest())
    print("Private synthetic root:", root)
finally:
    for proc in reversed(procs):
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=10)
