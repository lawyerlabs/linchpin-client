#!/usr/bin/env python3
"""Rehearse install, update, rollback and recovery of a signed release with real containers.

Synthetic data and the public test key only. The script makes its own stack, registry and
images, and removes them at the end. It does not use other stacks. See RELEASE.md, Rehearse.
"""

import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import secrets
import shutil
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time

from rehearse_pilot_zip import forget_other_stacks

COMPOSE = Path(__file__).resolve().parent.parent
# Both values are in the synthetic-release feature of apps/firm-setup.
REPOSITORY = "127.0.0.1:5055/linchpin-synthetic"
KEY_ID, SEED = "synthetic-b600306c", base64.b64encode(b"\x2a" * 32).decode()
REGISTRY = "registry@sha256:a3d8aaa63ed8681a604f1dea0aa03f100d5895b6a58ace528858a7b332415373"
AUDIT = "auth-state/auth.db:audit_events"
ROLES = ("app", "auth", "share", "init", "backup", "tailscale", "plugins", "draft")


def bad(role, file, program=None, state="/instance/state"):
    """One service of a bad release damages its data and then stops."""
    program = f"/opt/linchpin/bin/{program or f'linchpin-{role}-service'}"
    return {role: f"""USER 0:0
RUN printf '#!/bin/sh\\necho broken >{state}/{file}\\ntouch {state}/left-by-bad-release\\nexit 1\\n' \\
    >{program} && chmod 755 {program}
"""}


def run(*command, **options):
    return subprocess.run(command, check=True, text=True, stdout=subprocess.PIPE, **options).stdout.strip()


def digest(value):
    return hashlib.sha256(value if isinstance(value, bytes) else repr(value).encode()).hexdigest()[:16]


