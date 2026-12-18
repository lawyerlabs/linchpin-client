"""Run the synthetic service-state driver rehearsal; never use real firm data.

All binaries, the local image and the SSH host key must be independently vetted.
The Docker socket must be independently verified as a trusted, direct local daemon
and kept stable for the whole run; a Unix socket alone cannot prove locality.
The two remote identities must be synthetic and already provisioned. This Linux
fixture is not a production installer, backup service, or custody service.
"""

import argparse
import hashlib
import json
import os
import re
import select
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import uuid
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
TEST = "cutover::driver::real_state_fixture::retained_real_service_state_is_restored_by_the_fixture_driver"
BASE = "ubuntu@sha256:a8417def3fc37c2d8cf513fe69ef871d415a45a27847779fae461c5047710edd"


class ContainerUncertain(RuntimeError):
    pass


def required_path(value, directory=False):
    path = Path(value)
    if (
        not path.is_absolute()
        or path.is_symlink()
        or not (path.is_dir() if directory else path.is_file())
    ):
        raise ValueError("trusted absolute input unavailable")
    return path


def run(command, **kwargs):
    if command[0] == "docker":
        kwargs["env"] = {
            key: value
            for key, value in os.environ.items()
            if key
            not in {
                "DOCKER_CONTEXT",
                "DOCKER_HOST",
                "DOCKER_TLS_VERIFY",
                "DOCKER_CERT_PATH",
            }
        }
    return subprocess.run(
        [str(value) for value in command], check=False, timeout=180, **kwargs
    )


def stop_container(cidfile, label, args):
    if not cidfile.exists():
        raise ContainerUncertain(
            "container identity is uncertain; inspect the daemon before cleanup"
        )
    container = cidfile.read_text().strip()
    if not re.fullmatch(r"[0-9a-f]{64}", container):
        raise ContainerUncertain(
            "invalid container identity; inspect the daemon before cleanup"
        )
    daemon = run(
        ["docker", "--host", args.docker_host, "info", "--format", "{{.ID}}"],
        capture_output=True,
        text=True,
    )
    if daemon.returncode or daemon.stdout.strip() != args.daemon_id:
        raise ContainerUncertain(
            "Docker daemon changed or is unavailable; retain fixture state for inspection"
        )
    result = run(
        [
            "docker",
            "--host",
            args.docker_host,
            "inspect",
            "--format",
            '{{index .Config.Labels "org.linchpin.fixture-attempt"}}',
            container,
        ],
        capture_output=True,
        text=True,
    )
    if result.returncode:
        if (
            "no such object" not in result.stderr.lower()
            and "no such container" not in result.stderr.lower()
        ):
            raise ContainerUncertain(
                "container status is uncertain; inspect the daemon before cleanup"
            )
        return
    if result.stdout.strip() != label:
        raise ContainerUncertain(
            "container ownership is uncertain; inspect the daemon before cleanup"
        )
    result = run(
        ["docker", "--host", args.docker_host, "rm", "-f", container],
        capture_output=True,
        text=True,
    )
    if result.returncode:
        raise ContainerUncertain(
            "fixture container could not be stopped; inspect it before cleanup"
        )


