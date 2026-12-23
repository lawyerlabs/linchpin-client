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
        for target in (mock.patch.object(desktop_setup, "prepare_tls"), mock.patch.object(desktop_setup.subprocess, "run")):
            target.start()
            self.addCleanup(target.stop)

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


if __name__ == "__main__":
    unittest.main()
