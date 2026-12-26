#!/usr/bin/env python3
"""Rehearse the plugin runner across real reboots of a disposable virtual machine."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import socket
import subprocess
import sys
import time

PROJECT = "plugin-proof"
STATE = "/var/lib/plugin-runner"
PROBE = "/usr/local/lib/plugin-runner/probe.py"
DOCKER_KEY = "9DC858229FC7DD38854AE2D88D81803C0EBFCD88"

UNIT = f"""[Unit]
Description=Rehearsal plugin runner
Requires=docker.service
After=docker.service

[Service]
User=plugin-runner
StateDirectory=plugin-runner
StateDirectoryMode=0700
Environment=HOME={STATE} PYTHONDONTWRITEBYTECODE=1
ExecStart=/usr/bin/python3 {PROBE} --run-runner {STATE} {PROJECT}
Restart=on-failure
NoNewPrivileges=yes
RestrictAddressFamilies=AF_UNIX
StandardOutput=journal+console
SyslogIdentifier=plugin-runner

[Install]
WantedBy=multi-user.target
"""

INSTALL = f"""set -eu
export DEBIAN_FRONTEND=noninteractive
cloud-init status --wait >/dev/null
curl -fsS -o /etc/apt/keyrings/docker.asc https://download.docker.com/linux/ubuntu/gpg
gpg --show-keys --with-colons /etc/apt/keyrings/docker.asc | grep -q '^fpr:*{DOCKER_KEY}:'
. /etc/os-release
echo "deb [arch=amd64 signed-by=/etc/apt/keyrings/docker.asc] https://download.docker.com/linux/ubuntu $VERSION_CODENAME stable" \\
    > /etc/apt/sources.list.d/docker.list
