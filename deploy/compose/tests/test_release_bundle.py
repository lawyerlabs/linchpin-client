"""Check the packager and fail-closed installer without touching Docker state."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest

COMPOSE = Path(__file__).resolve().parent.parent


class ReleaseBundle(unittest.TestCase):
    def test_bundle_contains_pinned_compose_and_no_build_context(self):
        with tempfile.TemporaryDirectory() as temp:
            work = Path(temp)
            manifest = work / "manifest.json"
            envelope = work / "envelope.json"
            output = work / "release.tar.gz"
            raw = json.dumps({"schema": 5, "recovery_guard": True, "release_id": "v0.1.0"})
            manifest.write_text(raw)
            envelope.write_text('{\n  "manifest": ' + raw + ',\n  "signature": "stub"\n}')
            # This test stubs the binary only. The signed rehearsal exercises its real verifier.
            command = [sys.executable, COMPOSE / "make-release-bundle.py", "/bin/true",
                       manifest, envelope, output, "--rehearsal"]
            subprocess.run(command, check=True)
            with tarfile.open(output) as archive:
                prefix = "linchpin-v0.1.0-linux-x86_64-rehearsal/"
                names = [name.removeprefix(prefix) for name in archive.getnames()]
                self.assertFalse(any(name.endswith(("Dockerfile", "compose.build.yaml")) for name in names))
                self.assertNotIn(b"compose.build.yaml", archive.extractfile(prefix + ".env").read())
                self.assertEqual(archive.extractfile(prefix + "release.json").read(), envelope.read_bytes())
                self.assertTrue(archive.getmember(prefix + "linchpin-stack").mode & 0o111)
                for name in ("data/app-packages", "data/app-downloads", "data/app-status"):
                    directory = archive.getmember(prefix + name)
                    self.assertTrue(directory.isdir())
                    self.assertFalse(directory.mode & 0o077)
                for filename in ("compose.yaml", "compose.desktop.yaml"):
                    body = archive.extractfile(prefix + filename).read()
                    official = [line for line in body.splitlines() if b"image: " in line and b"${" not in line]
                    self.assertTrue(official)
                    for line in official:
                        self.assertRegex(line, rb"@sha256:[a-f0-9]{64}$")
            output.unlink()
            manifest.write_text(raw.replace("v0.1.0", "v0.1.1"))
            failure = subprocess.run(command, capture_output=True, text=True)
            self.assertIn("exact attested manifest", failure.stderr)
            self.assertFalse(output.exists())

    def test_refuses_guarded_bundle_without_signed_guard(self):
        with tempfile.TemporaryDirectory() as temp:
            work = Path(temp)
            manifest, envelope, output = (work / name for name in ("manifest.json", "envelope.json", "bundle.tar.gz"))
            for fields in ({}, {"recovery_guard": False}, {"recovery_guard": "true"}):
                raw = json.dumps({"schema": 5, "release_id": "v0.1.1", **fields})
                manifest.write_text(raw)
                envelope.write_text('{\n  "manifest": ' + raw + ',\n  "signature": "stub"\n}')
                failure = subprocess.run([sys.executable, COMPOSE / "make-release-bundle.py", "/bin/true",
                                          manifest, envelope, output, "--rehearsal"], capture_output=True, text=True)
                self.assertNotEqual(failure.returncode, 0)
                self.assertIn("the release manifest must require the recovery guard", failure.stderr)
                self.assertFalse(output.exists())

    @unittest.skipIf(os.getuid() == 0, "signed setup intentionally refuses root")
    def test_setup_refuses_unsigned_entry_and_classic_store(self):
        with tempfile.TemporaryDirectory() as temp:
            work = Path(temp)
            (work / "setup.sh").write_bytes((COMPOSE / "setup.sh").read_bytes())
            (work / "release.json").touch()
            (work / ".env").write_text("COMPOSE_PROJECT_NAME=linchpin-staff\n")
            tool = work / "linchpin-stack"
            tool.write_text("#!/bin/sh\nexit 0\n")
            tool.chmod(0o755)
            uname = work / "uname"
            uname.write_text("""#!/bin/sh
case "$1" in
    -s) echo Linux ;;
    -m) echo x86_64 ;;
    *) exit 99 ;;
esac
""")
            uname.chmod(0o755)
            docker = work / "docker"
            docker.write_text("""#!/bin/sh
case "$*" in
    info) exit 0 ;;
    "compose version --short") echo 2.24.4 ;;
    "version --format"*) echo 29.0.0 ;;
    "info --format"*) echo "${DRIVER:-classic}" ;;
    "ps --all --quiet"*) echo 0123abcd ;;
    "inspect --format"*) echo /another/installation ;;
    *) exit 99 ;;
esac
""")
            docker.chmod(0o755)
            env = {"PATH": f"{work}:{os.environ['PATH']}"}
            for args, message in (([], "--signed RELEASE_NAME"), (["--signed", "v0.1.0"], "containerd image store")):
                result = subprocess.run(["sh", work / "setup.sh", *args], env=env, text=True, capture_output=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(message, result.stderr)
                self.assertFalse((work / "data").exists())
            env["DRIVER"] = "io.containerd.snapshotter.v1"
            result = subprocess.run(["sh", work / "setup.sh", "--signed", "v0.1.0"], env=env, text=True, capture_output=True)
            self.assertIn("belongs to another folder", result.stderr)
            self.assertFalse((work / "data").exists())


if __name__ == "__main__":
    unittest.main()
