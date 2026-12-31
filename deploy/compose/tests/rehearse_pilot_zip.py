#!/usr/bin/env python3
"""Install a pilot download in real containers, with synthetic Tailscale devices. Then make a
backup, delete the installation and restore it. Last, move the data of an earlier stack.

Usage: rehearse_pilot_zip.py ZIP. It needs Docker, and removes its containers and data.
"""

import ipaddress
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
ANSWERS = [("new installation?", "y"), ("administrator's name:", "Test Admin"), ("administrator's email:", "admin@example.invalid"),
           ("[y/N]:", "")]
OVERLAY = """
services:
  edge: &device
    image: ${LINCHPIN_IMAGE}
    user: "0:0"  # As the Tailscale image.
    init: true
    command: [python3, /device.py]
    volumes: [./device.py:/device.py:ro]
  share-edge: *device
  # The proxy finds this server in place of CanLII, so no test can call CanLII.
  synthetic-canlii:
    image: ${LINCHPIN_IMAGE}
    user: "0:0"
    init: true
    entrypoint: [python3, /canlii.py]
    volumes: [./canlii.py:/canlii.py:ro]
    networks:
      canlii-egress: {aliases: [api.canlii.org]}
"""
CANLII = """
import socket, ssl, subprocess
subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", "/CN=synthetic",
                "-keyout", "/tmp/key.pem", "-out", "/tmp/cert.pem"], check=True, capture_output=True)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain("/tmp/cert.pem", "/tmp/key.pem")
server = socket.create_server(("", 443))
while True:
    connection, _ = server.accept()
    try:
        connection.settimeout(5)
        with context.wrap_socket(connection, server_side=True) as tls: tls.sendall(b"synthetic")
    except OSError: pass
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
for url in ("http://127.0.0.2:8080/bootstrap", "http://127.0.0.2:7000/health", "http://127.0.0.2:8784/"):
    for attempt in range(30):
        try:
            urllib.request.urlopen(urllib.request.Request(url, headers={{"Host": "{HOST}"}}), timeout=5)
            break
        except urllib.error.HTTPError: break  # The plugin services answer each unknown page so.
        except OSError: time.sleep(1)
    else: sys.exit(f"no answer from {{url}}")
# Tailscale passes each port of the staff device to 127.0.0.1. Only serve.json may open the stack.
for port in (7000, 8080, 8081, 8095, 8096, 8097, 8098, 8099, 8443, 8784, 8785):
    try: socket.create_connection(("127.0.0.1", port), 2)
    except OSError: continue
    sys.exit(f"port {{port}} is open on 127.0.0.1")
"""
# The app reads its settings once. It has this file only if Share was in them.
APP_SHARE_PROBE = f"""
import urllib.request
urllib.request.urlopen(urllib.request.Request("http://127.0.0.2:7000/app/share/boot.js", headers={{"Host": "{HOST}"}}), timeout=5)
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
for port in (7000, 8080, 8081, 8095, 8096, 8097, 8098, 8443, 8784, 8785):
    try: socket.create_connection(("share-recipients", port), 2)
    except OSError: continue
    sys.exit(f"the public device can open port {port}")
"""

