import argparse
import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent.parent / "dev-setup.py"
_SPEC = importlib.util.spec_from_file_location("dev_setup", SCRIPT)
dev_setup = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(dev_setup)


class DevSetupTests(unittest.TestCase):
    def test_staff_host_keeps_the_port_and_splits_the_name(self):
        self.assertEqual(dev_setup.parse_host("a.b.ts.net:8460"), ("a.b.ts.net:8460", "a.b.ts.net"))
        self.assertEqual(dev_setup.parse_host("a.b.ts.net"), ("a.b.ts.net", "a.b.ts.net"))
        # Browsers leave out port 443, so an origin with it never matches.
        for bad in ("a.b.ts.net:443", "A.b.ts.net", "https://a.b.ts.net", "localhost", "a.b.ts.net\nX=1", "a.b.ts.net/"):
            with self.assertRaises(argparse.ArgumentTypeError, msg=bad):
                dev_setup.parse_host(bad)

    def test_app_and_plugin_service_agree_with_the_synthetic_receipt(self):
        receipts = json.loads(dev_setup.FIXTURE.read_text())
        plugins = dev_setup.plugins_config("a.b.ts.net", "lpa_x", "lps_x", receipts)
        app = dev_setup.app_config("a.b.ts.net:8460", "lpa_x", "lps_ai")
        self.assertEqual(app["plugins"]["origin"], f"http://{plugins['listen']}")
        self.assertEqual(app["expected_hostname"], "a.b.ts.net:8460")
        self.assertEqual(app["assistant"]["management"]["installation_id"], "lps_ai")
        self.assertIn(receipts["first"].split(".")[1], plugins["receipt_keys"])
        self.assertEqual(plugins["backends"]["firm.canlii"]["destination"], "https://a.b.ts.net:8444/v2/action")

    def test_draft_app_and_plugin_service_agree(self):
        receipts = json.loads(dev_setup.FIXTURE.read_text())
        plugins = dev_setup.plugins_config("a.b.ts.net", "lpa_x", "lps_x", receipts)
        app = dev_setup.app_config("a.b.ts.net:8460", "lpa_x", "lps_ai")
        draft = dev_setup.draft_config("lpa_x", "lps_y")
        self.assertEqual(app["draft"]["origin"], f"http://{draft['listen']}")
        self.assertEqual(draft["plugins_origin"], f"http://{plugins['listen']}")
        # The plugin service refuses one receipt file for both modules.
        self.assertNotEqual(plugins["receipt_file"], plugins["draft"]["receipt_file"])
        overlay = (SCRIPT.parent / "compose.dev.yaml").read_text()
        self.assertIn(f"</dev/tcp/127.0.0.1/{draft['listen'].rsplit(':', 1)[1]}", overlay)

    def test_an_existing_folder_is_not_changed(self):
        with tempfile.TemporaryDirectory() as folder:
            (Path(folder) / "keep").write_text("mine")
            result = subprocess.run(
                [sys.executable, str(SCRIPT), folder, "--project", "x", "--staff-host", "a.b.ts.net",
                 "--auth-port", "1", "--app-port", "2", "--mail-port", "3"], capture_output=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual([p.name for p in Path(folder).iterdir()], ["keep"])

    def test_live_canlii_calls_stay_blocked(self):
        overlay = (SCRIPT.parent / "compose.dev.yaml").read_text()
        self.assertIn('- "api.canlii.org:127.0.0.1"', overlay)

    def test_the_plain_canlii_key_is_in_memory_only(self):
        overlay = (SCRIPT.parent / "compose.dev.yaml").read_text()
        self.assertNotIn("./canlii-key", overlay)
        self.assertIn("      type: tmpfs\n", overlay)
        self.assertNotIn("canlii-key", dev_setup.FOLDERS)


if __name__ == "__main__":
    unittest.main()