def invoke_container(shared, phase, journal, archive, args):
    daemon = run(
        ["docker", "--host", args.docker_host, "info", "--format", "{{.ID}}"],
        capture_output=True,
        text=True,
    )
    if daemon.returncode or daemon.stdout.strip() != args.daemon_id:
        raise ContainerUncertain(
            "Docker daemon changed or is unavailable; fixture state is retained"
        )
    label = "fixture-" + uuid.uuid4().hex
    cidfile = shared / (phase + ".cid")
    env = {
        "LINCHPIN_REAL_STATE_REHEARSAL": "yes",
        "LINCHPIN_REHEARSAL_ROOT": "/workspace",
        "LINCHPIN_REHEARSAL_PYTHON": "/usr/bin/python3.14",
        "LINCHPIN_TEST_BIN_DIR": "/test-binaries",
        "LINCHPIN_TEST_ROOT_PARENT": "/fixture/" + phase,
        "LINCHPIN_SERVICE_AGE_BINARY": "/service-age",
        "LINCHPIN_CUSTODY_RECIPIENT": "/fixture/recipient.pub",
        "LINCHPIN_CUSTODY_SOCKET": "/fixture/" + phase + ".sock",
    }
    if phase in ("interrupt", "observe"):
        env["LINCHPIN_INTERRUPT_PHASE"] = phase
        env["LINCHPIN_REHEARSAL_JOURNAL_DIR"] = "/fixture/" + journal.name
    if archive is not None:
        env["LINCHPIN_REHEARSAL_ARCHIVE"] = "/fixture/" + str(
            archive.relative_to(shared)
        )
    mounts = {
        shared: "/fixture",
        args.bin_dir: "/test-binaries:ro",
        args.test_binary: "/test-driver:ro",
        args.age_binary: "/service-age:ro",
        REPO
        / "deploy/firm/rehearsal/service_state.py": "/workspace/deploy/firm/rehearsal/service_state.py:ro",
        REPO / "scripts/test-plan-usage.py": "/workspace/scripts/test-plan-usage.py:ro",
        REPO / "deploy/firm/init/role.py": "/workspace/deploy/firm/init/role.py:ro",
        args.python: "/usr/bin/python3.14:ro",
        Path("/usr/lib/python3.14"): "/usr/lib/python3.14:ro",
        Path("/usr/bin/openssl"): "/usr/bin/openssl:ro",
        Path("/etc/ssl/openssl.cnf"): "/usr/lib/ssl/openssl.cnf:ro",
        Path("/usr/lib/x86_64-linux-gnu"): "/usr/lib/x86_64-linux-gnu:ro",
    }
    command = [
        "docker",
        "--host",
        args.docker_host,
        "run",
        "--rm",
        "--network",
        "none",
        "--add-host",
        "auth.localhost:127.0.0.1",
        "--pull",
        "never",
        "--user",
        f"{os.getuid()}:{os.getgid()}",
        "--workdir",
        "/workspace",
        "--label",
        "org.linchpin.fixture-attempt=" + label,
        "--cidfile",
        cidfile,
    ]
    for name, value in env.items():
        command += ["-e", name + "=" + value]
    for source, destination in mounts.items():
        command += ["-v", str(source) + ":" + destination]
    command += [BASE, "/test-driver", "--exact", TEST, "--nocapture"]
    try:
        return run(command)
    finally:
        try:
            stop_container(cidfile, label, args)
        except BaseException as error:
            raise ContainerUncertain(
                "container teardown was not confirmed; retain fixture state for inspection"
            ) from error


def one_archive(parent):
    matches = list(parent.glob("linchpin-360-synthetic-*/backup/firm.age"))
    if len(matches) != 1:
        raise RuntimeError("expected exactly one retained synthetic archive")
    return matches[0]


def run_phase(shared, phase, journal, args):
    fixture_parent = shared / phase
    fixture_parent.mkdir(mode=0o700)
    sock = shared / (phase + ".sock")
    relay = [
        sys.executable,
        REPO / "deploy/firm/rehearsal/custody_relay.py",
        "--socket",
        sock,
        "--fixture-parent",
        fixture_parent,
        "--target",
        args.target,
        "--ssh-identity",
        args.ssh_identity,
        "--known-hosts",
        args.known_hosts,
        "--remote-helper",
        args.remote_helper,
        "--remote-identity",
        args.remote_identity,
        "--remote-wrong-identity",
        args.remote_wrong_identity,
    ]
    with subprocess.Popen(
        list(map(str, relay)),
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        text=True,
    ) as process:
        try:
            if (
                not select.select([process.stdout], [], [], 10)[0]
                or process.stdout.readline().strip() != "relay ready"
            ):
                raise RuntimeError("custody relay failed to start")
            result = invoke_container(shared, phase, journal, None, args)
            expected = 73 if phase == "interrupt" else 0
            if result.returncode != expected:
                raise RuntimeError("synthetic driver phase failed")
            archive = one_archive(fixture_parent)
            if phase == "interrupt":
                observed = invoke_container(shared, "observe", journal, archive, args)
                if observed.returncode:
                    raise RuntimeError("interrupted operation was not fenced")
            digest = hashlib.sha256(archive.read_bytes()).hexdigest()
            return digest
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=10)