# On the network of the plugin service: the backend answers only over HTTPS and with its token. It has no CanLII key yet.
CANLII_IN_PROBE = """
import json, socket, ssl, sys, time, urllib.request
context = ssl.create_default_context(cafile="/config/ca.pem")
# Python 3.13 and later also refuse a CA without a key usage field. The programs of the stack do not.
context.verify_flags &= ~ssl.VERIFY_X509_STRICT
token = open("/config/canlii/token").read()
def call(path, bearer, body=None):
    headers = {"Authorization": "Bearer " + bearer, "Content-Type": "application/json"}
    request = urllib.request.Request("https://canlii-proxy:8443" + path, data=body, headers=headers)
    try:
        with urllib.request.urlopen(request, timeout=5, context=context) as reply: return reply.status, reply.read()
    except urllib.error.HTTPError as reply: return reply.code, reply.read()
for attempt in range(30):
    try:
        found = call("/healthz", token)[0]
        if found == 204: break
    except OSError as error: found = error
    time.sleep(1)
else: sys.exit(f"the CanLII backend does not answer: {found}")
if call("/healthz", "wrong")[0] != 401: sys.exit("the CanLII backend accepts another token")
try: socket.create_connection((socket.gethostbyname("canlii-proxy").rsplit(".", 1)[0] + ".12", 18444), 2)
except OSError: pass
else: sys.exit("the other programs can open the backend without the proxy")
if call("/other", token)[0] != 404: sys.exit("the proxy passes another path")
body = json.dumps({"version": 2, "operation": "canlii.research_statute", "inputs": {"database_id": "ons", "statute_id": "fixture"}}).encode()
if b"setup_required" not in (answer := call("/v2/action", token, body))[1]: sys.exit(f"unexpected answer: {answer}")
"""
# On the network of the backend: only the CanLII name leads out, and no program of the stack answers.
CANLII_OUT_PROBE = """
import socket, ssl, sys
context = ssl.create_default_context()
context.check_hostname, context.verify_mode = False, ssl.CERT_NONE
def reply(name):
    try:
        with socket.create_connection(("api.canlii.org", 443), 10) as connection:
            with context.wrap_socket(connection, server_hostname=name) as tls: return tls.recv(20)
    except OSError: return None
if reply("api.canlii.org") != b"synthetic": sys.exit("the backend cannot reach the CanLII name")
if reply("example.com") is not None: sys.exit("the proxy passes another name")
if any(line.split()[1] == "00000000" for line in open("/proc/net/route").readlines()[1:]): sys.exit("the backend has a route to other networks")
own = socket.gethostbyname("canlii").rsplit(".", 1)[0]
for port in (7000, 8080, 8081, 8082, 8095, 8096, 8097, 8098, 8099, 8443, 8784, 8785):
    for host in (f"{own}.18", f"{own}.2"):
        try: socket.create_connection((host, port), 1)
        except OSError: continue
        sys.exit(f"the backend can open {host}:{port}")
"""

# LegalX is optional. Its image is private, so this program takes its place. The proxy, the networks and the settings are real.
LEGALX_OVERLAY = """
services:
  legalx:
    entrypoint: [python3, /legalx.py]
    volumes: [./legalx.py:/legalx.py:ro]
  synthetic-legalx:
    image: ${LINCHPIN_IMAGE}
    user: "0:0"
    init: true
    entrypoint: [python3, /canlii.py]
    volumes: [./canlii.py:/canlii.py:ro]
    networks:
      legalx-egress: {aliases: [mcp.legalx.ca]}
"""
LEGALX = """
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
class Backend(BaseHTTPRequestHandler):
    def log_message(self, *_): pass
    def answer(self):
        self.rfile.read(int(self.headers.get("content-length") or 0))
        known = self.headers.get("authorization") == "Bearer " + open("/run/plugin-token/token").read()
        body = b"setup_required" if self.command == "POST" else b""
        self.send_response(401 if not known else 503 if body else 204)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    do_GET = do_POST = answer
ThreadingHTTPServer(("0.0.0.0", 18445), Backend).serve_forever()
"""


def for_legalx(probe):
    """The same probe for the other backend: only the names, the addresses and the port are different."""
    for name, value in (("api.canlii.org", "mcp.legalx.ca"), ("CanLII", "LegalX"), ("canlii", "legalx"), ("18444", "18445"),
                        ('".12"', '".28"'), ('{own}.18', '{own}.34')):
        probe = probe.replace(name, value)
    return probe


def probe_canlii(stack):
    probe_backend(stack, "canlii", CANLII_IN_PROBE, CANLII_OUT_PROBE)


def probe_backend(stack, name, inward, outward):
    image = re.search(r"(?m)^LINCHPIN_IMAGE=(.*)$", (stack / ".env").read_text())[1]
    for service, program in (("net", inward), (name, outward)):
        run_beside(stack, service, image, program)


