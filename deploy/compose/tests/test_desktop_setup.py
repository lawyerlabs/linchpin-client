import importlib.util
import json
import tempfile
import unittest
from pathlib import Path
from unittest import mock

_SPEC = importlib.util.spec_from_file_location(
    "desktop_setup", Path(__file__).resolve().parent.parent / "desktop-setup.py")
desktop_setup = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(desktop_setup)


class PrepareTlsGuardTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        root = Path(self._tmp.name)
        self._saved = (desktop_setup.AUTH, desktop_setup.APP, desktop_setup.SETUP)
        desktop_setup.AUTH = root / "auth"
        desktop_setup.APP = root / "app"
        desktop_setup.SETUP = root / "setup"
        for directory in (desktop_setup.AUTH, desktop_setup.APP, desktop_setup.SETUP):
            directory.mkdir(parents=True)

    def tearDown(self):
        desktop_setup.AUTH, desktop_setup.APP, desktop_setup.SETUP = self._saved
        self._tmp.cleanup()

    def test_existing_ca_is_not_overwritten(self):
        ca = desktop_setup.AUTH / "ca.pem"
        ca.write_text("existing-ca")
        with self.assertRaises(SystemExit) as caught:
            desktop_setup.prepare_tls()
        self.assertIn("Existing TLS file", str(caught.exception))
        self.assertEqual(ca.read_text(), "existing-ca")

    def test_partial_tls_in_app_dir_refuses(self):
        (desktop_setup.APP / "ca.pem").write_text("existing-ca")
        with self.assertRaises(SystemExit):
            desktop_setup.prepare_tls()

    def test_partial_key_refuses(self):
        (desktop_setup.AUTH / "auth-key.pem").write_text("existing-key")
        with self.assertRaises(SystemExit):
            desktop_setup.prepare_tls()


    def test_a_retry_keeps_a_complete_set(self):
        for path in (desktop_setup.AUTH / "ca.pem", desktop_setup.AUTH / "auth-key.pem",
                     desktop_setup.AUTH / "auth-cert.pem", desktop_setup.APP / "ca.pem"):
            path.write_text("existing")
        desktop_setup.prepare_tls()
        self.assertEqual((desktop_setup.AUTH / "auth-key.pem").read_text(), "existing")


class EmailSettingTests(unittest.TestCase):
    HOST = "node.example.ts.net"
    SMTP = {"host": "smtp.example.invalid", "port": 587, "tls": "starttls", "from": "auth@example.invalid"}

    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        root = Path(self._tmp.name)
        for name in ("AUTH", "APP", "SETUP"):
            directory = root / name
            directory.mkdir()
            patch = mock.patch.object(desktop_setup, name, directory)
            patch.start()
            self.addCleanup(patch.stop)
        (desktop_setup.APP / "auth-installation-id").write_text("lpa_test")
        for target in (mock.patch.object(desktop_setup, "prepare_tls"),
                       mock.patch.object(desktop_setup.subprocess, "run", side_effect=self.run_command)):
            target.start()
            self.addCleanup(target.stop)
        self.configured_at_bootstrap = None

    def run_command(self, command, **_):
        if "/instance/bootstrap.sh" in command:
            self.configured_at_bootstrap = (desktop_setup.AUTH / "auth.json").exists()

    def configure(self, **settings):
        desktop_setup.configure({"hostname": self.HOST, **settings})
        return json.loads((desktop_setup.AUTH / "auth.json").read_text())["email_delivery"]

    def test_missing_relay_is_refused_unless_email_is_off(self):
        with self.assertRaises(SystemExit):
            self.configure()
        self.assertEqual(self.configure(email="disabled"), "disabled")

    def test_a_relay_can_be_added_later_but_never_replaced(self):
        self.configure(email="disabled")
        self.assertEqual(self.configure(), "disabled")
        self.assertEqual(self.configure(smtp=self.SMTP), {"smtp": self.SMTP})
        self.assertEqual(self.configure(smtp={**self.SMTP, "host": "other.invalid"}), {"smtp": self.SMTP})
        self.assertEqual(self.configure(email="disabled"), {"smtp": self.SMTP})

    def test_an_earlier_stack_gets_a_sign_in_limit_for_each_device(self):
        self.configure(email="disabled")
        path = desktop_setup.AUTH / "auth.json"
        created = json.loads(path.read_text())
        self.assertEqual(created["staff_proxy"], "tailscale_serve")
        path.write_text(json.dumps({key: value for key, value in created.items() if key != "staff_proxy"}))
        self.configure()
        self.assertEqual(json.loads(path.read_text()), created)

    def test_auth_gets_its_configuration_only_after_the_store_exists(self):
        self.configure(email="disabled")
        self.assertIs(self.configured_at_bootstrap, False)


    def test_firm_details_have_a_store_in_new_and_earlier_stacks(self):
        app_config = desktop_setup.APP / "app.json"
        self.configure(email="disabled")
        created = json.loads(app_config.read_text())
        self.assertEqual(created["sign"]["state_dir"], "/instance/app-state")
        earlier = {key: value for key, value in created.items() if key != "sign"}
        app_config.write_text(json.dumps({**earlier, "listen": "127.0.0.1:7001"}))
        self.configure()
        self.assertEqual(json.loads(app_config.read_text()), {**created, "listen": "127.0.0.1:7001"})
        custom = {**created, "sign": {"module_dir": "/m", "state_dir": "/s"}}
        app_config.write_text(json.dumps(custom))
        self.configure()
        self.assertEqual(json.loads(app_config.read_text()), custom)


class PromptTests(unittest.TestCase):
    def ask_mail(self, *answers):
        with mock.patch("builtins.input", side_effect=answers), mock.patch("builtins.print"), \
             mock.patch.object(desktop_setup.getpass, "getpass", return_value='p@ss"w\\ord') as password:
            return desktop_setup.ask_mail(), password.called

    def test_no_mail_server_turns_email_off(self):
        self.assertEqual(self.ask_mail(""), ({"email": "disabled"}, False))

    def test_the_mail_password_is_read_without_echo(self):
        settings, hidden = self.ask_mail(
            "y", "smtp.example.invalid", "not-a-port", "", "auth@example.invalid", "auth")
        self.assertTrue(hidden)
        self.assertEqual(settings["smtp"], {
            "host": "smtp.example.invalid", "port": 587, "tls": "starttls",
            "from": "auth@example.invalid", "username": "auth", "password": 'p@ss"w\\ord'})

    def test_waits_until_the_device_has_https(self):
        answers = [None, {"BackendState": "NeedsLogin", "AuthURL": "https://login.example.invalid/a"},
                   {"BackendState": "Running", "CertDomains": None},
                   {"BackendState": "Running", "CertDomains": ["node.example.ts.net"]}]
        with mock.patch.object(desktop_setup, "tailnet_status", side_effect=answers), \
             mock.patch.object(desktop_setup.time, "sleep"), mock.patch("builtins.print") as shown:
            self.assertEqual(desktop_setup.wait_for_tailnet(), "node.example.ts.net")
        self.assertIn("https://login.example.invalid/a", str(shown.mock_calls))


class StartHereTests(unittest.TestCase):
    def test_a_person_can_type_each_command(self):
        text = (Path(__file__).parents[1] / "pilot-start-here.txt").read_text()
        commands = [line.split() for line in text.splitlines() if line.startswith(" " * 7)]
        self.assertTrue(commands)
        for command in commands:
            self.assertIn(command[0], ("docker", "gh"))


if __name__ == "__main__":
    unittest.main()
