#!/usr/bin/env python3
"""Install a pilot download in real containers, with synthetic Tailscale devices. Then make a
backup, delete the installation and restore it.

Usage: rehearse_pilot_zip.py ZIP. It needs Docker, and removes its containers and data.
"""

import os
from pathlib import Path
import pty
import re
import select
import subprocess
import sys
import tempfile
import time
import zipfile

HOST = "test-node.example.ts.net"
SHARE_HOST = "test-node-share.example.ts.net"
ANSWERS = [("administrator's name:", "Test Admin"), ("administrator's email:", "admin@example.invalid"),
           ("[y/N]:", "")]
OVERLAY = """
services:
  edge: &device
    image: ${LINCHPIN_IMAGE}
    entrypoint: [python3, /device.py]
    volumes: [./device.py:/device.py:ro]
  share-edge: *device
"""
DEVICE = f"""
import json, os, socketserver
from http.server import BaseHTTPRequestHandler
PATH = "/run/linchpin-tailscale/tailscaled.sock"
PUBLIC = os.environ["TS_HOSTNAME"].endswith("-share")
STATUS = json.dumps({{"BackendState": "Running", "CertDomains": ["{SHARE_HOST}" if PUBLIC else "{HOST}"],
                     "Self": {{"CapMap": {{"https": None, "funnel": None}} if PUBLIC else {{}}}}}}).encode()
class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_): pass
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Length", str(len(STATUS)))
        self.end_headers()
        self.wfile.write(STATUS)
if os.path.exists(PATH): os.unlink(PATH)
server = socketserver.UnixStreamServer(PATH, Handler)
os.chmod(PATH, 0o666)
server.serve_forever()
"""
PROBE = f"""
import socket, sys, time, urllib.request
for url in ("http://127.0.0.2:8080/bootstrap", "http://127.0.0.2:7000/health"):
    for attempt in range(30):
        try:
            urllib.request.urlopen(urllib.request.Request(url, headers={{"Host": "{HOST}"}}), timeout=5)
            break
        except OSError: time.sleep(1)
    else: sys.exit(f"no answer from {{url}}")
# Tailscale passes each port of the staff device to 127.0.0.1. Only serve.json may open the stack.
for port in (7000, 8080, 8081, 8095, 8096, 8097, 8098, 8099, 8443):
    try: socket.create_connection(("127.0.0.1", port), 2)
    except OSError: continue
    sys.exit(f"port {{port}} is open on 127.0.0.1")
"""
# From the public device: recipients get their page, and nothing else in the stack answers.
SHARE_PROBE = """
import socket, sys, time, urllib.request
for attempt in range(30):
    try:
        urllib.request.urlopen("http://share-recipients:8082/assets/viewer.js", timeout=5)
        break
    except OSError: time.sleep(1)
else: sys.exit("Share does not answer the public device")
for port in (7000, 8080, 8081, 8095, 8096, 8097, 8098, 8443):
    try: socket.create_connection(("share-recipients", port), 2)
    except OSError: continue
    sys.exit(f"the public device can open port {port}")
"""


def compose(stack, *arguments):
    result = subprocess.run(["docker", "compose", *arguments], cwd=stack, capture_output=True, text=True)
    if result.returncode:
        sys.exit(f"docker compose {arguments[0]} failed:\n{result.stderr}")
    return result.stdout + (result.stderr if arguments[0] == "logs" else "")


def in_terminal(stack, command, answers):
    """Answer a command's questions in a terminal, as a person does. An answer can use the output."""
    pid, terminal = pty.fork()
    if pid == 0:
        os.chdir(stack)
        os.execvp("docker", ["docker", "compose", "run", "--rm", *command])
    output, answered, answers, end = "", 0, list(answers), time.time() + 120
    while time.time() < end:
        if select.select([terminal], [], [], 1)[0]:
            try:
                data = os.read(terminal, 4096)
            except OSError:
                break
            if not data:
                break
            output += data.decode(errors="replace")
        if answers and answers[0][0] in output[answered:]:
            answered = len(output)
            answer = answers.pop(0)[1]
            os.write(terminal, (answer(output) if callable(answer) else answer).encode() + b"\n")
    else:
        sys.exit(f"{command[0]} did not finish:\n{output}")
    if os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]) or answers:
        sys.exit(f"{command[0]} failed:\n{output}")
    return output


