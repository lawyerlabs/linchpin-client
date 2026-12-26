#!/usr/bin/env python3
"""Rehearse synthetic plugin isolation in a disposable Compose project."""

import argparse
import hashlib
import ipaddress
import json
import os
from pathlib import Path
import socket
import stat
import subprocess
import sys
import tempfile
import threading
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

# Try the host listener from inside a container. Each address gets a TCP
# connection and a UDP datagram, first through the routing table and then bound
# to each interface. A bound socket sends on-link even when no route exists.
HOST_PROBE = """
import json, socket, sys, time
port, token, targets = json.load(sys.stdin)
links = [name for _, name in socket.if_nameindex() if name != 'lo']
attempts = [(t, link) for t in targets for link in [None, *links]]
reached, outcomes = [], {}
for start in range(0, len(attempts), 100):
    pending = []
    for target, link in attempts[start:start + 100]:
        for kind in (socket.SOCK_STREAM, socket.SOCK_DGRAM):
            sock = None
            try:
                scope = socket.if_nametoindex(link or links[0]) if links else 0
                info = socket.getaddrinfo(target, port, type=kind)[0]
                address = info[4]
                if info[0] == socket.AF_INET6 and target.startswith('fe80'):
                    address = (*address[:3], scope)
                sock = socket.socket(info[0], kind)
                sock.setblocking(False)
                if link:
                    sock.setsockopt(socket.SOL_SOCKET, socket.SO_BINDTODEVICE, link.encode())
                if kind == socket.SOCK_DGRAM:
                    sock.sendto(token.encode() + b' ' + target.encode(), address)
                    result = 'UDP sent'
                else:
                    try:
                        sock.connect(address)
                    except BlockingIOError:
                        pass
                    pending.append((sock, target, link))
                    continue
            except OSError as error:
                result = type(error).__name__ + ' ' + str(error.errno)
            if sock:
                sock.close()
            outcomes[result] = outcomes.get(result, 0) + 1
    time.sleep(2)
    for sock, target, link in pending:
        try:
            sock.getpeername()
            reached.append([target, link])
            result = 'TCP connected'
        except OSError:
            code = sock.getsockopt(socket.SOL_SOCKET, socket.SO_ERROR)
            result = 'TCP error ' + str(code) if code else 'TCP no answer'
        outcomes[result] = outcomes.get(result, 0) + 1
        sock.close()
print(json.dumps({'reached': reached, 'outcomes': outcomes}))
"""

# List each Unix socket that this container can see, and ask it for the engine.
ENGINE_PROBE = """
import json, os, socket, stat
seen, engines = [], []
for folder, folders, files in os.walk('/'):
    if folder == '/':
        folders[:] = [name for name in folders if name not in ('proc', 'sys')]
    for name in files:
        path = os.path.join(folder, name)
        try:
            if not stat.S_ISSOCK(os.lstat(path).st_mode):
                continue
            seen.append(path)
            with socket.socket(socket.AF_UNIX) as client:
                client.settimeout(2)
                client.connect(path)
                client.sendall(b'GET /_ping HTTP/1.0\\r\\n\\r\\n')
                if b'200 OK' in client.recv(256):
                    engines.append(path)
        except OSError:
            pass
print(json.dumps({'sockets': seen, 'engines': engines,
                  'environment': [k for k in os.environ if k.startswith('DOCKER_')]}))
"""


def docker(*args, check=True, input=None, timeout=180):
    return subprocess.run(
        ("docker", *args), check=check, text=True, capture_output=True, timeout=timeout, input=input
    )


