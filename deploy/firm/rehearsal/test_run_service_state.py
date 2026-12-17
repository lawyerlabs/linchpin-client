import subprocess
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import MagicMock, patch

import run_service_state as launcher


class LauncherTests(unittest.TestCase):
    def test_unknown_container_is_never_removed_by_guess(self):
        with tempfile.TemporaryDirectory() as directory:
            cid = Path(directory) / "container.cid"
            cid.write_text("a" * 64)
            daemon = subprocess.CompletedProcess(
                [], 0, stdout="fixture-daemon\n", stderr=""
            )
            mismatch = subprocess.CompletedProcess(
                [], 0, stdout="other-owner\n", stderr=""
            )
            args = SimpleNamespace(
                docker_host="unix:///synthetic/docker.sock", daemon_id="fixture-daemon"
            )
            with patch.object(launcher, "run", side_effect=[daemon, mismatch]) as run:
                with self.assertRaises(launcher.ContainerUncertain):
                    launcher.stop_container(cid, "our-owner", args)
                self.assertEqual(run.call_count, 2)

    def test_changed_daemon_is_not_used_for_cleanup(self):
        with tempfile.TemporaryDirectory() as directory:
            cid = Path(directory) / "container.cid"
            cid.write_text("a" * 64)
            other = subprocess.CompletedProcess(
                [], 0, stdout="different-daemon\n", stderr=""
            )
            args = SimpleNamespace(
                docker_host="unix:///synthetic/docker.sock", daemon_id="fixture-daemon"
            )
            with patch.object(launcher, "run", return_value=other) as run:
                with self.assertRaises(launcher.ContainerUncertain):
                    launcher.stop_container(cid, "our-owner", args)
                self.assertEqual(run.call_count, 1)

    def test_uncertain_container_status_preserves_fixture_state(self):
        args = SimpleNamespace(
            target="root@example.invalid",
            ssh_identity=Path("/synthetic/identity"),
            known_hosts=Path("/synthetic/known-hosts"),
            remote_helper="/synthetic/helper",
            remote_identity="/synthetic/key",
            remote_wrong_identity="/synthetic/wrong",
        )
        process = MagicMock()
        process.stdout.readline.return_value = "relay ready\n"
        process.poll.return_value = 0
        context = MagicMock()
        context.__enter__.return_value = process
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)

            def uncertain(*_args):
                (root / "normal" / "sentinel").write_text("retained")
                raise launcher.ContainerUncertain("unknown")

            with (
                patch.object(launcher.subprocess, "Popen", return_value=context),
                patch.object(
                    launcher.select, "select", return_value=([process.stdout], [], [])
                ),
                patch.object(
                    launcher,
                    "invoke_container",
                    side_effect=uncertain,
                ),
                self.assertRaises(launcher.ContainerUncertain),
            ):
                launcher.run_phase(root, "normal", root / "journal", args)
            self.assertEqual((root / "normal" / "sentinel").read_text(), "retained")


if __name__ == "__main__":
    unittest.main()