apt-get -q update >/dev/null
apt-get -q install -y docker-ce docker-ce-cli containerd.io docker-compose-plugin >/dev/null
docker load --quiet --input /home/proof/fixture.tar
useradd --system --groups docker --home-dir {STATE} --shell /usr/sbin/nologin plugin-runner
install -D -m 0644 /home/proof/probe.py {PROBE}
install -m 0644 /home/proof/plugin-runner.service /etc/systemd/system/plugin-runner.service
install -d -m 0700 -o plugin-runner -g plugin-runner {STATE}
systemctl daemon-reload
"""

# Replace a state file atomically, readable by the runner account only.
PUT = """set -eu
cat > {state}/.new
chown plugin-runner:plugin-runner {state}/.new
chmod 0600 {state}/.new
mv {state}/.new {state}/{name}
"""

LISTEN_CONTROL = "import socket,time; s=socket.create_server(('127.0.0.1',0)); time.sleep(600)"


class Machine:
    def __init__(self, work, image):
        self.work, self.image = work, image
        self.console = work / "console.log"
        with socket.create_server(("127.0.0.1", 0)) as free:
            self.port = free.getsockname()[1]
        self.options = [
            "-F", "/dev/null", "-i", str(work / "key"), "-o", "IdentitiesOnly=yes",
            "-o", "StrictHostKeyChecking=no", "-o", f"UserKnownHostsFile={work / 'known_hosts'}",
            "-o", "LogLevel=ERROR", "-o", "ConnectTimeout=5",
        ]

    def start(self):
        run("ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", "proof", "-f", str(self.work / "key"))
        (self.work / "user-data").write_text("#cloud-config\n" + json.dumps({
            "hostname": "plugin-proof",
            "users": [{
                "name": "proof", "shell": "/bin/bash", "sudo": "ALL=(ALL) NOPASSWD:ALL",
                "ssh_authorized_keys": [(self.work / "key.pub").read_text().strip()],
            }],
        }))
        run("cloud-localds", str(self.work / "seed.img"), str(self.work / "user-data"))
        run("qemu-img", "create", "-q", "-f", "qcow2", "-F", "qcow2",
            "-b", str(self.image), str(self.work / "disk.qcow2"), "10G")
        self.process = subprocess.Popen((
            "qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-smp", "2", "-m", "2560",
            "-display", "none", "-monitor", "none", "-serial", f"file:{self.console}",
            "-drive", f"file={self.work / 'disk.qcow2'},if=virtio,discard=unmap",
            "-drive", f"file={self.work / 'seed.img'},if=virtio,format=raw",
            "-nic", f"user,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:{self.port}-:22",
        ))

    def stop(self):
        self.process.terminate()
        self.process.wait(timeout=30)

    def ssh(self, command, input=None, check=True, timeout=900):
        """Run a script as root in the machine."""
        result = subprocess.run(
            ("ssh", *self.options, "-p", str(self.port), "proof@127.0.0.1", "sudo", "bash", "-c",
             "'" + command.replace("'", "'\\''") + "'"),
            input=input, text=True, capture_output=True, timeout=timeout,
        )
        if check and result.returncode:
            raise RuntimeError(f"command failed in the machine: {result.stdout}{result.stderr}")
        return result.stdout if check else result

    def copy(self, *paths):
        run("scp", *self.options, "-P", str(self.port), *map(str, paths), "proof@127.0.0.1:")

    def wait_ssh(self):
        for _ in range(120):
            if self.ssh("true", check=False).returncode == 0:
                return
            time.sleep(3)
        raise RuntimeError("the machine did not accept SSH")

    def reboot(self, expected):
        """Reboot, and sign in only after the runner reported on the console."""
        before = self.boot_id()
        offset = self.console.stat().st_size
        self.ssh("systemctl reboot", check=False)
        deadline = time.monotonic() + 600
        while f"plugin runner: {expected}" not in self.console.read_bytes()[offset:].decode("utf-8", "replace"):
            if time.monotonic() > deadline or self.process.poll() is not None:
                raise RuntimeError(f"the console did not show: plugin runner: {expected}")
            time.sleep(1)
        self.wait_ssh()
        after = self.boot_id()
        assert before != after, "the machine did not reboot"
        print(f"boot ID {before} -> {after}")
        # A scheduled system job also opens a PAM session. It is not a sign-in.
        lines = self.ssh(
            "journalctl -b -o short-iso-precise --no-hostname "
            "| grep -E 'plugin runner: |Accepted publickey|session opened for user' | grep -vF ' CRON['"
        ).splitlines()
        print("\n".join(lines[:4]))
        assert f"plugin runner: {expected}" in lines[0], "a sign-in came before the runner"

    def boot_id(self):
        return self.ssh("cat /proc/sys/kernel/random/boot_id").strip()

    def put(self, name, text):
        self.ssh(PUT.format(state=STATE, name=name), input=text)

    def containers(self):
        ids = self.ssh("docker ps --all --quiet").split()
        return {
            c["Name"]: (c["State"]["Status"], c["State"]["StartedAt"], c["HostConfig"]["RestartPolicy"]["Name"])
            for c in json.loads(self.ssh("docker inspect " + " ".join(ids)))
        }

    def listeners(self, unit):
        """List the listening sockets of every process in a unit."""
        group = self.ssh(f"systemctl show --property ControlGroup --value {unit}").strip()
        pids = set(self.ssh(f"cat /sys/fs/cgroup{group}/cgroup.procs").split())
        assert pids, unit
        rows = self.ssh("ss --listening --numeric --processes --no-header --tcp --udp --raw --unix").splitlines()
        return [" ".join(row.split()) for row in rows if pids & set(re.findall(r"pid=(\d+)", row))]

    def check_listeners(self):
        self.ssh(f'systemd-run --quiet --collect --unit=listen-control python3 -c "{LISTEN_CONTROL}"')
        time.sleep(2)
        control = self.listeners("listen-control")
        self.ssh("systemctl stop listen-control")
        assert control, "the listener check did not find the control listener"
        found, engine = self.listeners("plugin-runner"), self.listeners("docker")
        print(f"listening sockets: control {len(control)}, runner {len(found)}")
        print(f"engine listeners: {engine}")
        assert not found, found
        assert engine and all(row.startswith("u_str") for row in engine), engine


def run(*command):
    subprocess.run(command, check=True, stdout=subprocess.DEVNULL)


def running(containers):
    return sorted(name for name, (status, _, _) in containers.items() if status == "running")


def prove(machine, fixture):
    machine.wait_ssh()
    machine.copy(machine.work / "fixture.tar", machine.work / "plugin-runner.service",
                 Path(__file__).with_name("probe.py"))
    machine.ssh(INSTALL)
    print(machine.ssh(
        ". /etc/os-release; echo \"$PRETTY_NAME, kernel $(uname -r)\"; systemctl --version | head -1; "
        "docker version --format 'Docker Engine {{.Server.Version}}'; docker compose version; "
        "python3 --version; ufw status || true"
    ).strip())
    image = machine.ssh(f"docker image inspect --format '{{{{.Id}}}}' {fixture}").strip()
    approved = machine.ssh(f"python3 {PROBE} --print-plan {image}")
    digest = hashlib.sha256(approved.encode()).hexdigest()
    machine.put("desired.json", approved)
    machine.put("approved.sha256", digest + "\n")
    started = f"started approved state {digest}"

    print("\n== boot 1: enable the runner; do not start it")
    machine.ssh("systemctl enable --quiet plugin-runner")
    assert not machine.ssh("docker ps --all --quiet").strip()

    print("\n== boot 2: approved state, first start")
    machine.reboot(started)
    first = machine.containers()
    assert len(running(first)) == 7, first

    print("\n== boot 3: approved state, start after a reboot")
    machine.reboot(started)
    second = machine.containers()
    assert running(second) == running(first)
    assert all(policy == "no" for _, _, policy in second.values()), "Docker could restart a container"
    assert all(second[name][1] > first[name][1] for name in first), "a container did not start again"
    print(f"{len(second)} containers started again; restart policy of each: no")
    machine.check_listeners()
    print(machine.ssh(f"python3 {PROBE} --check-project {PROJECT}").strip())

    print("\n== boot 4: changed state, approval digest not changed")
    changed = json.loads(approved)
    changed["services"]["unapproved"] = changed["services"]["peer"]
    machine.put("desired.json", json.dumps(changed))
    # The reboot stops the containers. With no restart policy, only the runner can start them.
    machine.reboot("refused: desired state does not match the approved bytes")
    time.sleep(20)
    third = machine.containers()
    assert not running(third) and third.keys() == second.keys(), third
    assert all(third[name][1] == second[name][1] for name in second), "a container started"
    print("20 seconds later: 0 containers running, no new container, no new start time")
    machine.check_listeners()

    print("\n== control: put the approved state back")
    machine.put("desired.json", approved)
    for _ in range(60):
        if len(running(machine.containers())) == 7:
            break
        time.sleep(2)
    else:
        raise RuntimeError("the runner did not start the approved state again")
    print(machine.ssh("journalctl -b -o cat -u plugin-runner | grep 'plugin runner: '").strip())
    print("PASS: the runner starts only approved state after a reboot, with no sign-in and no listener")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("work", type=Path, help="empty or new folder for the temporary files")
    parser.add_argument("image", type=Path, help="Ubuntu cloud image, already downloaded")
    parser.add_argument("sha256", help="published SHA-256 of the cloud image")
    parser.add_argument("fixture", help="already installed Python image, for example python:3.12-slim")
    args = parser.parse_args()
    with args.image.open("rb") as source:
        if hashlib.file_digest(source, "sha256").hexdigest() != args.sha256:
            raise SystemExit("the cloud image does not match the published checksum")
    work = args.work.resolve()
    work.mkdir(mode=0o700, parents=True, exist_ok=True)
    if any(work.iterdir()):
        raise SystemExit("the work folder is not empty")
    sys.stdout.reconfigure(line_buffering=True)
    machine = Machine(work, args.image.resolve())
    try:
        (work / "plugin-runner.service").write_text(UNIT)
        run("docker", "save", "--output", str(work / "fixture.tar"), args.fixture)
        machine.start()
        try:
            prove(machine, args.fixture)
        finally:
            machine.stop()
    finally:
        # Keep only the console log.
        for path in work.iterdir():
            if path != machine.console:
                shutil.rmtree(path) if path.is_dir() else path.unlink()


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("run without Python optimization to keep proof assertions enabled")
    main()
