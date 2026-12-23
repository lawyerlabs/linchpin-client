import importlib.util
import tempfile
import unittest
from pathlib import Path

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


if __name__ == "__main__":
    unittest.main()