def run_beside(stack, service, image, program):
    """Run a Python program on the network of a service, with the settings of the plugin service."""
    container = compose(stack, "ps", "-q", service).strip()
    subprocess.run(["docker", "run", "--rm", "--network", f"container:{container}", "--user", "0:0", "--entrypoint", "python3",
                    "-v", f"{stack / 'data/plugins-config'}:/config:ro", image, "-c", program], check=True)


def forget_other_stacks():
    """A variable of the caller replaces a value in .env, and could select another stack."""
    for name in list(os.environ):
        if name.startswith(("COMPOSE_", "LINCHPIN_", "RUN_", "TS_", "SHARE_NETWORK", "AUTH_HOST_PORT", "APP_HOST_PORT", "MAIL_HOST_PORT")):
            del os.environ[name]


def compose(stack, *arguments):
    result = subprocess.run(["docker", "compose", *arguments], cwd=stack, capture_output=True, text=True)
    if result.returncode:
        state = subprocess.run("docker compose ps --all; docker compose logs --tail 5", shell=True, cwd=stack, capture_output=True, text=True)
        sys.exit(f"docker compose {arguments[0]} failed:\n{result.stderr}\n{state.stdout}")
    return result.stdout + (result.stderr if arguments[0] == "logs" else "")


def in_terminal(stack, command, answers, program=("docker", "compose", "run", "--rm")):
    """Answer a command's questions in a terminal, as a person does. An answer can use the output."""
    pid, terminal = pty.fork()
    if pid == 0:
        os.chdir(stack)
        os.execvp(program[0], [*program, *command])
    output, answered, answers, end = "", 0, list(answers), time.time() + 300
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


# Each stored file with its owner, mode and content. The lock files are empty and are not data.
# Each start writes a new restore-guard/ready, so a backup leaves it out.
INVENTORY = """
import hashlib, os
for folder, directories, files in os.walk("/data"):
    if folder == "/data/apps":
        directories[:] = [name for name in directories if name == "assistant"]
        files = []
    for path in [folder] + [os.path.join(folder, file) for file in files]:
        info = os.stat(path)
        content = hashlib.sha256(open(path, "rb").read()).hexdigest() if os.path.isfile(path) else ""
        if path not in ("/data/setup-data/.install.lock", "/data/app-state/lock", "/data/app-state/capture/lock", "/data/restore-guard/ready"): print(path, info.st_uid, info.st_gid, oct(info.st_mode), content)
"""


def inventory(stack):
    return sorted(compose(stack, "run", "--rm", "-T", "--entrypoint", "python3", "backup", "-c", INVENTORY).splitlines())


def back_up_and_restore(stack):
    compose(stack, "exec", "-T", "edge", "sh", "-c", "echo device > /var/lib/tailscale/tailscaled.state")
    running = subprocess.run(["docker", "compose", "run", "--rm", "-T", "backup"], cwd=stack, capture_output=True, text=True)
    if not running.returncode or "Linchpin is running" not in running.stderr:
        sys.exit(f"a backup of a running stack was not refused:\n{running.stdout}{running.stderr}")
    compose(stack, "stop")
    assistant = stack / "data/apps/assistant/state"
    assistant.mkdir(parents=True, exist_ok=True)
    (assistant / "rehearsal-records.sealed").write_bytes(b"synthetic Assistant state")
    output = in_terminal(stack, ["backup"], [("(not shown):", recovery_key)])
    key = recovery_key(output)
    before = inventory(stack)
    for required in ("tailscaled.state", "auth.db", "/data/apps/assistant/state/rehearsal-records.sealed"):
        if not any(required in line for line in before):
            sys.exit(f"the stack has no {required} to compare")
    in_terminal(stack, ["backup", "check"], [("(not shown):", key)])
    # An empty installation, as on another computer.
    compose(stack, "--profile", "setup", "down", "-v")
    in_folder(stack, "find /data -mindepth 1 -delete")
    in_terminal(stack, ["restore"], [("(not shown):", key), ("Type yes:", "yes")])
    if changes := set(before) ^ set(inventory(stack)):
        sys.exit("the restored data is different:\n" + "\n".join(sorted(changes)))
    compose(stack, "up", "-d")