class Rehearsal:
    """The test stack of dev-setup.py."""
    services = ("app", "auth", "plugins", "draft")
    folders = ("auth-state", "plugins-state", "draft-state")
    data_root = "."
    bad_updates = (bad("plugins", "plugins.db"), bad("draft", "key"))

    def __init__(self, args, work):
        self.args, self.work, self.stack = args, work, work / "stack"
        self.project = "linchpin-release-" + secrets.token_hex(4)
        self.images, self.others = set(), {}

    def docker_compose(self, *arguments):
        return run("docker", "compose", *arguments, cwd=self.stack)

    def tool(self, *arguments, code=0):
        result = subprocess.run([self.args.tool, *map(str, arguments)], text=True, capture_output=True)
        print(f"  {arguments[0]}: exit {result.returncode}: {(result.stdout + result.stderr).strip().splitlines()[-1]}")
        assert result.returncode == code, result
        return result.stdout + result.stderr

    def image(self, revision, role, extra=""):
        """Build and push one image. The local copy is removed, so that the tool must download it."""
        text = f"FROM {self.source(role)}\nLABEL rehearsal={revision}-{role}\n{extra}"
        tag = f"{REPOSITORY}/{role}:{revision}"
        details = self.work / f"{revision}-{role}.json"
        run("docker", "buildx", "build", "--quiet", "--platform", "linux/amd64", "--provenance=false", "--sbom=false",
            "--output", f"type=image,name={tag},push=true", "--metadata-file", str(details), "-", input=text)
        reference = f"{REPOSITORY}/{role}@{json.loads(details.read_text())['containerimage.digest']}"
        subprocess.run(["docker", "image", "rm", tag, reference], capture_output=True)
        self.images.add(reference)
        return reference

    def source(self, role):
        # The roles without a service in this stack only need an image that can be downloaded.
        return f"ghcr.io/lawyerlabs/linchpin-dev/{role if role in self.services else 'auth'}:{self.args.tag}"

    def release(self, revision, extra):
        """Sign one release. Only the images of the services change between releases."""
        name = f"rehearsal-{revision}"

        def reference(role):
            return self.image(revision, role, extra.get(role, "")) if role in self.services else self.others[role]

        with ThreadPoolExecutor(len(self.services)) as pool:
            images = [{"role": role, "reference": found} for role, found in zip(ROLES, pool.map(reference, ROLES))]
        payloads = [{"role": role, "sha256": "b" * 64} for role in ("setup", "docs-msi", "credential-store-provisioner")]
        manifest = self.work / f"{name}.manifest.json"
        manifest.write_text(json.dumps({
            "schema": 4, "product": "linchpin", "release_id": name, "revision": revision, "release_type": "feature",
            "state": "published", "channel": "stable", "images": images, "payloads": payloads}))
        envelope = self.work / f"{name}.json"
        envelope.write_text(run(self.args.signer, "-key-id", KEY_ID, str(manifest),
                                env={"LINCHPIN_RELEASE_SIGNING_KEY": SEED}) + "\n")
        return envelope, name

    def assert_in_service(self, revision, before=None, omitted=lambda name: False):
        """The release runs, and the data is the same as before, without the omitted files."""
        checked = self.tool("check", self.stack)
        assert f"Release rehearsal-{revision} " in checked
        for line in self.docker_compose("ps", "--format", "{{.Service}} {{.Image}}").splitlines():
            service, image = line.split()
            assert service not in self.services or f"  {service}: {image}\n" in checked, line
        assert not (self.stack / ".release/rollback/data").exists()
        after = self.data()
        changed = {name for name in {**(before or {}), **after} if (before or after).get(name) != after.get(name)}
        # Auth adds an audit record at each start. Each earlier record must still be there.
        if before and set(before[AUDIT]) <= set(after[AUDIT]):
            changed -= {AUDIT, "auth-state/auth.db:sqlite_sequence"}
        # Draft writes the time of the start and a new audit file. Each earlier file must be the same.
        changed -= {name for name in changed if name == "draft-state/state/purge"
                    or name.startswith("draft-state/audit/") and name not in (before or {})}
        changed = {name for name in changed if not omitted(name)}
        assert not changed, changed
        return after

    def data(self):
        """The hash of each saved record, and of each other file in the data folders."""
        def tables(path):
            database = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
            try:
                assert database.execute("PRAGMA integrity_check").fetchall() == [("ok",)]
                names = [name for name, in database.execute("SELECT name FROM sqlite_master WHERE type = 'table'")]
                return {name: [digest(row) for row in database.execute(f'SELECT * FROM "{name}"')] for name in names}
            finally:
                database.close()

        found, root = {}, self.stack / self.data_root
        for folder in self.folders:
            for path in sorted((root / folder).rglob("*")):
                name = str(path.relative_to(root))
                if path.suffix in (".db", ".sqlite"):
                    found |= {f"{name}:{table}": value for table, value in tables(path).items()}
                elif path.is_file() and not name.endswith(("-wal", "-shm")):
                    found[name] = [digest(path.read_bytes())]
        assert any(name.startswith("auth-state/") and ".db:" in name for name in found), found
        return found

    def interrupt(self, release, name, only_tool, delay=1):
        """Kill the tool when the new release starts: alone, or with Docker Compose as a power loss does."""
        process = subprocess.Popen([self.args.tool, "update", self.stack, release, "--approve", name],
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
        marker = self.stack / ".release/cutover-journal.lock"

        def session():
            """Each command of the tool has its own process group, in the session of the tool."""
            return [int(line) for line in run("ps", "-s", str(process.pid), "-o", "pid=").split()]

        try:
            # After the marker, the next command is the start of the new release. A slow disk delays it.
            while not (marker.exists() and len(session()) > 1):
                assert process.poll() is None, "the update ended before the interruption"
                time.sleep(0.01)
            time.sleep(delay)
            assert process.poll() is None, "the update ended before the interruption"
            running = session()
            assert len(running) > 1, "Docker Compose does not run"
        except BaseException:
            # The tool and its commands must not work while the rehearsal removes the stack.
            subprocess.run(["pkill", "-KILL", "--session", str(process.pid)])
            process.wait()
            raise
        for number in [process.pid] if only_tool else running:
            os.kill(number, signal.SIGKILL)
        process.wait()
        if only_tool:
            # Compose still runs and holds the lock, so `recover` must wait for its end.
            assert "is active" in self.tool("recover", self.stack, code=1)
        deadline = time.monotonic() + 300
        while subprocess.run(["flock", "--nonblock", str(self.stack / ".release/stack.lock"), "true"]).returncode:
            assert time.monotonic() < deadline, "the lock was not released"
            time.sleep(0.5)

    def set_up(self, release, name):
        port = self.args.port
        run(sys.executable, str(COMPOSE / "dev-setup.py"), str(self.stack), "--project", self.project,
            "--staff-host", "rehearsal.example.invalid", "--auth-port", str(port), "--app-port", str(port + 1),
            "--mail-port", str(port + 2), "--tag", self.args.tag, stderr=subprocess.DEVNULL)
        shutil.copyfile(COMPOSE / "compose.release.yaml", self.stack / "compose.release.yaml")
        environment = self.stack / ".env"
        environment.write_text(environment.read_text().replace(
            "COMPOSE_FILE=compose.yaml:compose.dev.yaml", "COMPOSE_FILE=compose.yaml:compose.dev.yaml:compose.release.yaml"))
        # The signature does not cover the CanLII backend, so the tool accepts it only with a digest.
        canlii = f"ghcr.io/lawyerlabs/linchpin-dev/canlii:{self.args.tag}"
        run("docker", "pull", "--quiet", canlii)
        with environment.open("a") as file:
            print("LINCHPIN_CANLII_IMAGE=" + run("docker", "image", "inspect", "--format", "{{index .RepoDigests 0}}", canlii), file=file)

    def steps(self):
        print("Build and sign the releases")
        self.others = {role: self.image("all", role) for role in ROLES if role not in self.services}
        contents = (self.bad_updates[0], {}, {}, *self.bad_updates, {})
        broken, first, good, *bad_updates, last = [self.release(number, extra) for number, extra in enumerate(contents, 1)]
        print("Setup")
        self.set_up(*broken)
        for folder in self.folders:
            (self.stack / self.data_root / folder / "rehearsal-marker").write_text("kept")
        print("Install")
        self.tool("install", self.stack, first[0], "--approve", good[1], code=1)
        print("Bad first installation: the data from setup comes back")
        prepared = self.data()
        self.tool("install", self.stack, broken[0], "--approve", broken[1], code=1)
        assert self.data() == prepared
        self.tool("install", self.stack, first[0], "--approve", first[1])
        before = self.assert_in_service(2)
        print("Good update")
        self.tool("update", self.stack, good[0], "--approve", good[1])
        before = self.assert_in_service(3, before)
        assert "draft-state/key" in before
        for release, name in bad_updates:
            print("Bad update: the old version stays in service")
            self.tool("update", self.stack, release, "--approve", name, code=1)
            before = self.assert_in_service(3, before)
        # Compose stops the services, replaces their containers and starts them. Stop it in different steps.
        for only_tool, delay in ((False, 0.4), (False, 0.8), (False, 1.5), (True, 1)):
            print("Only the tool is killed during an update" if only_tool else f"Power loss {delay} s after the start of an update")
            self.interrupt(*last, only_tool, delay)
            self.tool("update", self.stack, last[0], "--approve", last[1], code=1)
            self.tool("recover", self.stack)
            before = self.assert_in_service(3, before)
        self.tool("update", self.stack, last[0], "--approve", last[1])
        before = self.assert_in_service(len(contents), before)
        print("Stop and start")
        self.tool("stop", self.stack)
        self.tool("check", self.stack, code=1)
        self.tool("start", self.stack)
        return last, self.assert_in_service(len(contents), before)

    def rehearse(self):
        registry = self.project + "-registry"
        run("docker", "run", "--detach", "--rm", "--name", registry, "--publish", "127.0.0.1:5055:5000", REGISTRY)
        try:
            self.steps()
        except BaseException:
            if (self.stack / ".release").exists():
                print(self.docker_compose("ps", "--all", "--format", "{{.Service}} {{.State}} {{.Health}} {{.Image}}"))
            raise
        finally:
            if self.stack.exists():
                subprocess.run(["docker", "compose", "--profile", "*", "down", "--volumes", "--timeout", "5"],
                               cwd=self.stack, capture_output=True)
                # A failed rollback leaves a data copy that only root can delete.
                subprocess.run(["docker", "run", "--rm", "--network", "none", "--user", "0:0", "--volume", f"{self.stack}:/stack",
                                "--entrypoint", "/bin/rm", self.source("auth"),
                                "-rf", "/stack/.release/rollback/data", "/stack/data"], capture_output=True)
            subprocess.run(["docker", "rm", "--force", "--volumes", registry], capture_output=True)
            for reference in self.images:
                subprocess.run(["docker", "image", "rm", reference], capture_output=True)


def main(rehearsal=Rehearsal, description=__doc__):
    parser = argparse.ArgumentParser(description=description)
    parser.add_argument("--tool", required=True, type=lambda path: str(Path(path).resolve()),
                        help="linchpin-stack, built with --features synthetic-release")
    parser.add_argument("--signer", required=True, type=lambda path: str(Path(path).resolve()),
                        help="the program from deploy/firm/release-signer")
    parser.add_argument("--tag", default="dev", help="tag of the dev images: dev or sha-<full commit>")
    parser.add_argument("--images", default="local/linchpin-role/{role}:guided",
                        help="only for the guided setup: images from deploy/firm/Dockerfile, with {role} in the name")
    parser.add_argument("--share-network", default="10.197.9", help="only for the guided setup: a free network")
    parser.add_argument("--port", type=int, default=18560, help="first of three free ports")
    args = parser.parse_args()
    forget_other_stacks()
    # A stop from outside must also run the cleanup.
    signal.signal(signal.SIGTERM, lambda *_: sys.exit("stopped"))
    with tempfile.TemporaryDirectory(prefix="linchpin-release-", dir=Path.home()) as work:
        rehearsal(args, Path(work)).rehearse()
    print("PASS")


if __name__ == "__main__":
    main()
