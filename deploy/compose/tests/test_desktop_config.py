import importlib.util
import io
import json
import sys
import unittest
from pathlib import Path
from unittest import mock

_SPEC = importlib.util.spec_from_file_location(
    "desktop_config", Path(__file__).resolve().parent.parent / "desktop-config.py")
desktop_config = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(desktop_config)


class BuildConfigTests(unittest.TestCase):
    def test_escapes_special_characters(self):
        config = desktop_config.build_config(
            'node"with\\quote.ts.net',
            'Admin "Q" \\ name',
            "admin@example.invalid",
            {"host": "smtp.example.invalid", "port": 587, "tls": "starttls",
             "from": "auth@example.invalid", "username": "auth",
             "password": 'p@ss"w\\ord\nline'},
        )
        round_tripped = json.loads(json.dumps(config))
        self.assertEqual(round_tripped["hostname"], 'node"with\\quote.ts.net')
        self.assertEqual(round_tripped["smtp"]["password"], 'p@ss"w\\ord\nline')

    def test_omits_blank_admin_and_smtp(self):
        config = desktop_config.build_config("node.ts.net", "", "", None)
        self.assertEqual(config, {"hostname": "node.ts.net"})

    def test_main_prompts_on_tty_and_pipes_json_only(self):
        answers = iter([
            "staff-node.ts.net", "First Admin", "admin@example.invalid",
            "smtp.example.invalid", "587", "auth@example.invalid", "auth",
        ])
        with mock.patch.object(desktop_config, "prompt", side_effect=lambda _: next(answers)), \
             mock.patch.object(desktop_config, "read_password", return_value="s3cr3t"), \
             mock.patch.object(sys, "stdout", new_callable=io.StringIO) as out:
            desktop_config.main()
        parsed = json.loads(out.getvalue())
        self.assertEqual(parsed["smtp"]["password"], "s3cr3t")
        self.assertEqual(parsed["admin_name"], "First Admin")

    def test_email_off_needs_an_explicit_yes(self):
        for answer, expected in (("y", "disabled"), ("", None)):
            answers = iter(["node.ts.net", "Admin", "admin@example.invalid", "", answer])
            with mock.patch.object(desktop_config, "prompt", side_effect=lambda _: next(answers)), \
                 mock.patch.object(sys, "stdout", new_callable=io.StringIO) as out:
                desktop_config.main()
            self.assertEqual(json.loads(out.getvalue()).get("email"), expected)

    def test_main_requires_hostname(self):
        with mock.patch.object(desktop_config, "prompt", return_value=""):
            with self.assertRaises(SystemExit):
                desktop_config.main()

    def test_main_rejects_bad_port(self):
        answers = iter(["node.ts.net", "", "", "smtp.example.invalid", "not-a-port"])
        with mock.patch.object(desktop_config, "prompt", side_effect=lambda _: next(answers)):
            with self.assertRaises(SystemExit):
                desktop_config.main()


if __name__ == "__main__":
    unittest.main()