def in_folder(stack, script, *mounts):
    """Run a shell script as root on the data folder, because other users own its files."""
    image = re.search(r"(?m)^LINCHPIN_IMAGE=(.*)$", (stack / ".env").read_text())[1]
    volumes = [part for mount in (f"{stack / 'data'}:/data", *mounts) for part in ("-v", mount)]
    subprocess.run(["docker", "run", "--rm", "--network", "none", "--user", "0:0", "--entrypoint", "sh", *volumes, image, "-ec", script],
                   check=True, stdout=subprocess.DEVNULL)


EARLIER = ("setup-data", "auth-state", "auth-config", "app-config", "app-state", "share-config", "share-state",
           "tailnet-state", "share-tailnet-state", "tailnet-socket", "share-tailnet-socket")


# Before mail.json, Auth and Sign each had the mail server and a copy of its password.
EARLIER_MAIL = """python3 - <<'END'
import json, os, shutil
mail = {"smtp": {"host": "smtp.example.invalid", "port": 587, "tls": "starttls", "from": "auth@example.invalid",
                 "username": "auth", "password_file": "/instance/config/smtp-password"}}
for path in ("/data/auth-config/auth.json", "/data/app-config/app.json"):
    settings = json.load(open(path))
    del settings["mail_file"]
    if "sign" in settings: settings["sign"]["mail"] = mail
    else: settings["email_delivery"] = mail
    open(path, "w").write(json.dumps(settings))
    password = os.path.dirname(path) + "/smtp-password"
    open(password, "w").write("synthetic-password")
    shutil.copystat(path, password)
    os.chown(password, os.stat(path).st_uid, os.stat(path).st_gid)
END
find /data/mail-config -mindepth 1 -delete"""
MOVED_MAIL = """
test ! -e /data/auth-config/smtp-password && test ! -e /data/app-config/smtp-password
grep -q smtp.example.invalid /data/mail-config/mail.json
grep -qx synthetic-password /data/mail-config/smtp-password-*"""


def move_earlier_stack(stack, project):
    """Put the data in Docker volumes of user 10001, as an earlier version did, and move it back."""
    compose(stack, "stop")
    in_folder(stack, EARLIER_MAIL)
    in_folder(stack, "echo draft > /data/app-state/draft; chown --reference=/data/app-state /data/app-state/draft; chmod 600 /data/app-state/draft")
    def earlier():
        """The stack in volumes is from before External Plugins and Draft."""
        return {line for line in inventory(stack) if re.match(r"/data/?([a-z-]*)", line)[1] in EARLIER}
    before = earlier()
    compose(stack, "--profile", "setup", "down", "-v")
    for name in EARLIER:
        subprocess.run(["docker", "volume", "create", f"{project}_{name}"], check=True, stdout=subprocess.DEVNULL)
    in_folder(stack, f"""cp -a /data/. /earlier/
        find /earlier -mindepth 1 -uid {os.getuid()} -exec chown 10001:10001 {{}} +
        find /data -mindepth 1 -delete""", *(f"{project}_{name}:/earlier/{name}" for name in EARLIER))
    move = ["-f", "compose.yaml", "-f", "compose.desktop.yaml", "-f", "compose.move.yaml", "run", "--rm", "-T", "move"]
    # A Share that still runs has its database open, but its network is not visible to the move.
    image = re.search(r"(?m)^LINCHPIN_IMAGE=(.*)$", (stack / ".env").read_text())[1]
    busy = "import signal, sqlite3; signal.pthread_sigmask(signal.SIG_BLOCK, [signal.SIGTERM]); c = sqlite3.connect('/s/share.sqlite'); " \
           "c.execute('SELECT * FROM sqlite_master').fetchall(); print('open', flush=True); signal.sigwait([signal.SIGTERM]); c.close()"
    with subprocess.Popen(["docker", "run", "--rm", "--name", f"{project}-busy", "--network", "none", "--user", "10001:10001",
                           "-v", f"{project}_share-state:/s", "--entrypoint", "python3", image, "-c", busy], stdout=subprocess.PIPE) as share:
        try:
            share.stdout.readline()
            refused = subprocess.run(["docker", "compose", *move], cwd=stack, capture_output=True, text=True)
        finally:
            subprocess.run(["docker", "stop", f"{project}-busy"], capture_output=True)
    if not refused.returncode or "Linchpin is running" not in refused.stderr:
        sys.exit(f"a move beside a running Share was not refused:\n{refused.stdout}{refused.stderr}")
    compose(stack, *move)
    if changes := before ^ earlier():
        sys.exit("the moved data is different:\n" + "\n".join(sorted(changes)))
    again = subprocess.run(["docker", "compose", *move], cwd=stack, capture_output=True, text=True)
    if not again.returncode or "already has data" not in again.stderr:
        sys.exit(f"a second move was not refused:\n{again.stdout}{again.stderr}")
    # Setup adds the plugin service and Draft. It does not ask for the administrator again.
    in_terminal(stack, ["init"], [("[y/N]:", "")])
    in_folder(stack, MOVED_MAIL)
    compose(stack, "up", "-d")


