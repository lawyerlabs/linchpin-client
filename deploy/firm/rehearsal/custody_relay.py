"""Single synthetic fixture relay; the remote recovery identity never leaves its host.

Run only with an operator-approved, host-key-verified SSH target and private,
exclusively controlled fixture directories. This is not a production key service.
"""

import argparse
import hashlib
import hmac
import os
import re
import signal
import socket
import stat
import struct
import subprocess
import time
from pathlib import Path

parser = argparse.ArgumentParser(description=__doc__)
for name in (
    "socket",
    "fixture-parent",
    "target",
    "ssh-identity",
    "known-hosts",
    "remote-helper",
    "remote-identity",
    "remote-wrong-identity",
):
    parser.add_argument("--" + name, required=True)
args = parser.parse_args()
socket_path, fixture_parent = Path(args.socket), Path(args.fixture_parent)
for directory in (socket_path.parent, fixture_parent):
    info = directory.lstat()
    if (
        not directory.is_absolute()
        or not stat.S_ISDIR(info.st_mode)
        or info.st_uid != os.getuid()
        or stat.S_IMODE(info.st_mode) != 0o700
    ):
        raise RuntimeError("fixture directories must be absolute and owner-only")
for name in (args.ssh_identity, args.known_hosts):
    if not Path(name).is_absolute() or not Path(name).is_file():
        raise RuntimeError("trusted absolute SSH inputs required")
if not re.fullmatch(
    r"[A-Za-z0-9_][A-Za-z0-9_.-]*@[A-Za-z0-9_][A-Za-z0-9_.-]*", args.target
):
    raise RuntimeError("invalid SSH target")
for path in (args.remote_helper, args.remote_identity, args.remote_wrong_identity):
    if not re.fullmatch(r"/[A-Za-z0-9_./-]+", path) or ".." in Path(path).parts:
        raise RuntimeError("invalid remote path")
ssh_command = [
    "ssh",
    "-F",
    "/dev/null",
    "-o",
    "BatchMode=yes",
    "-o",
    "StrictHostKeyChecking=yes",
    "-o",
    "ConnectTimeout=8",
    "-o",
    "NumberOfPasswordPrompts=0",
    "-o",
    "PreferredAuthentications=publickey",
    "-o",
    "IdentitiesOnly=yes",
    "-o",
    "ForwardAgent=no",
    "-o",
    "ClearAllForwardings=yes",
    "-o",
    "UserKnownHostsFile=" + args.known_hosts,
    "-o",
    "GlobalKnownHostsFile=/dev/null",
    "-i",
    args.ssh_identity,
    args.target,
]


def decrypt(identity, encrypted, deadline):
    remaining = deadline - time.monotonic()
    if remaining <= 0:
        raise TimeoutError("custody deadline exceeded")
    return subprocess.run(
        [*ssh_command, args.remote_helper + " decrypt " + identity],
        input=encrypted,
        capture_output=True,
        timeout=remaining,
        check=False,
    )


def read_exact(conn, size):
    data = bytearray()
    while len(data) < size:
        chunk = conn.recv(min(size - len(data), 65536))
        if not chunk:
            raise EOFError
        data.extend(chunk)
    return bytes(data)


def archive_bytes():
    candidates = list(fixture_parent.glob("linchpin-360-synthetic-*/backup/firm.age"))
    if len(candidates) != 1:
        raise RuntimeError("expected one fixture archive")
    path = candidates[0]
    info = path.lstat()
    if (
        not stat.S_ISREG(info.st_mode)
        or info.st_uid != os.getuid()
        or info.st_nlink != 1
        or info.st_size > 17 * 1024 * 1024
    ):
        raise RuntimeError("invalid fixture archive")
    return path.read_bytes()


def stop_relay(_signal, _frame):
    raise KeyboardInterrupt


signal.signal(signal.SIGTERM, stop_relay)
os.umask(0o077)
owned_socket = None
try:
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as server:
        server.bind(str(socket_path))
        owned_socket = socket_path.lstat()
        os.chmod(socket_path, 0o600)
        server.listen(1)
        print("relay ready", flush=True)
        bound_hash = None
        peer_pid = None
        negative_checked = False
        while True:
            conn, _ = server.accept()
            with conn:
                conn.settimeout(40)
                try:
                    pid, uid, _ = struct.unpack(
                        "3i", conn.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12)
                    )
                    if uid != os.getuid() or (peer_pid is not None and peer_pid != pid):
                        raise RuntimeError("unexpected relay peer")
                    peer_pid = pid
                    size = struct.unpack(">I", read_exact(conn, 4))[0]
                    if size > 17 * 1024 * 1024:
                        raise RuntimeError("oversized")
                    encrypted = read_exact(conn, size)
                    archive = archive_bytes()
                    current = hashlib.sha256(archive).digest()
                    if bound_hash is None:
                        bound_hash = current
                    if not hmac.compare_digest(current, bound_hash):
                        raise RuntimeError("retained archive changed")
                    if len(archive) < 32:
                        raise RuntimeError("fixture archive too short")
                    variants = (
                        archive,
                        archive[:-1] + bytes([archive[-1] ^ 1]),
                        archive[:-32],
                    )
                    if not any(
                        hmac.compare_digest(encrypted, value) for value in variants
                    ):
                        raise RuntimeError(
                            "request is not the bound archive or a fixed negative case"
                        )
                    deadline = time.monotonic() + 20
                    if not negative_checked:
                        wrong = decrypt(args.remote_wrong_identity, archive, deadline)
                        if wrong.returncode != 10 or wrong.stdout:
                            raise RuntimeError("remote wrong-key check failed")
                        missing = decrypt(
                            args.remote_identity + "/missing", archive, deadline
                        )
                        if missing.returncode != 20 or missing.stdout:
                            raise RuntimeError("remote operational-error check failed")
                        negative_checked = True
                    result = decrypt(args.remote_identity, encrypted, deadline)
                    if result.returncode == 10 and not result.stdout:
                        conn.sendall(struct.pack(">BI", 1, 0))
                    elif result.returncode or len(result.stdout) > 16 * 1024 * 1024:
                        conn.sendall(struct.pack(">BI", 2, 0))
                        break
                    else:
                        conn.sendall(
                            struct.pack(">BI", 0, len(result.stdout)) + result.stdout
                        )
                except (
                    OSError,
                    EOFError,
                    RuntimeError,
                    ValueError,
                    subprocess.TimeoutExpired,
                ):
                    try:
                        conn.sendall(struct.pack(">BI", 2, 0))
                    except OSError:
                        pass
                    break
except KeyboardInterrupt:
    pass
finally:
    if owned_socket is not None:
        try:
            current = socket_path.lstat()
            if (current.st_dev, current.st_ino) == (
                owned_socket.st_dev,
                owned_socket.st_ino,
            ):
                socket_path.unlink()
        except FileNotFoundError:
            pass