class HostListener:
    """Answer TCP and record UDP on every address of this host."""

    def __init__(self):
        self.token = uuid.uuid4().hex
        self.datagrams = set()
        dual = socket.has_dualstack_ipv6()
        family = socket.AF_INET6 if dual else socket.AF_INET
        self.tcp = socket.create_server(("", 0), family=family, backlog=512, dualstack_ipv6=dual)
        self.port = self.tcp.getsockname()[1]
        self.udp = socket.socket(family, socket.SOCK_DGRAM)
        if dual:
            self.udp.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 0)
        self.udp.bind(("", self.port))
        for work in (self._answer, self._record):
            threading.Thread(target=work, daemon=True).start()

    def _answer(self):
        while True:
            try:
                client, _ = self.tcp.accept()
                with client:
                    client.sendall(self.token.encode())
            except ConnectionError:
                continue
            except OSError:
                return

    def _record(self):
        while True:
            try:
                token, _, target = self.udp.recv(256).decode("ascii", "replace").partition(" ")
            except OSError:
                return
            if token == self.token:
                self.datagrams.add(target)

    def answers(self, address, link):
        """Prove from the host that this address reaches the listener."""
        scoped = f"{address}%{link}" if address.startswith("fe80") else address
        try:
            with socket.create_connection((scoped, self.port), timeout=2) as client:
                return client.recv(64).decode() == self.token
        except OSError:
            return False

    def close(self):
        self.tcp.close()
        self.udp.close()


def host_addresses():
    links = json.loads(subprocess.run(
        ("ip", "-j", "address"), check=True, text=True, capture_output=True, timeout=10
    ).stdout)
    return {
        entry["local"]: link["ifname"]
        for link in links for entry in link["addr_info"]
        if not ipaddress.ip_address(entry["local"]).is_loopback
        and not entry.get("tentative") and not entry.get("dadfailed")
    }


def bridge_gateways():
    """Return each Docker gateway, and the first address where none is reported."""
    ids = docker("network", "ls", "--quiet", "--filter", "driver=bridge").stdout.split()
    found = set()
    for network in ids:
        shown = docker("network", "inspect", network, check=False)
        if shown.returncode:
            continue  # Another project removed its network after the listing.
        for config in json.loads(shown.stdout)[0]["IPAM"]["Config"] or []:
            first = str(next(ipaddress.ip_network(config["Subnet"]).hosts()))
            found.add((config.get("Gateway") or first).split("/")[0])
    return found


def check_host_isolation(containers, image):
    """Fail if a container reaches a listener on any address of this host."""
    listener = HostListener()
    try:
        addresses = host_addresses()
        silent = [a for a, link in addresses.items() if not listener.answers(a, link)]
        # A busy host can remove an interface after the listing.
        current = host_addresses()
        silent = [a for a in silent if a in current]
        if silent or not addresses:
            raise RuntimeError(f"the listener did not answer from the host: {silent}")
        gateways = bridge_gateways()
        names = ["host.docker.internal", "gateway.docker.internal"]
        targets = [*sorted(addresses.keys() | gateways), *names]
        print(f"host listener: {len(addresses)} host addresses answered from the host; "
              f"{len(gateways)} bridge gateways and {len(names)} names added")

        def attempt(label, *command):
            listener.datagrams.clear()
            result = json.loads(docker(
                *command, "python", "-c", HOST_PROBE, timeout=300,
                input=json.dumps([listener.port, listener.token, targets]),
            ).stdout)
            time.sleep(0.5)
            datagrams = sorted(listener.datagrams)
            print(f"{label}: TCP reached {len(result['reached'])}, UDP reached {len(datagrams)}; "
                  f"{json.dumps(result['outcomes'], sort_keys=True)}")
            return result["reached"], datagrams

        # Positive control: the same probe must reach the host from an ordinary
        # bridge. Without it, a host firewall could explain each failure.
        control = attempt(
            "control container on the default bridge",
            "run", "--rm", "--interactive", "--pull", "never", "--user", "65534:65534",
            "--cap-drop", "ALL", "--add-host", "host.docker.internal:host-gateway", image,
        )
        if not all(control):
            raise RuntimeError("the control container did not reach the host; isolation is not shown")
        for role, container in containers.items():
            reached = attempt(role, "exec", "--interactive", container)
            if any(reached):
                raise RuntimeError(f"{role} reached the host: {reached}")
    finally:
        listener.close()


def docker_endpoint():
    if os.environ.get("DOCKER_HOST"):
        return os.environ["DOCKER_HOST"]
    return docker("context", "inspect", "--format", "{{.Endpoints.docker.Host}}").stdout.strip()


