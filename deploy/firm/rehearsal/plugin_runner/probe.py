#!/usr/bin/env python3
"""Rehearse synthetic plugin isolation in a disposable Compose project."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import stat
import sys
import tempfile
import time
import uuid

SERVER = """
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import urlsplit
import http.client
import sys

class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if sys.argv[1] == 'proxy':
            host = urlsplit(self.path).path.removeprefix('/')
            if host != 'approved':
                self.send_error(403)
                return
            upstream = http.client.HTTPConnection(host, 8080, timeout=2)
            try:
                upstream.request('GET', '/')
                reply = upstream.getresponse()
                body = reply.read()
                self.send_response(reply.status)
            finally:
                upstream.close()
        else:
            self.send_response(200)
            body = sys.argv[1].encode()
        self.end_headers()
        self.wfile.write(body)

HTTPServer(('0.0.0.0', 8080), Handler).serve_forever()
"""

CONNECT = """
import socket
import sys
try:
    with socket.create_connection((sys.argv[1], 8080), timeout=1):
        pass
except OSError:
    sys.exit(42)
"""

PROBE = """
import http.client
import os
import sys
assert not os.path.exists('/var/run/docker.sock')
assert not os.path.exists('/run/docker.sock')
assert not os.environ.get('DOCKER_HOST')
conn = http.client.HTTPConnection('proxy', 8080, timeout=2)
conn.request('GET', '/approved')
reply = conn.getresponse()
assert (reply.status, reply.read()) == (200, b'approved')
conn.close()
conn = http.client.HTTPConnection('proxy', 8080, timeout=2)
conn.request('GET', '/denied')
assert conn.getresponse().status == 403
"""


def docker(*args, check=True, input=None):
    return subprocess.run(
        ("docker", *args), check=check, text=True, capture_output=True, timeout=60, input=input
    )


def docker_endpoint():
    if os.environ.get("DOCKER_HOST"):
        return os.environ["DOCKER_HOST"]
    return docker("context", "inspect", "--format", "{{.Endpoints.docker.Host}}").stdout.strip()


def plan(image):
    def service(role, networks):
        return {
            "image": image,
            "pull_policy": "never",
            "entrypoint": ["python", "-c", SERVER, role],
            "user": "65534:65534",
            "read_only": True,
            "cap_drop": ["ALL"],
            "security_opt": ["no-new-privileges:true"],
            "cpus": 0.5,
            "mem_limit": "64m",
            "pids_limit": 16,
            "networks": networks,
        }

    topology = {
        "plugin": ["plugin"],
        "peer": ["peer"],
        "auth": ["core"],
        "share": ["core"],
        "proxy": ["plugin", "egress"],
        "approved": ["egress"],
        "denied": ["egress"],
    }
    return {
        "services": {role: service(role, networks) for role, networks in topology.items()},
        "networks": {
            name: {
                "internal": True,
                "driver": "bridge",
                "driver_opts": {"com.docker.network.bridge.gateway_mode_ipv4": "isolated"},
            }
            for name in ("plugin", "peer", "core", "egress")
        },
    }


def read_linux_state(path, approved_digest):
    """Read one bounded snapshot and verify it before giving it to Compose."""
    flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
    with os.fdopen(os.open(path, flags), "rb") as source:
        meta = os.fstat(source.fileno())
        if not stat.S_ISREG(meta.st_mode) or meta.st_uid != os.getuid() or meta.st_mode & 0o077:
            raise ValueError("desired state must be an owner-only regular file")
        limit = 32 * 1024
        raw = source.read(limit + 1)
    if len(raw) > limit or hashlib.sha256(raw).hexdigest() != approved_digest:
        raise ValueError("desired state does not match the approved bytes")
    return raw


def exercise_linux_state(path, raw):
    approved = hashlib.sha256(raw).hexdigest()
    if read_linux_state(path, approved) != raw:
        raise RuntimeError("initial desired-state read differed")
    with tempfile.TemporaryDirectory(prefix="plugin-state-check-", dir=path.parent) as name:
        alias = Path(name) / "alias"
        alias.symlink_to(path)
        cases = [(alias, approved), (path, "0" * 64)]
        for candidate, digest in cases:
            result = subprocess.run(
                [sys.executable, __file__, "--read-linux-state", str(candidate), digest],
                capture_output=True, timeout=10,
            )
            if result.returncode != 2 or result.stdout:
                raise RuntimeError("runner process did not refuse unapproved state")
    restarted = subprocess.run(
        [sys.executable, __file__, "--read-linux-state", str(path), approved],
        check=True, capture_output=True, timeout=10,
    )
    if restarted.stdout != raw:
        raise RuntimeError("restarted runner did not recover the approved bytes")
    return restarted.stdout.decode("utf-8")


def rehearse(image):
    if not docker_endpoint().startswith(("unix://", "npipe://")):
        raise RuntimeError("the rehearsal requires a local Docker engine")
    project = "plugin-proof-" + uuid.uuid4().hex[:12]
    # Tag resolution is restricted to an already present local image.
    image_id = docker("image", "inspect", "--format", "{{.Id}}", image).stdout.strip()
    with tempfile.TemporaryDirectory(prefix=project) as tmp:
        desired = Path(tmp) / "desired.json"
        raw = json.dumps(plan(image_id)).encode("utf-8")
        with tempfile.NamedTemporaryFile(dir=tmp, delete=False) as staging:
            staging.write(raw)
        Path(staging.name).replace(desired)
        # POSIX state validation is proven on Linux only. On other hosts the
        # rehearsal feeds the original synthetic bytes to Compose.
        snapshot = exercise_linux_state(desired, raw) if sys.platform.startswith("linux") else raw.decode("utf-8")

        def compose(*args, check=True):
            return docker(
                "compose", "--file", "-", "--project-name", project,
                *args, check=check, input=snapshot,
            )

        compose("config", "--quiet")
        try:
            compose("up", "--detach", "--pull", "never", "--no-build")
            ids = compose("ps", "--all", "--quiet").stdout.split()
            metadata = json.loads(docker("inspect", *ids).stdout)
            assert len(metadata) == 7
            by_role = {c["Config"]["Labels"]["com.docker.compose.service"]: c for c in metadata}
            for container in metadata:
                host = container["HostConfig"]
                assert host["ReadonlyRootfs"] and not host["Privileged"]
                assert host["CapDrop"] == ["ALL"] and not host["PortBindings"]
                assert not container["Mounts"]
                assert not any(entry.startswith("DOCKER_HOST=") for entry in container["Config"]["Env"])
                assert "no-new-privileges:true" in host["SecurityOpt"]
            for _ in range(15):
                probe = compose("exec", "-T", "plugin", "python", "-c", PROBE, check=False)
                if not probe.returncode:
                    break
                time.sleep(1)
            else:
                raise RuntimeError(f"proxy did not pass the positive/negative controls: {probe.stderr}")

            # Use container addresses to test connectivity independent of DNS.
            for role in ("auth", "share", "peer", "approved", "denied"):
                target = by_role[role]["NetworkSettings"]["Networks"]
                address = next(iter(target.values()))["IPAddress"]
                assert address, role
                # Prove the endpoint answers on its own network before testing isolation.
                compose("exec", "-T", role, "python", "-c", CONNECT, address)
                refused = compose("exec", "-T", "plugin", "python", "-c", CONNECT, address, check=False)
                assert refused.returncode == 42, role
        finally:
            compose("down", "--remove-orphans", "--timeout", "3")
    print("PASS: synthetic Compose isolation, approved proxy request, and rejected unapproved request")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("run without Python optimization to keep proof assertions enabled")
    if len(sys.argv) == 4 and sys.argv[1] == "--read-linux-state":
        try:
            sys.stdout.buffer.write(read_linux_state(Path(sys.argv[2]), sys.argv[3]))
        except (OSError, ValueError):
            sys.exit(2)
        sys.exit(0)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", help="already installed Python image, for example python:3.12-slim")
    rehearse(parser.parse_args().image)