def recovery_key(output):
    return re.search(r"AGE-SECRET-KEY-1[A-Z0-9]+", output)[0]


# Each stored file with its owner, mode and content. The two lock files are empty and are not data.
INVENTORY = """
import hashlib, os
for folder, _, files in os.walk("/data"):
    for path in [folder] + [os.path.join(folder, file) for file in files]:
        info = os.stat(path)
        content = hashlib.sha256(open(path, "rb").read()).hexdigest() if os.path.isfile(path) else ""
        if path not in ("/data/setup-data/.install.lock", "/data/app-state/lock"): print(path, info.st_uid, info.st_gid, oct(info.st_mode), content)
"""


def inventory(stack):
    return sorted(compose(stack, "run", "--rm", "-T", "--entrypoint", "python3", "backup", "-c", INVENTORY).splitlines())


def back_up_and_restore(stack):
    compose(stack, "exec", "-T", "edge", "sh", "-c", "echo device > /var/lib/tailscale/tailscaled.state")
    running = subprocess.run(["docker", "compose", "run", "--rm", "-T", "backup"], cwd=stack, capture_output=True, text=True)
    if not running.returncode or "Linchpin is running" not in running.stderr:
        sys.exit(f"a backup of a running stack was not refused:\n{running.stdout}{running.stderr}")
    compose(stack, "stop")
    output = in_terminal(stack, ["backup"], [("(not shown):", recovery_key)])
    key = recovery_key(output)
    before = inventory(stack)
    if not any("tailscaled.state" in line for line in before) or not any("auth.db" in line for line in before):
        sys.exit("the stack has no data to compare")
    in_terminal(stack, ["backup", "check"], [("(not shown):", key)])
    # An empty installation, as on another computer.
    compose(stack, "--profile", "setup", "down", "-v")
    in_terminal(stack, ["restore"], [("(not shown):", key), ("Type yes:", "yes")])
    if changes := set(before) ^ set(inventory(stack)):
        sys.exit("the restored data is different:\n" + "\n".join(sorted(changes)))
    compose(stack, "up", "-d")


def token(text):
    match = re.search(rf"https://{re.escape(HOST)}/bootstrap#([0-9a-f]{{64}})", text)
    return match[1] if match else sys.exit("no sign-in link was printed")


def main():
    with tempfile.TemporaryDirectory(dir=Path.home()) as directory:
        with zipfile.ZipFile(sys.argv[1]) as archive:
            archive.extractall(directory)
        (stack,) = Path(directory).iterdir()
        settings = (stack / ".env").read_text()
        settings = re.sub(r"(?m)^COMPOSE_PROJECT_NAME=.*$", f"COMPOSE_PROJECT_NAME=pilot-rehearsal-{os.getpid()}", settings)
        settings = re.sub(r"(?m)^(COMPOSE_FILE=.*)$", r"\1:rehearsal.yaml", settings)
        (stack / ".env").write_text(settings)
        (stack / "rehearsal.yaml").write_text(OVERLAY)
        (stack / "device.py").write_text(DEVICE)
        try:
            # People start the stack too early. Setup must still work.
            compose(stack, "up", "-d")
            first = token(in_terminal(stack, ["init"], ANSWERS))
            compose(stack, "up", "-d")
            compose(stack, "exec", "-T", "edge", "python3", "-c", PROBE)
            compose(stack, "exec", "-T", "share-edge", "python3", "-c", SHARE_PROBE)
            # The staff device can restart alone, for example after a network fault. Compose would
            # also restart the programs, so use Docker directly.
            device = compose(stack, "ps", "-q", "edge").strip()
            subprocess.run(["docker", "restart", "-t", "1", device], check=True, capture_output=True)
            compose(stack, "exec", "-T", "edge", "python3", "-c", PROBE)
            second = token(compose(stack, "run", "--rm", "admin-link"))
            back_up_and_restore(stack)
            compose(stack, "exec", "-T", "edge", "python3", "-c", PROBE)
            compose(stack, "exec", "-T", "share-edge", "python3", "-c", SHARE_PROBE)
            logs = compose(stack, "logs")
            if first == second or first in logs or second in logs:
                sys.exit("a link was repeated or is in the container logs")
        finally:
            compose(stack, "--profile", "setup", "down", "-v")
    print("The pilot download installs, starts, prints a sign-in link, and comes back from a backup.")


if __name__ == "__main__":
    main()