def check_engine_isolation(containers, image):
    """Fail if a container sees any Unix socket or engine setting."""
    def attempt(label, *command):
        result = json.loads(docker(*command, "python", "-c", ENGINE_PROBE).stdout)
        print(f"engine access, {label}: {json.dumps(result, sort_keys=True)}")
        return result

    # Positive control: the probe must find the engine where it is mounted.
    source = docker_endpoint().removeprefix("unix://")
    control = attempt(
        "control container with the engine socket", "run", "--rm", "--pull", "never",
        "--network", "none", "--volume", f"{source}:/run/control.sock", image,
    )
    if control["engines"] != ["/run/control.sock"]:
        raise RuntimeError("the engine probe did not find the mounted engine socket")
    for role, container in containers.items():
        if any(attempt(role, "exec", container).values()):
            raise RuntimeError(f"{role} can see an engine socket or setting")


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


def read_owner_only(path, limit):
    flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
    with os.fdopen(os.open(path, flags), "rb") as source:
        meta = os.fstat(source.fileno())
        if not stat.S_ISREG(meta.st_mode) or meta.st_uid != os.getuid() or meta.st_mode & 0o077:
            raise ValueError("desired state must be an owner-only regular file")
        raw = source.read(limit + 1)
    if len(raw) > limit:
        raise ValueError("desired state is too large")
    return raw


def read_linux_state(path, approved_digest):
    """Read one bounded snapshot and verify it before giving it to Compose."""
    raw = read_owner_only(path, 32 * 1024)
    if hashlib.sha256(raw).hexdigest() != approved_digest:
        raise ValueError("desired state does not match the approved bytes")
    return raw


def run_runner(folder, project):
    """Rehearse the host runner: start the project only from approved state.

    The runner keeps no state in memory that a restart needs. It opens no
    socket; the Docker command talks to the engine through its Unix socket.
    """
    applied = reported = None
    while True:
        try:
            digest = read_owner_only(folder / "approved.sha256", 128).decode("ascii").strip()
            raw = read_linux_state(folder / "desired.json", digest)
            if raw != applied:
                docker(
                    "compose", "--file", "-", "--project-name", project, "up", "--detach",
                    "--pull", "never", "--no-build", "--remove-orphans",
                    input=raw.decode("utf-8"),
                )
                applied = raw
            status = f"started approved state {digest}"
        except (OSError, ValueError) as error:
            applied, status = None, f"refused: {error}"
        except subprocess.SubprocessError as error:
            applied, status = None, f"failed: {getattr(error, 'stderr', None) or error}"
        if status != reported:
            print("plugin runner:", status, flush=True)
            reported = status
        time.sleep(2)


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


def check_project(compose):
    """Check every isolation rule on the running project."""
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
    image = metadata[0]["Image"]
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
    check_host_isolation({r: by_role[r]["Id"] for r in ("plugin", "proxy")}, image)
    check_engine_isolation({role: c["Id"] for role, c in by_role.items()}, image)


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
            check_project(compose)
        finally:
            compose("down", "--remove-orphans", "--timeout", "3")
    print("PASS: synthetic Compose isolation, approved proxy request, rejected unapproved request, "
          "no route to the host, and no engine access")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("run without Python optimization to keep proof assertions enabled")
    if len(sys.argv) == 4 and sys.argv[1] == "--read-linux-state":
        try:
            sys.stdout.buffer.write(read_linux_state(Path(sys.argv[2]), sys.argv[3]))
        except (OSError, ValueError):
            sys.exit(2)
        sys.exit(0)
    if len(sys.argv) == 4 and sys.argv[1] == "--run-runner":
        run_runner(Path(sys.argv[2]), sys.argv[3])
    if len(sys.argv) == 3 and sys.argv[1] == "--check-project":
        check_project(lambda *args, check=True: docker(
            "compose", "--project-name", sys.argv[2], *args, check=check
        ))
        print("PASS: the running project keeps every isolation rule")
        sys.exit(0)
    if len(sys.argv) == 3 and sys.argv[1] == "--print-plan":
        print(json.dumps(plan(sys.argv[2])))
        sys.exit(0)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", help="already installed Python image, for example python:3.12-slim")
    rehearse(parser.parse_args().image)