def set_up_again(stack):
    """An administrator runs setup again to change a setting. It must accept the private folders of the first setup.

    setup.sh must also keep the settings of an installation that has data."""
    before = (stack / ".env").read_text()
    output = in_terminal(stack, ["setup.sh"], [("[y/N]:", "")], ["sh"])
    if "Linchpin is started" not in output or (stack / ".env").read_text() != before:
        sys.exit(f"setup.sh did not start the stack, or it changed .env:\n{output}")


def add_and_remove_legalx(stack):
    """An operator adds the optional LegalX backend, and later removes it. The plugin service must start each time."""
    settings = stack / ".env"
    before = settings.read_text()
    (stack / "legalx-rehearsal.yaml").write_text(LEGALX_OVERLAY)
    (stack / "legalx.py").write_text(LEGALX)
    image = re.search(r"(?m)^LINCHPIN_IMAGE=(.*)$", before)[1]
    added = re.sub(r"(?m)^(COMPOSE_FILE=.*)$", r"\1:compose.legalx.yaml:legalx-rehearsal.yaml", before)
    for text in (f"{added}\nLINCHPIN_LEGALX_IMAGE={image}\n", before):
        settings.write_text(text)
        in_terminal(stack, ["init"], [("[y/N]:", "")])
        compose(stack, "up", "-d")
        compose(stack, "restart", "plugins")
        compose(stack, "exec", "-T", "edge", "python3", "-c", PROBE)
        probe_canlii(stack)
        if text != before:
            probe_backend(stack, "legalx", for_legalx(CANLII_IN_PROBE), for_legalx(CANLII_OUT_PROBE))
            # The plugin service makes this file in each key folder, and the backend sees the same folder.
            compose(stack, "exec", "-T", "legalx", "test", "-f", "/run/plugin-keys/service.lock")
            compose(stack, "stop", "plugins")
            compose(stack, "rm", "-sf", "legalx", "legalx-proxy", "synthetic-legalx")
    in_folder(stack, """python3 - <<'END'
import json
settings = json.load(open("/data/plugins-config/plugins.json"))
assert settings["hosted_legalx"] is True
assert "firm.legalx" not in settings["backends"]
assert "firm.legalx" not in settings["key_mounts"]
END""")
    project = re.search(r"(?m)^COMPOSE_PROJECT_NAME=(.*)$", before)[1]
    for network in ("legalx", "legalx-ingress", "legalx-egress"):
        ids = subprocess.check_output(["docker", "network", "ls", "-q", "--filter", f"label=com.docker.compose.project={project}",
                                       "--filter", f"label=com.docker.compose.network={network}"], text=True).split()
        if ids:
            subprocess.run(["docker", "network", "rm", *ids], check=True)


def token(text):
    match = re.search(rf"https://{re.escape(HOST)}/bootstrap#([0-9a-f]{{64}})", text)
    return match[1] if match else sys.exit("no sign-in link was printed")