def main():
    def interrupted(_signum, _frame):
        raise KeyboardInterrupt

    signal.signal(signal.SIGTERM, interrupted)
    parser = argparse.ArgumentParser(description=__doc__)
    for name in (
        "runtime-parent",
        "docker-socket",
        "bin-dir",
        "test-binary",
        "age-binary",
        "recipient",
        "ssh-identity",
        "known-hosts",
        "target",
        "remote-helper",
        "remote-identity",
        "remote-wrong-identity",
    ):
        parser.add_argument("--" + name, required=True)
    args = parser.parse_args()
    for name in ("runtime_parent", "bin_dir"):
        setattr(args, name, required_path(getattr(args, name), directory=True))
    for name in (
        "test_binary",
        "age_binary",
        "recipient",
        "ssh_identity",
        "known_hosts",
    ):
        setattr(args, name, required_path(getattr(args, name)))
    args.python = required_path("/usr/bin/python3.14")
    info = args.runtime_parent.lstat()
    if info.st_uid != os.getuid() or stat.S_IMODE(info.st_mode) != 0o700:
        raise ValueError("runtime parent must be owner-only")
    for name in ("auth-server", "share-server", "share-cli"):
        required_path(str(args.bin_dir / name))
    socket_path = Path(args.docker_socket)
    if not socket_path.is_absolute():
        raise ValueError("absolute Docker socket required")
    socket_path = socket_path.resolve(strict=True)
    if not stat.S_ISSOCK(socket_path.stat().st_mode):
        raise ValueError("local Docker socket required")
    args.docker_host = "unix://" + str(socket_path)
    daemon = run(
        ["docker", "--host", args.docker_host, "info", "--format", "{{.ID}}"],
        capture_output=True,
        text=True,
    )
    if daemon.returncode or not daemon.stdout.strip():
        raise RuntimeError("Docker daemon identity is unavailable")
    args.daemon_id = daemon.stdout.strip()
    os.umask(0o077)
    shared = Path(
        tempfile.mkdtemp(prefix="linchpin-360-driver-", dir=args.runtime_parent)
    )
    print("Synthetic evidence root (may contain plaintext):", shared, flush=True)
    shutil.copyfile(args.recipient, shared / "recipient.pub")
    journal = shared / "journal"
    journal.mkdir(mode=0o700)

    def digest(path):
        with path.open("rb") as stream:
            return hashlib.file_digest(stream, "sha256").hexdigest()

    inputs = {
        name: digest(args.bin_dir / name)
        for name in ("auth-server", "share-server", "share-cli")
    }
    test_digest, helper_digest = digest(args.test_binary), digest(args.age_binary)
    normal = run_phase(shared, "normal", journal, args)
    interrupted = run_phase(shared, "interrupt", journal, args)
    if (
        inputs != {name: digest(args.bin_dir / name) for name in inputs}
        or test_digest != digest(args.test_binary)
        or helper_digest != digest(args.age_binary)
    ):
        raise RuntimeError("fixture binaries changed during the rehearsal")

    evidence = {
        "synthetic_only": True,
        "base_image": BASE,
        "rollback_archive_sha256": normal,
        "interrupted_archive_sha256": interrupted,
        "interrupted_exit": 73,
        "restart_observation": "interrupted; replay fenced",
        "binary_sha256": inputs,
        "test_binary_sha256": test_digest,
        "age_helper_sha256": helper_digest,
    }
    with (shared / "evidence.json").open("x") as output:
        json.dump(evidence, output, sort_keys=True, indent=2)
        output.write("\n")
        output.flush()
        os.fsync(output.fileno())
    directory_fd = os.open(shared, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(directory_fd)
    finally:
        os.close(directory_fd)
    print("Synthetic driver rollback archive SHA256:", normal)
    print("Interrupted attempt archive SHA256:", interrupted)
    print("Retained synthetic evidence root:", shared)


if __name__ == "__main__":
    main()
