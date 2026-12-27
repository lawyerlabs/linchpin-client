"""Run: python3 -m unittest discover -s deploy/linux/tests"""

import importlib.util
import json
import os
from pathlib import Path
import pwd
import tempfile
import unittest
from unittest import mock

_SPEC = importlib.util.spec_from_file_location("mail_setting", Path(__file__).resolve().parents[1] / "mail-setting.py")
mail_setting = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(mail_setting)


class MailSettingTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.config, self.folder = Path(directory.name) / "etc", Path(directory.name) / "mail"
        for folder in (self.config, self.folder):
            folder.mkdir()
        self.setting = mail_setting.Setting(self.folder, pwd.getpwuid(os.getuid()))
        self.check = mock.Mock()

    def smtp(self, host="smtp.example.invalid", password="secret", name="smtp-password"):
        (self.config / name).write_text(password)
        return {"smtp": {"host": host, "port": 587, "tls": "starttls", "from": "auth@example.invalid",
                         "username": "u", "password_file": str(self.config / name)}}

    def earlier(self, auth, sign=None):
        for path in self.folder.iterdir():
            path.unlink()
        (self.config / "auth.json").write_text(json.dumps({"rp_id": "x", "email_delivery": auth}))
        app = {"listen": "y", **({"sign": {"module_dir": "/m", "mail": sign}} if sign else {})}
        (self.config / "linchpin-app.json").write_text(json.dumps(app))

    def move(self, answer=None):
        mail_setting.move(self.config, self.setting, self.check, answer)

    def read(self, name):
        return json.loads((self.config / name).read_text())

    def in_use(self, name):
        """The server and the password that a service reads if it starts now."""
        value = self.read(name)
        if "mail_file" in value:
            self.assertNotIn("email_delivery", value)
            self.assertNotIn("mail", value.get("sign", {}))
            mail = json.loads(Path(value["mail_file"]).read_text())
        else:
            mail = value["email_delivery"] if name == "auth.json" else value["sign"]["mail"]
        return mail["smtp"]["host"], Path(mail["smtp"]["password_file"]).read_text()

    def assert_moved(self, host="smtp.example.invalid", password="secret"):
        self.assertEqual([self.in_use(name) for name in ("auth.json", "linchpin-app.json")], [(host, password)] * 2)
        self.assertEqual(self.read("auth.json"), {"rp_id": "x", "mail_file": str(self.folder / "mail.json")})
        self.assertFalse((self.config / "smtp-password").exists())
        self.assertEqual([path.stat().st_mode & 0o777 for path in self.folder.iterdir()], [0o600] * 2)

    def test_an_earlier_installation_moves_once(self):
        self.earlier(self.smtp())
        (self.config / "linchpin-app.json").chmod(0o640)
        self.move()
        self.assert_moved()
        self.assertEqual((self.config / "linchpin-app.json").stat().st_mode & 0o777, 0o640)
        before = {path: path.stat().st_ino for folder in (self.config, self.folder) for path in folder.iterdir()}
        self.move()
        self.assertEqual({path: path.stat().st_ino for path in before}, before)

    def test_a_person_selects_one_of_two_different_settings(self):
        for answer, host, password in (("auth", "smtp.example.invalid", "secret"), ("sign", "sign.invalid", "other")):
            self.earlier(self.smtp(), self.smtp("sign.invalid", "other", "of-the-operator"))
            with mock.patch("sys.stdin.isatty", return_value=False, create=True), mock.patch("builtins.print") as shown:
                with self.assertRaises(SystemExit):
                    self.move()
            self.assertIn("sign.invalid", str(shown.mock_calls))
            self.assertNotIn("other", str(shown.mock_calls))
            self.assertEqual(list(self.folder.iterdir()), [])
            self.move(answer)
            self.assert_moved(host, password)
            self.assertTrue((self.config / "of-the-operator").exists())

    def test_a_refused_setting_stays_out(self):
        self.setting.save(self.smtp())
        kept = {path.name: path.read_text() for path in self.folder.iterdir()}
        refuse = mock.Mock(side_effect=SystemExit)
        with self.assertRaises(SystemExit):
            self.setting.save(self.smtp("bad.invalid", "new"), refuse)
        self.assertEqual({path.name: path.read_text() for path in self.folder.iterdir() if path.name in kept}, kept)
        self.assertEqual(len(list(self.folder.glob("smtp-password-*"))), 1)

    def test_a_setting_without_a_password_moves(self):
        for mail in ("disabled", {"executable": "/usr/sbin/sendmail"}):
            self.earlier(mail)
            self.move()
            self.assertEqual(json.loads((self.folder / "mail.json").read_text()), mail)

    def test_an_interrupted_move_leaves_each_service_with_a_setting_that_works(self):
        complete, stops = False, 0
        while not complete:
            mail = self.smtp()
            self.earlier(mail, mail)
            calls = 0

            def stop(original):
                def change(*arguments, **options):
                    nonlocal calls
                    calls += 1
                    if calls > stops:
                        raise KeyboardInterrupt
                    return original(*arguments, **options)
                return change

            with mock.patch.object(Path, "replace", stop(Path.replace)), mock.patch.object(Path, "unlink", stop(Path.unlink)):
                try:
                    self.move()
                    complete = True
                except KeyboardInterrupt:
                    stops += 1
            for name in ("auth.json", "linchpin-app.json"):
                self.assertEqual(self.in_use(name), ("smtp.example.invalid", "secret"), stops)
            self.move()
            self.assert_moved()
        self.assertGreater(stops, 6)


if __name__ == "__main__":
    unittest.main()