def free_range():
    """A free network range, as setup.sh selects one. Other stacks on this computer can use the usual range."""
    networks = subprocess.run(["docker", "network", "ls", "-q"], check=True, capture_output=True, text=True).stdout.split()
    listed = subprocess.run(["docker", "network", "inspect", "--format", "{{range .IPAM.Config}}{{println .Subnet}}{{end}}", *networks],
                            check=True, capture_output=True, text=True).stdout.split()
    used = [ipaddress.ip_network(subnet) for subnet in listed if ":" not in subnet]
    # The process number makes two rehearsals at the same time start at different ranges.
    for step in range(200):
        candidate = f"10.{20 + (os.getpid() + step) % 200}.7"
        if not any(ipaddress.ip_network(f"{candidate}.0/24").overlaps(subnet) for subnet in used):
            return candidate
    sys.exit("no free network range")


def unpack(download, directory, project, overlay=OVERLAY):
    """Unzip the download into an empty directory, with synthetic devices and a project of its own."""
    with zipfile.ZipFile(download) as archive:
        archive.extractall(directory)
    (stack,) = Path(directory).iterdir()
    settings = (stack / ".env").read_text()
    settings = re.sub(r"(?m)^COMPOSE_PROJECT_NAME=.*$", f"COMPOSE_PROJECT_NAME={project}", settings)
    settings = re.sub(r"(?m)^RUN_UID=.*$", f"RUN_UID={os.getuid()}", settings)
    settings = re.sub(r"(?m)^RUN_GID=.*$", f"RUN_GID={os.getgid()}", settings)
    settings = re.sub(r"(?m)^(COMPOSE_FILE=.*)$", r"\1:rehearsal.yaml", settings)
    # No rehearsal downloads the speech model.
    settings = settings.rstrip() + f"\nSHARE_NETWORK={free_range()}\nLINCHPIN_MODEL_DOWNLOAD=off\n"
    (stack / ".env").write_text(settings)
    (stack / "rehearsal.yaml").write_text(overlay)
    (stack / "device.py").write_text(DEVICE)
    (stack / "canlii.py").write_text(CANLII)
    return stack


def main():
    forget_other_stacks()
    with tempfile.TemporaryDirectory(dir=Path.home()) as directory:
        project = f"pilot-rehearsal-{os.getpid()}"
        stack = unpack(sys.argv[1], directory, project)
        try:
            # People start the stack too early. Setup must still work.
            compose(stack, "up", "-d")
            first = token(in_terminal(stack, ["init"], ANSWERS))
            compose(stack, "up", "-d")
            compose(stack, "exec", "-T", "edge", "python3", "-c", PROBE)
            compose(stack, "exec", "-T", "edge", "python3", "-c", APP_SHARE_PROBE)
            compose(stack, "exec", "-T", "share-edge", "python3", "-c", SHARE_PROBE)
            probe_canlii(stack)
            # The staff device can restart alone, for example after a network fault. Compose would
            # also restart the programs, so use Docker directly.
            device = compose(stack, "ps", "-q", "edge").strip()
            subprocess.run(["docker", "restart", "-t", "1", device], check=True, capture_output=True)
            compose(stack, "exec", "-T", "edge", "python3", "-c", PROBE)
            second = token(compose(stack, "run", "--rm", "admin-link"))
            for change in (set_up_again, back_up_and_restore, add_and_remove_legalx, lambda stack: move_earlier_stack(stack, project)):
                change(stack)
                compose(stack, "exec", "-T", "edge", "python3", "-c", PROBE)
                compose(stack, "exec", "-T", "share-edge", "python3", "-c", SHARE_PROBE)
                probe_canlii(stack)
            logs = compose(stack, "logs")
            if first == second or first in logs or second in logs:
                sys.exit("a link was repeated or is in the container logs")
        finally:
            compose(stack, "--profile", "setup", "down", "-v")
            subprocess.run(["docker", "volume", "rm", "-f", *(f"{project}_{name}" for name in EARLIER)], stdout=subprocess.DEVNULL)
            in_folder(stack, "find /data -mindepth 1 -delete")
    print("The pilot download installs, starts, prints a sign-in link, comes back from a backup, and takes the data of an earlier stack.")


if __name__ == "__main__":
    main()
