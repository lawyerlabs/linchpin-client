"""Run setup.sh with synthetic docker and ip commands. Set SETUP_SHELL to use another shell than sh."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "setup.sh"
SHELL = os.environ.get("SETUP_SHELL", "sh")
ENVIRONMENT = """# A comment with RUN_UID=5 stays.
COMPOSE_PROJECT_NAME=linchpin-test
RUN_UID=4242
RUN_GID=4242
LINCHPIN_LICENCE_KEYS=lp2-a:synthetic key & \\1 "$HOME"
"""
DOCKER = """#!/bin/sh
echo "$*" >>"$FAKE/calls"
case "$*" in
info*) [ ! -f "$FAKE/info" ] || { cat "$FAKE/info" >&2; exit 1; } ;;
"compose version"*) cat "$FAKE/version" ;;
"network ls"*"project=linchpin-test") cat "$FAKE/project" ;;
"network ls"*) echo a; echo b ;;
"network inspect"*) cat "$FAKE/networks" ;;
"compose run"*) exit "$(cat "$FAKE/init")" ;;
esac
"""


class SetupScriptTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        self.stack, self.fake, self.bin = root / "my linchpin folder", root / "fake", root / "bin"
        for folder in (self.stack, self.fake, self.bin):
            folder.mkdir()
        shutil.copy(SCRIPT, self.stack)
        self.env = self.stack / ".env"
        self.env.write_text(ENVIRONMENT)
        self.env.chmod(0o640)
        self.command("docker", DOCKER)
        self.command("ip", '#!/bin/sh\ncat "$FAKE/routes"\n')
        for name, text in {"calls": "", "version": "2.24.4", "project": "", "networks": "172.17.0.0/16\n\nfd00::/64\n",
                           "routes": "default via 192.0.2.1 dev eth0\n", "init": "0"}.items():
            (self.fake / name).write_text(text)

    def command(self, name, text):
        (self.bin / name).write_text(text)
        (self.bin / name).chmod(0o755)

    def run_script(self, path=None, **environment):
        # From another folder, because a person can start the script with its full path.
        result = subprocess.run([SHELL, str(self.stack / "setup.sh")], cwd=self.fake, capture_output=True, text=True,
                                env={"PATH": path or f"{self.bin}:{os.environ['PATH']}", "FAKE": str(self.fake), **environment})
        self.assertNotIn("synthetic key", result.stdout + result.stderr)
        return result

    def settings(self):
        return dict(line.split("=", 1) for line in self.env.read_text().splitlines() if not line.startswith("#"))

    def range_for(self, networks="", routes="", setting=None):
        """The range that a new installation gets."""
        self.env.write_text(ENVIRONMENT + (f"SHARE_NETWORK={setting}\n" if setting else ""))
        (self.fake / "networks").write_text(networks)
        (self.fake / "routes").write_text(routes)
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        return self.settings()["SHARE_NETWORK"]

    def calls(self):
        return [call for call in (self.fake / "calls").read_text().splitlines() if call.startswith(("compose run", "compose up"))]

    def test_a_new_installation_is_set_up_and_then_started(self):
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual([call.split()[1] for call in self.calls()], ["run", "up"])
        settings = self.settings()
        self.assertEqual((settings["RUN_UID"], settings["RUN_GID"]), (str(os.getuid()), str(os.getgid())))

    def test_only_three_lines_of_the_settings_change(self):
        self.run_script()
        own = ("RUN_UID=", "RUN_GID=", "SHARE_NETWORK=")
        kept = [line for line in ENVIRONMENT.splitlines() if not line.startswith(own)]
        after = self.env.read_text().splitlines()
        self.assertEqual([line for line in after if not line.startswith(own)], kept)
        self.assertEqual(len(after), len(kept) + 3)
        self.assertEqual(self.env.stat().st_mode & 0o777, 0o640)
        self.assertEqual({path.name for path in self.stack.iterdir()}, {"setup.sh", ".env", "data", "backups"})

    def test_an_occupied_range_is_not_used(self):
        usual = self.range_for()
        inside = usual + ".8/29"
        wider = usual.rsplit(".", 1)[0] + ".0.0/16"
        for occupied in (inside, wider):
            for source in ({"networks": f"172.17.0.0/16\n{occupied}\n"}, {"routes": f"{occupied} dev eth1 scope link\n"}):
                with self.subTest(source):
                    self.assertNotEqual(self.range_for(**source), usual)
        # A network that starts with the same text is not the same network.
        self.assertEqual(self.range_for(networks=usual + "0.0/24\n"), usual)

    def test_a_network_that_has_all_usual_ranges_moves_the_range_out_of_it(self):
        for source in ({"networks": "10.0.0.0/8\n"}, {"routes": "unreachable 10.0.0.0/8 dev lo\n"}):
            with self.subTest(source):
                self.assertFalse(self.range_for(**source).startswith("10."))

    def test_a_default_route_does_not_occupy_each_range(self):
        usual = self.range_for()
        self.assertEqual(self.range_for(routes="0.0.0.0/1 via 192.0.2.1 dev tun0\n128.0.0.0/1 via 192.0.2.1 dev tun0\n"), usual)

    def test_a_free_range_of_the_person_stays(self):
        self.assertEqual(self.range_for(setting="10.77.5"), "10.77.5")
        self.assertNotEqual(self.range_for(setting="10.77.5", networks="10.77.0.0/16\n"), "10.77.5")

    def test_no_free_range_stops_before_a_change(self):
        (self.fake / "networks").write_text("10.0.0.0/8\n172.16.0.0/12\n192.168.0.0/16\n")
        result = self.run_script()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("no free network range", result.stderr)
        self.assertEqual((self.env.read_text(), self.calls()), (ENVIRONMENT, []))

    def test_an_installation_with_data_or_networks_keeps_its_range(self):
        def data():
            (self.stack / "data/auth-config").mkdir(parents=True)
            (self.stack / "data/auth-config/auth.json").write_text("{}")

        def networks():
            shutil.rmtree(self.stack / "data")
            (self.fake / "project").write_text("a\n")
        text = ENVIRONMENT + "SHARE_NETWORK=10.77.5\n"
        (self.fake / "networks").write_text("10.77.5.0/29\n")
        for prepare in (data, networks):
            with self.subTest(prepare.__name__):
                prepare()
                for before in (text, ENVIRONMENT):
                    self.env.write_text(before)
                    self.assertEqual(self.run_script().returncode, 0)
                    # An absent line also stays absent. The stack uses the usual range then.
                    self.assertEqual(self.settings().get("SHARE_NETWORK"), "10.77.5" if before == text else None)
                    self.assertEqual(self.settings()["RUN_UID"], str(os.getuid()))

    def test_a_folder_that_is_not_readable_counts_as_data(self):
        folder = self.stack / "data/tailnet-state"
        folder.mkdir(parents=True)
        folder.chmod(0)
        self.addCleanup(folder.chmod, 0o700)
        self.assertEqual(self.run_script().returncode, 0)
        self.assertNotIn("SHARE_NETWORK", self.settings())

    def test_a_second_run_changes_nothing(self):
        self.run_script()
        (self.stack / "data/file").write_text("data")
        before = self.env.read_text()
        (self.fake / "networks").write_text("10.0.0.0/8\n")
        self.assertEqual(self.run_script().returncode, 0)
        self.assertEqual(self.env.read_text(), before)

    def test_a_failed_setup_does_not_start_linchpin(self):
        (self.fake / "init").write_text("1")
        result = self.run_script()
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual([call.split()[1] for call in self.calls()], ["run"])
        self.assertIn("did not start Linchpin", result.stderr)

    def test_a_problem_with_docker_stops_before_a_change(self):
        def refused():
            (self.fake / "info").write_text("permission denied while trying to connect")

        def silent():
            (self.fake / "info").write_text("Cannot connect to the Docker daemon")

        def old():
            (self.fake / "info").unlink()
            (self.fake / "version").write_text("v2.24.3-desktop.1")
        for prepare, message in ((refused, "asks for permission"), (silent, "Start Docker"), (old, "too old")):
            with self.subTest(prepare.__name__):
                prepare()
                result = self.run_script()
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(message, result.stderr)
                self.assertEqual((self.env.read_text(), self.calls()), (ENVIRONMENT, []))

    def test_no_docker_command_gets_a_clear_message(self):
        tools = self.fake / "tools"
        tools.mkdir()
        for name in ("sh", "id", "ls", "awk", "dirname", SHELL):
            if not (tools / name).exists():
                (tools / name).symlink_to(shutil.which(name))
        result = self.run_script(path=str(tools))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Docker is not installed", result.stderr)

    def test_the_script_works_without_the_ip_command(self):
        self.command("ip", "#!/bin/sh\nexit 127\n")
        self.assertEqual(self.run_script().returncode, 0)
        self.assertIn("SHARE_NETWORK", self.settings())

    def test_root_is_refused(self):
        self.command("id", "#!/bin/sh\necho 0\n")
        result = self.run_script()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("sudo", result.stderr)
        self.assertEqual((self.env.read_text(), self.calls()), (ENVIRONMENT, []))


if __name__ == "__main__":
    unittest.main()
