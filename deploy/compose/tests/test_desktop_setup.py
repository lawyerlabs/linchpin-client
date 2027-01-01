import hashlib
import http.server
import importlib.util
import ipaddress
import json
import os
import re
import subprocess
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

_SPEC = importlib.util.spec_from_file_location(
    "desktop_setup", Path(__file__).resolve().parent.parent / "desktop-setup.py")
desktop_setup = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(desktop_setup)


class LegalxMigrationTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        previous = Path.cwd()
        self.addCleanup(os.chdir, previous)
        os.chdir(folder.name)
        self.enterContext(mock.patch.dict(os.environ, {}, clear=True))
        self.env = Path(".env")
        self.original = ("COMPOSE_PROJECT_NAME=pilot\nCOMPOSE_FILE=compose.yaml:compose.desktop.yaml:compose.legalx.yaml\n"
                         "LINCHPIN_LEGALX_IMAGE=local/legalx@sha256:" + "a" * 64 + "\nKEEP=unchanged\n")
        self.env.write_text(self.original)
        overlay = Path("compose.legalx.yaml")
        overlay.write_bytes(Path(desktop_setup.__file__).with_name(overlay.name).read_bytes())
        self.path = Path("data/plugins-config/plugins.json")
        self.path.parent.mkdir(parents=True)
        self.path.write_text(json.dumps({"backends": {"firm.legalx": desktop_setup.backend_settings("legalx")},
                                         "key_mounts": {"firm.legalx": "/instance/legalx-key"}}))
        self.ids = {name: str(i) * 64 for i, name in enumerate(("plugins", "net", "legalx", "legalx-proxy"))}
        self.networks = {"legalx": ["legalx", "legalx-proxy"], "legalx-ingress": ["net", "legalx-proxy"], "legalx-egress": ["legalx-proxy"]}
        self.owner = "pilot"
        self.enterContext(mock.patch("subprocess.check_output", side_effect=self.inspect))
        self.run_command = self.enterContext(mock.patch("subprocess.run"))

    def inspect(self, args, text):
        if args[1:3] == ["compose", "config"]:
            return "legalx abc\nlegalx-proxy abc"
        if args[1:3] == ["compose", "ps"]:
            return self.ids[args[-1]]
        if args[1] == "inspect":
            service = next(k for k, v in self.ids.items() if v == args[-1])
            return json.dumps({"com.docker.compose.project": self.owner, "com.docker.compose.service": service,
                               "com.docker.compose.project.working_dir": str(Path.cwd()), "com.docker.compose.config-hash": "abc"})
        self.assertEqual(args[1:3], ["network", "inspect"])
        name = args[-1].removeprefix("pilot_")
        return json.dumps([{"Id": name + "-id", "Containers": {self.ids[k]: {} for k in self.networks[name]},
                            "Labels": {"com.docker.compose.project": "pilot", "com.docker.compose.network": name}}])

    def test_only_the_verified_resources_are_removed_after_confirmation(self):
        def migrated(command, check):
            if command[-1] == "init":
                self.path.write_text(json.dumps({"hosted_legalx": True, "backends": {}}))

        self.run_command.side_effect = migrated
        with mock.patch("builtins.input", return_value="MIGRATE"):
            desktop_setup.migrate_legalx()
        self.assertEqual(Path(".env.before-legalx").read_text(), self.original)
        self.assertEqual(self.env.read_text(), "COMPOSE_PROJECT_NAME=pilot\nCOMPOSE_FILE=compose.yaml:compose.desktop.yaml\nKEEP=unchanged\n")
        self.assertEqual([call.args[0] for call in self.run_command.call_args_list], [
            ["docker", "stop", self.ids["plugins"], self.ids["legalx"], self.ids["legalx-proxy"]],
            ["docker", "compose", "run", "--rm", "init"],
            ["docker", "rm", self.ids["legalx"], self.ids["legalx-proxy"]],
            ["docker", "compose", "up", "-d"],
            ["docker", "network", "rm", "legalx-id", "legalx-ingress-id", "legalx-egress-id"]])

    def test_refuse_custom_settings_wrong_project_extra_endpoints_and_cancellation(self):
        def refused(answer="MIGRATE"):
            with mock.patch("builtins.input", return_value=answer), self.assertRaises(SystemExit):
                desktop_setup.migrate_legalx()
            self.run_command.assert_not_called()
            self.assertEqual(self.env.read_text(), self.original)
            self.assertFalse(Path(".env.before-legalx").exists())

        refused("")
        self.owner = "another"
        refused()
        self.owner = "pilot"
        self.networks["legalx"].append("net")
        refused()
        self.networks["legalx"].pop()
        self.path.write_text(self.path.read_text().replace("legalx-proxy", "other"))
        refused()

    def test_init_failure_keeps_the_rollback_settings_and_containers(self):
        self.run_command.side_effect = [None, subprocess.CalledProcessError(1, "init")]
        with mock.patch("builtins.input", return_value="MIGRATE"), self.assertRaises(subprocess.CalledProcessError):
            desktop_setup.migrate_legalx()
        self.assertEqual(Path(".env.before-legalx").read_text(), self.original)
        self.assertEqual(self.run_command.call_count, 2)


class DesktopNetworkTests(unittest.TestCase):
    def test_optional_legalx_networks_fit_beside_the_desktop_networks(self):
        root = Path(__file__).resolve().parent.parent
        pools = []
        for filename in ("compose.desktop.yaml", "compose.legalx.yaml"):
            text = (root / filename).read_text()
            ranges = re.findall(r"subnet: \$\{SHARE_NETWORK:[^}]+\}\.([0-9]+/[0-9]+)", text)
            self.assertTrue(ranges, filename)
            for suffix in ranges:
                pool = ipaddress.ip_network(f"10.197.7.{suffix}")
                for other in pools:
                    self.assertFalse(pool.overlaps(other), f"{pool} overlaps {other}")
                pools.append(pool)

    def test_app_gate_keeps_assistant_apart_from_the_register_clients(self):
        root = Path(__file__).resolve().parent.parent
        compose = (root / "compose.desktop.yaml").read_text()
        gate = (root / "app-gate.conf").read_text()
        app_gate = compose.split("\n  app-gate:", 1)[1].split("    entrypoint:", 1)[0]
        addresses = dict(re.findall(r"([A-Z]+_ADDRESS): \$\{SHARE_NETWORK:[^}]+\}\.([0-9]+)", app_gate))
        self.assertEqual(addresses, {"LINCHPIN_ADDRESS": "50", "FINANCE_ADDRESS": "51",
                                     "ASSISTANT_ADDRESS": "53", "TIME_ADDRESS": "55", "DRAFT_ADDRESS": "56"})
        self.assertIn("subnet: ${SHARE_NETWORK:-10.197.7}.48/28", compose)
        self.assertIn("com.docker.network.bridge.gateway_mode_ipv4: isolated", compose)
        for name in addresses:
            self.assertIn(f"s/{name}/$${name}/", compose)
        for name, port in (("FINANCE", 8786), ("ASSISTANT", 8788), ("TIME", 8790), ("DRAFT", 8785)):
            self.assertIn(f"listen 127.0.0.2:{port}; proxy_pass {name}_ADDRESS:{port};", gate)
        for port in (8443, 8784):
            self.assertIn(f"listen LINCHPIN_ADDRESS:{port}; allow FINANCE_ADDRESS; allow TIME_ADDRESS; allow DRAFT_ADDRESS; deny all;", gate)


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


class CertificateTests(unittest.TestCase):
    def test_a_certificate_is_replaced_only_when_it_does_not_fit(self):
        with tempfile.TemporaryDirectory() as directory:
            patches = {name: Path(directory) / name for name in ("AUTH", "APP", "SETUP")}
            for path in patches.values():
                path.mkdir()
            with mock.patch.multiple(desktop_setup, **patches):
                certificate = patches["AUTH"] / "auth-cert.pem"
                with mock.patch.object(desktop_setup, "LOOPBACK", "127.0.0.1"):
                    desktop_setup.prepare_tls()
                earlier, ca = certificate.read_bytes(), (patches["AUTH"] / "ca.pem").read_bytes()
                desktop_setup.renew_certificate(patches["AUTH"], "auth")
                moved = certificate.read_bytes()
                self.assertNotEqual(moved, earlier)
                desktop_setup.renew_certificate(patches["AUTH"], "auth")
                self.assertEqual(certificate.read_bytes(), moved)
                with mock.patch.object(desktop_setup.time, "time", return_value=desktop_setup.time.time() + 800 * 86400):
                    desktop_setup.renew_certificate(patches["AUTH"], "auth")
                self.assertNotEqual(certificate.read_bytes(), moved)
                self.assertEqual((patches["AUTH"] / "ca.pem").read_bytes(), ca)


class EmailSettingTests(unittest.TestCase):
    HOST = "node.example.ts.net"
    SMTP = {"host": "smtp.example.invalid", "port": 587, "tls": "starttls", "from": "auth@example.invalid"}

    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        root = Path(self._tmp.name)
        for name in ("AUTH", "MAIL", "APP", "SETUP"):
            directory = root / name
            directory.mkdir()
            patch = mock.patch.object(desktop_setup, name, directory)
            patch.start()
            self.addCleanup(patch.stop)
        (desktop_setup.APP / "auth-installation-id").write_text("lpa_test")
        for target in (mock.patch.object(desktop_setup, "prepare_tls"),
                       mock.patch.object(desktop_setup, "renew_certificate"),
                       mock.patch.object(desktop_setup.subprocess, "run", side_effect=self.run_command)):
            target.start()
            self.addCleanup(target.stop)
        self.configured_at_bootstrap = None

    def run_command(self, command, **_):
        if "/instance/bootstrap.sh" in command:
            self.configured_at_bootstrap = (desktop_setup.AUTH / "auth.json").exists()

    def configure(self, **settings):
        earlier = desktop_setup.earlier_mail() if (desktop_setup.AUTH / "auth.json").exists() else None
        desktop_setup.configure({"hostname": self.HOST, "earlier_mail": earlier, **settings})
        desktop_setup.publish_app_settings()
        # Auth and the app read one file.
        mail_file = str(desktop_setup.MAIL / "mail.json")
        for path in (desktop_setup.AUTH / "auth.json", desktop_setup.APP / "app.json"):
            self.assertEqual(json.loads(path.read_text())["mail_file"], mail_file)
        return desktop_setup.mail_setting()

    def test_missing_relay_is_refused_unless_email_is_off(self):
        with self.assertRaises(SystemExit):
            self.configure()
        self.assertEqual(self.configure(email="disabled"), "disabled")

    def passwords(self, name="MAIL"):
        return {path.name: path.read_text() for path in getattr(desktop_setup, name).glob("smtp-password*")}

    def test_a_relay_can_be_added_and_changed_but_not_turned_off(self):
        self.configure(email="disabled")
        self.assertEqual(self.configure(), "disabled")
        self.assertEqual(self.configure(smtp=self.SMTP), {"smtp": self.SMTP})
        other = {**self.SMTP, "host": "other.invalid"}
        self.assertEqual(self.configure(smtp=other), {"smtp": other})
        self.assertEqual(self.configure(), {"smtp": other})
        self.assertEqual(self.configure(email="disabled"), {"smtp": other})

    def test_a_changed_password_replaces_the_old_one(self):
        self.configure(smtp={**self.SMTP, "username": "u", "password": "wrong"})
        changed = self.configure(smtp={**self.SMTP, "username": "u", "password": "right"})
        self.assertEqual(changed["smtp"]["password_file"], str(desktop_setup.MAIL / Path(changed["smtp"]["password_file"]).name))
        self.assertEqual(self.passwords(), {Path(changed["smtp"]["password_file"]).name: "right"})
        self.configure(smtp=self.SMTP)
        self.assertEqual(self.passwords(), {})

    def earlier_stack(self, auth, sign=None):
        """Each of the two services has its own setting and its own copy of the password."""
        self.configure(email="disabled")
        (desktop_setup.MAIL / "mail.json").unlink()
        for path, change in ((desktop_setup.AUTH / "auth.json", {"email_delivery": auth}),
                             (desktop_setup.APP / "app.json", {"sign": {"firm_origin": "x", **({"mail": sign} if sign else {})}})):
            value = {**json.loads(path.read_text()), **change}
            del value["mail_file"]
            path.write_text(json.dumps(value))
            (path.parent / "smtp-password").write_text("secret")

    WITH_PASSWORD = {"smtp": {**SMTP, "username": "u", "password_file": "/instance/config/smtp-password"}}

    def assert_moved(self, mail):
        self.assertEqual({**mail["smtp"], "password_file": "/instance/config/smtp-password"}, self.WITH_PASSWORD["smtp"])
        self.assertEqual(self.passwords(), {Path(mail["smtp"]["password_file"]).name: "secret"})
        self.assertEqual((self.passwords("AUTH"), self.passwords("APP")), ({}, {}))
        self.assertNotIn("email_delivery", json.loads((desktop_setup.AUTH / "auth.json").read_text()))
        self.assertEqual(json.loads((desktop_setup.APP / "app.json").read_text())["sign"], {"firm_origin": "x"})

    def test_an_earlier_stack_keeps_its_mail_setting(self):
        self.earlier_stack(self.WITH_PASSWORD, self.WITH_PASSWORD)
        mail = self.configure()
        self.assert_moved(mail)
        self.assertEqual(self.configure(), mail)
        self.earlier_stack("disabled")
        self.assertEqual(self.configure(), "disabled")

    def test_a_person_selects_one_of_two_different_mail_settings(self):
        other = {"smtp": {**self.SMTP, "host": "sign.invalid"}}
        for answer, host in (("1", "smtp.example.invalid"), ("2", "sign.invalid")):
            self.earlier_stack(self.WITH_PASSWORD, other)
            with mock.patch("builtins.input", side_effect=["", answer]), mock.patch("builtins.print") as shown:
                self.assertEqual(self.configure()["smtp"]["host"], host)
            self.assertIn("sign.invalid", str(shown.mock_calls))
            self.assertNotIn("secret", str(shown.mock_calls))

    def test_an_absent_earlier_password_stops_before_a_change(self):
        self.earlier_stack(self.WITH_PASSWORD, self.WITH_PASSWORD)
        (desktop_setup.AUTH / "smtp-password").unlink()
        before = (desktop_setup.AUTH / "auth.json").read_text()
        with mock.patch("builtins.input", return_value="1"), mock.patch("builtins.print"), self.assertRaises(SystemExit):
            self.configure()
        self.assertEqual((desktop_setup.AUTH / "auth.json").read_text(), before)
        self.assertFalse((desktop_setup.MAIL / "mail.json").exists())

    def usable(self, path, earlier):
        """The mail setting that a service reads if it starts now. Its password file must exist."""
        value = json.loads(path.read_text())
        if "mail_file" in value:
            mail, folder = json.loads(Path(value["mail_file"]).read_text()), desktop_setup.MAIL
            self.assertIsNone(earlier(value))
        else:
            mail, folder = earlier(value), path.parent
        self.assertEqual((folder / Path(mail["smtp"]["password_file"]).name).read_text(), "secret")

    def test_an_interrupted_move_leaves_each_service_with_a_setting_that_works(self):
        complete, stops = False, 0
        while not complete:
            self.earlier_stack(self.WITH_PASSWORD, self.WITH_PASSWORD)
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
                    self.configure()
                    complete = True
                except KeyboardInterrupt:
                    stops += 1
            self.usable(desktop_setup.AUTH / "auth.json", lambda value: value.get("email_delivery"))
            self.usable(desktop_setup.APP / "app.json", lambda value: value["sign"].get("mail"))
            self.assert_moved(self.configure())
        self.assertGreater(stops, 6)

    def test_refused_mail_settings_leave_the_working_ones(self):
        working = self.configure(smtp={**self.SMTP, "username": "u", "password": "right"})
        kept = self.passwords()
        with mock.patch.object(desktop_setup, "check", side_effect=subprocess.CalledProcessError(1, "check")), \
             self.assertRaises(subprocess.CalledProcessError):
            self.configure(smtp={**self.SMTP, "host": "bad", "username": "u", "password": "new"})
        self.assertEqual(self.passwords(), kept)
        self.assertEqual(self.configure(), working)

    def test_an_earlier_stack_gets_a_sign_in_limit_for_each_device(self):
        self.configure(email="disabled")
        path = desktop_setup.AUTH / "auth.json"
        created = json.loads(path.read_text())
        self.assertEqual(created["staff_proxy"], "tailscale_serve")
        path.write_text(json.dumps({key: value for key, value in created.items() if key != "staff_proxy"}))
        self.configure()
        self.assertEqual(json.loads(path.read_text()), created)

    def test_a_running_app_does_not_see_the_settings_of_a_new_installation_early(self):
        app, new = desktop_setup.APP / "app.json", {"hostname": self.HOST, "email": "disabled"}
        desktop_setup.configure(new)
        desktop_setup.update_app(share={"public_origin": "x"})
        self.assertFalse(app.exists())
        # Setup stopped here and runs again. It keeps the settings that it already has.
        desktop_setup.configure(new)
        self.assertFalse(app.exists())
        desktop_setup.publish_app_settings()
        published = json.loads(app.read_text())
        self.assertEqual((published["share"], published["expected_hostname"]), ({"public_origin": "x"}, self.HOST))
        # An installation that is complete changes in place.
        desktop_setup.update_app(plan={})
        self.assertEqual(json.loads(app.read_text()), {**published, "plan": {}})
        self.assertEqual([path.name for path in desktop_setup.APP.glob("app.json*")], ["app.json"])

    def test_no_listener_is_on_the_address_that_tailscale_opens(self):
        # Tailscale passes each port of a userspace device to 127.0.0.1.
        self.configure(email="disabled")
        files = (desktop_setup.AUTH / "auth.json", desktop_setup.APP / "app.json")
        created = [path.read_text() for path in files]
        self.assertNotIn("127.0.0.1", "".join(created))
        for path, text in zip(files, created):
            path.write_text(text.replace("127.0.0.2", "127.0.0.1"))
        self.configure()
        self.assertEqual([json.loads(path.read_text()) for path in files], [json.loads(text) for text in created])
        for name in ("serve.json", "share-manage.conf", "share-serve.json", "compose.desktop.yaml"):
            lines = (Path(__file__).parents[1] / name).read_text().splitlines()
            self.assertNotIn("127.0.0.1", "\n".join(line for line in lines if not line.lstrip().startswith("#")))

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

    def test_convert_is_on_in_new_and_earlier_stacks_and_stays_off_when_turned_off(self):
        app_config = desktop_setup.APP / "app.json"
        self.configure(email="disabled")
        created = json.loads(app_config.read_text())
        self.assertEqual(created["convert"], {"module_dir": "/opt/linchpin/convert"})
        app_config.write_text(json.dumps({key: value for key, value in created.items() if key != "convert"}))
        self.configure()
        self.assertEqual(json.loads(app_config.read_text()), created)
        app_config.write_text(json.dumps({**created, "convert": None}))
        self.configure()
        self.assertIsNone(json.loads(app_config.read_text())["convert"])


class EnrolTests(unittest.TestCase):
    def test_the_request_does_not_use_the_name_of_python_that_cloudflare_refuses(self):
        seen = []

        class Licensing(http.server.BaseHTTPRequestHandler):
            def do_POST(self):
                body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                seen.append((self.path, self.headers["User-Agent"], body))
                self.send_response(204)
                self.end_headers()

            def log_message(self, *_):
                pass

        server = http.server.HTTPServer(("127.0.0.1", 0), Licensing)
        self.addCleanup(server.server_close)
        threading.Thread(target=server.handle_request, daemon=True).start()
        desktop_setup.enrol(f"http://127.0.0.1:{server.server_port}", "deployment", "secret")
        self.assertEqual(seen, [("/v1/firm/enrol", "linchpin-setup",
                                 {"deployment": "deployment", "credential": "secret"})])


class ShareAndSignTests(unittest.TestCase):
    HOST = "node-share.example.ts.net"
    HOSTED = {"LINCHPIN_LICENCE_ORIGIN": "https://licence.example.invalid",
              "LINCHPIN_SIGN_ORIGIN": "https://sign.example.invalid"}

    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        for name in ("AUTH", "MAIL", "APP", "APP_STATE", "SETUP", "SHARE", "SHARE_STATE", "PLUGINS", "PLUGINS_STATE", "DRAFT", "DRAFT_STATE", "APPS"):
            directory = Path(self._tmp.name) / name
            directory.mkdir()
            self.patch(name, directory)
        self.app_config = desktop_setup.APP / "app.json"
        self.app_config.write_text(json.dumps({"listen": "x", "expected_hostname": "node.example.ts.net", "sign": {"module_dir": "/m", "state_dir": "/s"}}))
        (desktop_setup.APP / "auth-installation-id").write_text("lpa_test")
        (desktop_setup.APP / "ca.pem").write_text("ca")
        self.mail("disabled")
        self.patch("renew_certificate", mock.Mock())
        self.minted = []
        run = mock.patch.object(desktop_setup.subprocess, "run", side_effect=self.run_command)
        run.start()
        self.addCleanup(run.stop)
        self.enrol = mock.Mock()
        self.patch("enrol", self.enrol)

    def patch(self, name, value):
        patch = mock.patch.object(desktop_setup, name, value)
        patch.start()
        self.addCleanup(patch.stop)

    def mail(self, setting):
        (desktop_setup.MAIL / "mail.json").write_text(json.dumps(setting))

    def run_command(self, command, **_):
        if "credential" in command:
            self.minted.append(command)
            Path(command[-1]).write_text(f"{len(self.minted):064x}")

    def app(self):
        return json.loads(self.app_config.read_text())

    def sign(self, share=True, **environment):
        with mock.patch.dict(desktop_setup.os.environ, environment), mock.patch("builtins.print") as shown:
            desktop_setup.configure_hosted(sign=share)
        return str(shown.mock_calls)

    def plugins(self, **environment):
        with mock.patch.dict(desktop_setup.os.environ, environment):
            desktop_setup.configure_plugins()
        return json.loads((desktop_setup.PLUGINS / "plugins.json").read_text())

    def test_the_plugin_services_work_without_share_and_a_repeated_run_changes_nothing(self):
        plugins = self.plugins()
        draft = json.loads((desktop_setup.DRAFT / "draft.json").read_text())
        app = self.app()
        self.assertEqual(plugins["receipt_keys"], {})
        self.assertEqual(app["plugins"]["origin"], f"http://{plugins['listen']}")
        self.assertEqual(draft["plugins_origin"], f"http://{plugins['listen']}")
        self.assertEqual(app["draft"]["origin"], f"http://{draft['listen']}")
        self.assertEqual(plugins["deployment_id"], desktop_setup.identifiers()["deployment_id"])
        self.assertNotEqual(plugins["product_installation_id"], draft["product_installation_id"])
        self.assertEqual((desktop_setup.PLUGINS / "draft-access.credential").read_text(),
                         (desktop_setup.DRAFT / "draft-access.credential").read_text())
        # Auth accepts a credential only for its own audience and installation.
        minted = [(command[command.index("--audience") + 1], command[command.index("--product-installation-id") + 1])
                  for command in self.minted]
        self.assertEqual(sorted(minted), sorted(
            [(f"linchpin:plugins:{role}", owner) for role in ("management", "staff")
             for owner in ("lpa_test", plugins["product_installation_id"])]
            + [("linchpin:draft:staff", owner) for owner in ("lpa_test", draft["product_installation_id"])]
            + [(f"linchpin:{name}:staff", owner) for name in ("finance", "time")
               for owner in ("lpa_test", desktop_setup.identifiers()[f"{name}_installation_id"])]
            + [("linchpin:ai:management", desktop_setup.identifiers()["ai_installation_id"])]))
        files = {path: path.read_bytes() for path in Path(self._tmp.name).rglob("*") if path.is_file()}
        self.plugins()
        self.assertEqual({path: path.read_bytes() for path in Path(self._tmp.name).rglob("*") if path.is_file()}, files)

    def test_assistant_setup_keeps_the_gateway_on_loopback_and_the_credential_private(self):
        # This test calls setup helpers directly, bypassing the private umask in main().
        self.addCleanup(os.umask, os.umask(0o077))
        plugins = self.plugins()
        config = desktop_setup.APPS / "assistant" / "config"
        runtime = json.loads((config / "assistant.json").read_text())
        gateway = self.app()["assistant_plugin"]
        self.assertEqual(runtime["listen"], "127.0.0.2:8788")
        self.assertEqual(runtime["firm"], "lpa_test")
        self.assertTrue({"model_origin", "model", "local_models", "personal"}.isdisjoint(runtime))
        self.assertEqual(gateway["origin"], "http://127.0.0.2:8788")
        self.assertEqual(runtime["admin"], {"credential_file": "/instance/config/assistant-admin.credential"})
        self.assertEqual(gateway["admin"]["credential_file"], runtime["admin"]["credential_file"])
        self.assertNotIn("copies", runtime)
        self.assertNotIn("cloud", runtime["admin"])
        self.assertNotEqual((config / "assistant-admin.credential").read_bytes(), (config / "assistant.credential").read_bytes())
        self.assertFalse((desktop_setup.APPS / "glimmer").exists())
        self.assertEqual(plugins["assistant"]["receipt_file"], "/instance/state/chat-receipt/module.lm1")
        self.assertEqual(plugins["assistant"]["manifest_file"], "/instance/app-packages/assistant/manifest.json")
        files = list(Path(self._tmp.name).rglob("assistant.credential"))
        self.assertEqual(set(files), {desktop_setup.APP / "assistant.credential", config / "assistant.credential"})
        credential = files[0].read_bytes()
        self.assertRegex(credential, rb"^[a-f0-9]{64}$")
        self.assertTrue(all(path.read_bytes() == credential and path.stat().st_mode & 0o077 == 0 for path in files))
        personal = {"directory": "/instance/state/personal", "endpoints": []}
        runtime.update(model_origin="http://127.0.0.2:8789", model="glimmer-multi", personal=personal)
        (config / "assistant.json").write_text(json.dumps(runtime))
        admin = (config / "assistant-admin.credential").read_bytes()
        self.plugins()
        updated = json.loads((config / "assistant.json").read_text())
        self.assertTrue({"model_origin", "model"}.isdisjoint(updated))
        self.assertEqual(updated["personal"], personal)
        self.assertEqual((config / "assistant-admin.credential").read_bytes(), admin)
        self.assertTrue(all(path.read_bytes() == credential for path in files))

    def test_restoring_without_the_downloaded_apps_reuses_each_service_credential(self):
        self.plugins()
        apps = desktop_setup.APPS
        expected = {path: path.read_bytes() for path in apps.rglob("*.credential")}
        self.assertNotEqual(expected[apps / "finance/config/auth.credential"], expected[apps / "time/config/auth.credential"])
        settings = self.app()
        minted = len(self.minted)
        # A pre-migration stack keeps the credentials only in downloaded app folders.
        for path in desktop_setup.SETUP.glob("*.credential"):
            path.unlink()
        self.plugins()
        self.assertEqual(len(self.minted), minted)
        for _ in range(2):
            # Stack backups omit all downloaded app configuration.
            for path in apps.glob("*/config*/*"):
                path.unlink()
            self.plugins()
            self.assertEqual(len(self.minted), minted)
            self.assertEqual(self.app(), settings)
            for path, value in expected.items():
                self.assertTrue(path.read_bytes() == value, path.name)

    def test_invalid_saved_register_credential_is_not_copied_to_the_apps(self):
        self.plugins()
        name = "time-register.credential"
        previous = (desktop_setup.APPS / "time/config" / name).read_bytes()
        (desktop_setup.SETUP / name).write_bytes(b"bad")
        with self.assertRaisesRegex(SystemExit, "Invalid Register credential"):
            self.plugins()
        for app in ("time", "register"):
            self.assertEqual((desktop_setup.APPS / app / "config" / name).read_bytes(), previous)

    def test_the_separate_apps_are_ready_before_their_download(self):
        plugins = self.plugins()
        folders = {name: desktop_setup.APPS / name / "config" for name in ("finance", "register")}
        finance, register = (json.loads((folder / f"{name}.json").read_text()) for name, folder in folders.items())
        app = self.app()["finance"]
        self.assertEqual((app["origin"], finance["origin"]), (f"http://{finance['listen']}", "https://node.example.ts.net"))
        self.assertEqual(finance["plugins_origin"], f"http://{plugins['listen']}")
        self.assertEqual(finance["register_origin"], f"http://{register['listen']}")
        self.assertEqual(register["products"]["finance"]["origin"], app["origin"])
        time_folder = desktop_setup.APPS / "time" / "config"
        time = json.loads((time_folder / "time.json").read_text())
        self.assertEqual(time["listen"], "127.0.0.2:8790")
        self.assertEqual(set(register["products"]), {"finance", "time"})
        legacy_folder = desktop_setup.APPS / "register" / "config-v1"
        self.assertEqual({file.name for file in legacy_folder.iterdir()},
                         {"register.json", "finance-register.credential", "register-finance.credential"})
        for key in legacy_folder.glob("*.credential"):
            self.assertEqual(key.read_bytes(), (folders["register"] / key.name).read_bytes())
        legacy = json.loads((legacy_folder / "register.json").read_text())
        self.assertEqual(legacy, {"listen": register["listen"], "products": {"finance": register["products"]["finance"]}})
        self.assertEqual(self.app()["time"]["origin"], f"http://{time['listen']}")
        self.assertEqual(register["products"]["time"]["origin"], self.app()["time"]["origin"])
        self.assertEqual((folders["register"] / "installed-dir").read_text(), "/instance/app-packages")
        self.assertNotEqual(time["product_installation_id"], finance["product_installation_id"])
        self.assertNotEqual(plugins["time"]["receipt_file"], plugins["finance"]["receipt_file"])
        folders["time"] = time_folder
        # The staff app downloads to one folder, and the installer on the computer answers in the other one.
        folders_of_installer = {"downloads_dir": "/instance/app-downloads", "status_dir": "/instance/app-status"}
        self.assertEqual(self.app()["installer"], folders_of_installer)
        # No manifest: the app is not installed. The plugin service starts without it.
        self.assertEqual(plugins["finance"]["manifest_file"], "/instance/app-packages/finance/manifest.json")
        secrets = {}
        for folder in (desktop_setup.PLUGINS, *folders.values()):
            for path in folder.glob("*-*.credential"):
                if "finance" not in path.name and "time" not in path.name:
                    continue
                secrets.setdefault(path.name, []).append(path.read_text())
        # Each one is for two services, and no two are equal.
        self.assertEqual(sorted(secrets), ["finance-access.credential", "finance-register.credential", "register-finance.credential",
                                            "register-time.credential", "time-access.credential", "time-register.credential"])
        self.assertTrue(all(len(copies) == 2 and len(set(copies)) == 1 for copies in secrets.values()))
        self.assertEqual(len({copies[0] for copies in secrets.values()}), 6)
        for folder in folders.values():
            settings = json.dumps(json.loads(next(folder.glob("*.json")).read_text()))
            for name in desktop_setup.re.findall("/instance/config/([a-z.-]+)", settings):
                self.assertTrue((folder / name).is_file(), name)

    def test_time_does_not_use_the_assistant_listener_after_setup(self):
        self.plugins()
        expected = self.app()
        earlier = self.app()
        earlier["time"]["origin"] = earlier["assistant_plugin"]["origin"]
        self.app_config.write_text(json.dumps(earlier))
        self.plugins()
        self.assertEqual(self.app(), expected)

    def test_an_earlier_stack_gets_the_settings_of_the_separate_apps(self):
        path = desktop_setup.PLUGINS / "plugins.json"
        wanted = self.plugins()
        path.write_text(json.dumps({key: value for key, value in wanted.items() if key != "finance"}))
        self.assertEqual(self.plugins(), wanted)

    def test_setup_uses_only_installer_manifests_for_draft(self):
        config = self.plugins()
        self.assertEqual(config["draft"]["manifest_file"], "/instance/app-packages/draft/manifest.json")
        self.assertEqual(config["draft"]["signature_file"], "/instance/app-packages/draft/manifest.sig")
        config["draft"]["manifest_file"] = "/instance/draft-package/manifest.json"
        (desktop_setup.PLUGINS / "plugins.json").write_text(json.dumps(config))
        self.assertEqual(self.plugins()["draft"]["manifest_file"], "/instance/app-packages/draft/manifest.json")

    def test_draft_migration_keeps_credentials_and_refuses_incomplete_or_busy_state(self):
        import fcntl
        config = self.plugins()
        config["draft"].update(manifest_file="/instance/draft-package/manifest.json",
                               signature_file="/instance/draft-package/manifest.sig")
        path = desktop_setup.PLUGINS / "plugins.json"
        path.write_text(json.dumps(config))
        state = desktop_setup.DRAFT_STATE
        desktop_setup.check_draft_transition()
        for name in ("drafts", "contents", "proceedings", "audit", "state"):
            (state / name).mkdir()
        (state / "lock").touch()
        with self.assertRaises(SystemExit):
            desktop_setup.check_draft_transition()
        (state / "key").write_bytes(b"z" * 32)
        (state / "key").chmod(0o600)
        with (state / "lock").open("rb") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            with self.assertRaisesRegex(SystemExit, "Stop"):
                desktop_setup.check_draft_transition()
        self.assertEqual(json.loads(path.read_text()), config)
        before = {f.name: f.read_bytes() for f in desktop_setup.DRAFT.iterdir()}
        desktop_setup.check_draft_transition()
        first = self.plugins()
        desktop_setup.check_draft_transition()
        self.assertEqual(first, self.plugins())
        self.assertEqual(before, {f.name: f.read_bytes() for f in desktop_setup.DRAFT.iterdir()})
        self.assertEqual((state / "key").read_bytes(), b"z" * 32)

    def test_the_vault_key_is_apart_from_the_plugin_data(self):
        self.assertTrue(self.plugins()["vault_key_file"].startswith("/instance/vault-key/"))

    def test_a_later_run_adds_keys_and_keeps_the_backends_of_the_operator(self):
        path = desktop_setup.PLUGINS / "plugins.json"
        backends = {"firm.canlii": {"destination": "https://x.invalid/v2/action", "credential_file": "/c"}}
        path.write_text(json.dumps({**self.plugins(), "backends": backends}))
        key = "A" * 42 + "E"
        wanted = self.plugins(LINCHPIN_LICENCE_KEYS=f"lm1-a:{key}, lm1-b:{key}")
        self.assertEqual((wanted["receipt_keys"], wanted["backends"]), ({"lm1-a": key, "lm1-b": key}, backends))
        self.assertEqual(self.plugins(), wanted)
        for wrong in ("lm1-a", f":{key}", "lm1-a:AAAA", f"lm1-a:{key}=", "lm1-a:" + "!" * 43):
            with self.assertRaises(SystemExit):
                self.plugins(LINCHPIN_LICENCE_KEYS=wrong)
        self.assertEqual(json.loads(path.read_text()), wanted)

    def test_an_earlier_stack_gets_the_canlii_backend_beside_the_other_backends(self):
        path = desktop_setup.PLUGINS / "plugins.json"
        other = {"firm.other": {"destination": "https://x.invalid/v2/action", "credential_file": "/c"}}
        earlier = {key: value for key, value in self.plugins().items() if key != "canlii_key_mount"}
        path.write_text(json.dumps({**earlier, "backends": other}))
        plugins = self.plugins()
        backend = plugins["backends"].pop("firm.canlii")
        self.assertEqual((plugins["backends"], plugins["canlii_key_mount"]), (other, "/instance/canlii-key"))
        self.assertEqual(backend, {"destination": "https://canlii-proxy:8443/v2/action",
                                   "credential_file": "/instance/config/canlii/token", "ca_file": "/instance/config/ca.pem"})
        self.assertRegex((desktop_setup.PLUGINS / "canlii/token").read_text(), "^[0-9a-f]{64}$")
        desktop_setup.renew_certificate.assert_called_with(desktop_setup.PLUGINS / "canlii-tls", "canlii", "canlii-proxy")

    def test_an_earlier_stack_gets_hosted_legalx_on_the_next_setup(self):
        path = desktop_setup.PLUGINS / "plugins.json"
        earlier = self.plugins()
        self.assertTrue(earlier.pop("hosted_legalx"))
        path.write_text(json.dumps(earlier))
        self.assertEqual(self.plugins(), {**earlier, "hosted_legalx": True})

    def test_legalx_switches_between_hosted_and_the_legacy_overlay(self):
        without = self.plugins()
        self.assertNotIn("firm.legalx", without["backends"])
        self.assertFalse((desktop_setup.PLUGINS / "legalx").exists())
        plugins = self.plugins(LINCHPIN_LEGALX="on")
        self.assertNotIn("hosted_legalx", plugins)
        self.assertEqual(plugins["backends"], {**without["backends"], "firm.legalx": {
            "destination": "https://legalx-proxy:8443/v2/action",
            "credential_file": "/instance/config/legalx/token", "ca_file": "/instance/config/ca.pem"}})
        self.assertEqual(plugins["key_mounts"], {"firm.legalx": "/instance/legalx-key"})
        token = (desktop_setup.PLUGINS / "legalx/token").read_text()
        self.assertRegex(token, "^[0-9a-f]{64}$")
        self.assertNotEqual(token, (desktop_setup.PLUGINS / "canlii/token").read_text())
        desktop_setup.renew_certificate.assert_called_with(desktop_setup.PLUGINS / "legalx-tls", "legalx", "legalx-proxy")
        self.assertEqual(self.plugins(LINCHPIN_LEGALX="on"), plugins)
        # The plugin service does not start if a key folder is not in the stack.
        self.assertEqual(self.plugins(), {**without, "key_mounts": {}})

        self.assertEqual((desktop_setup.PLUGINS / "legalx/token").read_text(), token)

    def test_setup_keeps_operator_legalx_settings_even_if_only_one_field_differs(self):
        path = desktop_setup.PLUGINS / "plugins.json"
        default = self.plugins()
        own = {"firm.legalx": {"destination": "https://x.invalid/v2/action", "credential_file": "/c"}}
        mount = {"firm.legalx": "/instance/legalx-key"}
        for backend, mounts in ((own, mount), (own, {}), ({}, mount),
                                ({"firm.legalx": desktop_setup.backend_settings("legalx")}, {"firm.legalx": "/other"})):
            settings = {**default, "backends": {**default["backends"], **backend}, "key_mounts": mounts}
            for environment in ({}, {"LINCHPIN_LEGALX": "on"}):
                path.write_text(json.dumps(settings))
                plugins = self.plugins(**environment)
                self.assertNotIn("hosted_legalx", plugins)
                self.assertEqual((plugins["backends"], plugins["key_mounts"]), (settings["backends"], mounts))

    def test_a_later_run_keeps_the_draft_settings_of_the_operator(self):
        self.plugins()
        path = desktop_setup.DRAFT / "draft.json"
        wanted = {**json.loads(path.read_text()), "state_dir": "/instance/state/other"}
        path.write_text(json.dumps(wanted))
        self.plugins()
        self.assertEqual(json.loads(path.read_text()), wanted)

    def test_an_earlier_stack_gets_the_new_product_identifiers(self):
        earlier = {"deployment_id": "d", "share_installation_id": "s", "sign_installation_id": "g"}
        (desktop_setup.SETUP / "deployment.json").write_text(json.dumps(earlier))
        ids = desktop_setup.identifiers()
        self.assertEqual({**ids, **earlier}, ids)
        self.assertEqual(ids, desktop_setup.identifiers())

    def test_plugins_need_only_the_licensing_address(self):
        self.plugins()
        key = "A" * 43 + "="
        self.sign(share=False, LINCHPIN_LICENCE_ORIGIN="https://licence.example.invalid", LINCHPIN_CATALOGUE_KEYS=f"c1:{key}")
        self.enrol.assert_called_once()
        self.assertEqual(self.app()["licence"]["deployment_id"], desktop_setup.identifiers()["deployment_id"])
        self.assertEqual(self.app()["plugins"]["catalogue"],
                         {"url": "https://licence.example.invalid/v1/plugins/catalogue", "keys": {"c1": key}})
        self.assertNotIn("firm_origin", self.app()["sign"])

    def share(self, **environment):
        with mock.patch.dict(desktop_setup.os.environ, environment):
            desktop_setup.configure_share(self.HOST)
        return json.loads((desktop_setup.SHARE / "plan.json").read_text())

    def test_first_setup_writes_share_keys_from_env(self):
        key = "A" * 42 + "E"
        plan = self.share(LINCHPIN_LICENCE_KEYS=f"lp2-a:{key}")
        self.assertEqual(plan["keys"], {"lp2-a": key})
        self.assertEqual(plan["deployment_id"], desktop_setup.identifiers()["deployment_id"])

    def test_second_run_repairs_empty_keys(self):
        self.assertEqual(self.share(LINCHPIN_LICENCE_KEYS="")["keys"], {})
        key = "A" * 42 + "E"
        self.assertEqual(self.share(LINCHPIN_LICENCE_KEYS=f"lp2-a:{key}")["keys"], {"lp2-a": key})

    def test_later_run_without_keys_keeps_saved_keys(self):
        key = "A" * 42 + "E"
        self.share(LINCHPIN_LICENCE_KEYS=f"lp2-a:{key}")
        self.assertEqual(self.share(LINCHPIN_LICENCE_KEYS="")["keys"], {"lp2-a": key})

    def test_malformed_key_stops_before_any_change(self):
        key = "A" * 42 + "E"
        self.share(LINCHPIN_LICENCE_KEYS=f"lp2-a:{key}")
        files = {path: path.read_bytes() for path in Path(self._tmp.name).rglob("*") if path.is_file()}
        with self.assertRaises(SystemExit):
            self.share(LINCHPIN_LICENCE_KEYS="lp2-a:AAAA")
        self.assertEqual({path: path.read_bytes() for path in Path(self._tmp.name).rglob("*") if path.is_file()}, files)

    def test_both_licence_key_types_go_to_share(self):
        key = "A" * 42 + "E"
        plan = self.share(LINCHPIN_LICENCE_KEYS=f"lp2-a:{key}, lm1-a:{key}")
        self.assertEqual(plan["keys"], {"lp2-a": key, "lm1-a": key})

    def test_keys_that_share_refuses_are_refused_by_both_services(self):
        # "+" and "/" are not base64url. "B" leaves bits set after the last byte.
        for wrong in ("+" + "A" * 42, "/" + "A" * 42, "A" * 42 + "B"):
            for configure in (self.plugins, self.share):
                with self.subTest(key=wrong, service=configure.__name__), self.assertRaises(SystemExit):
                    configure(LINCHPIN_LICENCE_KEYS=f"lp2-a:{wrong}")

    def test_a_new_value_keeps_the_other_saved_keys(self):
        first, second = "A" * 42 + "E", "A" * 42 + "I"
        self.share(LINCHPIN_LICENCE_KEYS=f"lp2-a:{first}, lm1-a:{first}")
        plan = self.share(LINCHPIN_LICENCE_KEYS=f"lp2-a:{second}, lp2-b:{second}")
        self.assertEqual(plan["keys"], {"lp2-a": second, "lm1-a": first, "lp2-b": second})

    def test_a_damaged_plan_file_stops_setup_and_stays(self):
        path = desktop_setup.SHARE / "plan.json"
        for damaged in (b"{", b"\xff", b"[]", b'{"keys": []}', b"{}"):
            for value in ("", "lp2-a:" + "A" * 42 + "E"):
                path.write_bytes(damaged)
                with self.subTest(file=damaged, value=value):
                    with self.assertRaises(SystemExit) as caught:
                        self.share(LINCHPIN_LICENCE_KEYS=value)
                    self.assertIn("plan.json", str(caught.exception))
                    self.assertEqual(path.read_bytes(), damaged)

    def test_guided_setup_refuses_a_wrong_key_before_any_change(self):
        files = {path: path.read_bytes() for path in Path(self._tmp.name).rglob("*") if path.is_file()}
        with mock.patch.dict(desktop_setup.os.environ, {"LINCHPIN_LICENCE_KEYS": "lp2-a:AAAA"}), \
             mock.patch("builtins.input", side_effect=AssertionError("asked a question")), \
             mock.patch.object(desktop_setup, "confirm_new", side_effect=AssertionError("started setup")), \
             self.assertRaises(SystemExit) as caught:
            desktop_setup.guide()
        self.assertIn("LINCHPIN_LICENCE_KEYS", str(caught.exception))
        self.assertEqual({path: path.read_bytes() for path in Path(self._tmp.name).rglob("*") if path.is_file()}, files)

    def test_a_repeated_run_changes_nothing(self):
        desktop_setup.configure_share(self.HOST)
        files = {path: path.read_bytes() for path in Path(self._tmp.name).rglob("*") if path.is_file()}
        minted = len(self.minted)
        desktop_setup.configure_share(self.HOST)
        self.assertEqual({path: path.read_bytes() for path in files}, files)
        self.assertEqual(len(self.minted), minted)

    def test_an_interrupted_run_uses_the_credential_that_auth_already_has(self):
        (desktop_setup.APP / "share-staff.pending").write_text("a" * 64)
        desktop_setup.configure_share(self.HOST)
        self.assertEqual((desktop_setup.APP / "share-staff.credential").read_text(), "a" * 64)

    def test_the_app_and_share_have_different_credentials(self):
        desktop_setup.configure_share(self.HOST)
        self.assertNotEqual((desktop_setup.APP / "share-staff.credential").read_text(),
                            (desktop_setup.SHARE / "staff.credential").read_text())

    def test_share_keeps_its_first_address_and_other_app_settings(self):
        desktop_setup.configure_share(self.HOST)
        self.assertEqual(self.app()["listen"], "x")
        with self.assertRaises(SystemExit):
            desktop_setup.configure_share("other.example.ts.net")

    def required(self):
        return (desktop_setup.APP_STATE / "sign-registration-required").is_file()

    def test_a_setup_with_no_addresses_prepares_sign_and_sends_nothing(self):
        desktop_setup.configure_share(self.HOST)
        shown = self.sign()
        self.sign()
        self.enrol.assert_not_called()
        app = self.app()
        self.assertEqual(app["sign"]["firm_origin"], desktop_setup.SIGN_ORIGIN)
        self.assertEqual(app["licence"]["origin"], "https://licensing.linchpinpractice.com")
        self.assertTrue(self.required())
        self.assertIn("Admin > Signing", shown)
        self.assertNotIn(app["licence"]["deployment_id"], shown)

    def test_without_the_share_device_sign_stays_off(self):
        before = self.app()
        with mock.patch("builtins.print") as shown:
            desktop_setup.configure_hosted(sign=False)
        self.assertIn("Sign is not set up", str(shown.mock_calls))
        self.assertEqual(self.app(), before)

    def test_saved_addresses_stay_and_an_operators_firm_needs_no_registration(self):
        desktop_setup.configure_share(self.HOST)
        app = self.app()
        app["sign"] = {**app["sign"], "firm_origin": "https://sign.example.invalid"}
        app["licence"] = {"origin": "https://licensing.lawyerxlabs.com"}
        self.app_config.write_text(json.dumps(app))
        self.sign()
        self.assertEqual(self.app()["sign"]["firm_origin"], "https://sign.example.invalid")
        self.assertEqual(self.app()["licence"]["origin"], "https://licensing.lawyerxlabs.com")
        self.assertFalse(self.required())
        self.enrol.assert_not_called()

    def test_sign_stays_off_when_enrolment_fails(self):
        desktop_setup.configure_share(self.HOST)
        before = self.app()
        self.enrol.side_effect = OSError
        self.assertIn("did not accept", self.sign(**self.HOSTED))
        self.assertEqual(self.app(), before)

    def test_other_hosted_addresses_are_refused_before_the_secret_is_sent(self):
        desktop_setup.configure_share(self.HOST)
        self.sign(**self.HOSTED)
        before = self.app()
        self.enrol.reset_mock()
        for name in self.HOSTED:
            with self.assertRaises(SystemExit):
                self.sign(**{**self.HOSTED, name: "https://other.example.invalid"})
        self.enrol.assert_not_called()
        self.assertEqual(self.app(), before)

    def test_sign_uses_one_enrolled_secret_and_takes_mail_later(self):
        desktop_setup.configure_share(self.HOST)
        shown = self.sign(**self.HOSTED)
        self.assertTrue(self.required())
        self.assertNotIn(self.enrol.call_args.args[2], shown)
        self.assertIn("cannot send invitations", shown)
        self.mail({"smtp": {"host": "smtp.example.invalid"}})
        self.assertNotIn("cannot send invitations", self.sign(**self.HOSTED))
        first, second = self.enrol.call_args_list
        self.assertEqual(first, second)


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

    def test_setup_does_not_start_again_beside_the_data_of_an_earlier_stack(self):
        with tempfile.TemporaryDirectory() as directory:
            auth, state = Path(directory) / "auth", Path(directory) / "state"
            auth.mkdir()
            state.mkdir()
            with mock.patch.multiple(desktop_setup, AUTH=auth, STATE=state), mock.patch("builtins.print") as shown:
                for answer in ("", "n"):
                    with mock.patch("builtins.input", return_value=answer), self.assertRaises(SystemExit):
                        desktop_setup.confirm_new()
                self.assertIn("Move the data of an earlier setup", str(shown.mock_calls))
                with mock.patch("builtins.input", return_value="y"):
                    desktop_setup.confirm_new()
                (auth / "auth.json").write_text("{}")
                with mock.patch("builtins.input", side_effect=AssertionError):
                    desktop_setup.confirm_new()

    def test_setup_runs_only_as_the_owner_of_the_folder(self):
        with tempfile.NamedTemporaryFile() as script, mock.patch.object(desktop_setup, "__file__", script.name):
            owner = os.stat(script.name).st_uid
            for user in (0, owner + 1):
                with mock.patch.object(desktop_setup, "UID", user), self.assertRaises(SystemExit) as caught:
                    desktop_setup.main()
                self.assertIn("RUN_UID", str(caught.exception))

    def test_mail_settings_change_only_on_request(self):
        current = {"host": "old.invalid", "port": 587, "from": "a@example.invalid", "password_file": "/secret"}
        with mock.patch("builtins.input", return_value=""), mock.patch("builtins.print") as shown:
            self.assertEqual(desktop_setup.ask_new_mail(current), {})
        self.assertIn("old.invalid", str(shown.mock_calls))
        with mock.patch("builtins.input", side_effect=["y", "new.invalid", "", "b@example.invalid", ""]), \
             mock.patch("builtins.print"):
            self.assertEqual(desktop_setup.ask_new_mail(current)["smtp"]["host"], "new.invalid")

    def test_the_public_device_waits_for_funnel_and_can_be_left_for_later(self):
        ready = {"BackendState": "Running", "CertDomains": ["node-share.example.ts.net"], "Self": {"CapMap": None}}
        answers = [ready, {**ready, "Self": {"CapMap": {"funnel": None}}}]
        with mock.patch.object(desktop_setup, "tailnet_status", side_effect=answers) as status, \
             mock.patch.object(desktop_setup.time, "sleep"), mock.patch("builtins.print") as shown:
            self.assertEqual(desktop_setup.wait_for_share(), "node-share.example.ts.net")
            self.assertIn("Add Funnel to policy", str(shown.mock_calls))
            status.side_effect = KeyboardInterrupt
            self.assertIsNone(desktop_setup.wait_for_share())

    def test_waits_until_the_device_has_https(self):
        answers = [None, {"BackendState": "NeedsLogin", "AuthURL": "https://login.example.invalid/a"},
                   {"BackendState": "Running", "CertDomains": None},
                   {"BackendState": "Running", "CertDomains": ["node.example.ts.net"]}]
        with mock.patch.object(desktop_setup, "tailnet_status", side_effect=answers), \
             mock.patch.object(desktop_setup.time, "sleep"), mock.patch("builtins.print") as shown:
            self.assertEqual(desktop_setup.wait_for_tailnet(), "node.example.ts.net")
        self.assertIn("https://login.example.invalid/a", str(shown.mock_calls))

    def wait(self, seconds, waiting, **options):
        """Wait on a simulated clock. The device answers WAITING, and is ready after SECONDS. Return each message with its time."""
        clock, messages = [0], []
        ready = {"BackendState": "Running", "CertDomains": ["node.example.ts.net"], "Self": {"CapMap": {"funnel": None}}}

        def sleep(duration):
            clock[0] += duration
        with mock.patch.object(desktop_setup, "tailnet_status", side_effect=lambda _: ready if clock[0] >= seconds else waiting), \
             mock.patch.object(desktop_setup.time, "sleep", sleep), \
             mock.patch.object(desktop_setup.time, "monotonic", lambda: clock[0]), \
             mock.patch("builtins.print", side_effect=lambda text, **_: messages.append((clock[0], text))):
            desktop_setup.wait_for_tailnet(**options)
        return messages

    def test_a_long_wait_repeats_the_link(self):
        login = {"BackendState": "NeedsLogin", "AuthURL": "https://login.example.invalid/a"}
        first, *later = self.wait(100, login)
        self.assertNotIn("Still waiting", first[1])
        self.assertEqual([time for time, _ in later], [30, 60, 90])
        for _, text in later:
            self.assertIn("Still waiting", text)
            self.assertIn(login["AuthURL"], text)
        self.assertEqual(len(self.wait(20, login)), 1)

    def test_a_device_that_does_not_answer_is_not_silent(self):
        for _, text in (messages := self.wait(40, None)):
            self.assertIn("Still waiting", text)
        self.assertEqual(len(messages), 1)

    def test_only_the_public_device_has_a_second_link(self):
        login = {"BackendState": "NeedsLogin", "AuthURL": "https://login.example.invalid/a"}
        self.assertIn("second, different link", self.wait(10, login, public=True)[0][1])
        self.assertNotIn("second, different link", self.wait(10, login)[0][1])


class StepTests(unittest.TestCase):
    """The steps that a person sees. The work of each step has its own tests."""

    HOST = "node-share.example.ts.net"

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        for name in ("AUTH", "MAIL", "APP", "PLUGINS", "DRAFT_STATE"):
            folder = Path(directory.name) / name
            folder.mkdir()
            patch = mock.patch.object(desktop_setup, name, folder)
            patch.start()
            self.addCleanup(patch.stop)

    def run_guide(self, *devices):
        shown = []
        with mock.patch.multiple(desktop_setup, confirm_new=mock.DEFAULT, configure=mock.DEFAULT, configure_plugins=mock.DEFAULT,
                                 configure_share=mock.DEFAULT, configure_hosted=mock.DEFAULT,
                                 configure_capture=mock.DEFAULT, fetch_model=mock.DEFAULT) as work, \
             mock.patch.object(desktop_setup, "wait_for_tailnet", side_effect=devices), \
             mock.patch("builtins.input", side_effect=lambda question: "" if "[y/N]" in question else "synthetic"), \
             mock.patch("builtins.print", side_effect=lambda text="", **_: shown.extend(str(text).splitlines())), \
             mock.patch.object(desktop_setup.subprocess, "run", return_value=mock.Mock(returncode=0, stdout="https://link.invalid")):
            desktop_setup.guide()
        return shown, work

    def test_a_new_installation_shows_four_steps_and_the_end_of_each(self):
        shown, _ = self.run_guide("node.example.ts.net", self.HOST)
        self.assertEqual([line[:11] for line in shown if line.startswith("Step ") or line == "Done."],
                         [part for step in range(1, 5) for part in (f"Step {step} of 4", "Done.")])

    def test_share_left_for_later_is_not_shown_as_done(self):
        shown, work = self.run_guide("node.example.ts.net", KeyboardInterrupt)
        steps = [line[:11] for line in shown if line.startswith("Step ") or line == "Done."]
        self.assertEqual(steps[2:4], ["Step 2 of 4", "Step 3 of 4"])
        work["configure_share"].assert_not_called()
        work["configure"].assert_called_once()

    def test_a_repeated_run_does_not_show_the_steps_of_a_new_installation(self):
        (desktop_setup.AUTH / "auth.json").write_text("{}")
        (desktop_setup.APP / "auth-installation-id").write_text("lpa_test")
        shown, _ = self.run_guide("node.example.ts.net", self.HOST)
        self.assertNotIn("Step ", "\n".join(shown))
        self.assertNotIn("dministrator", "\n".join(shown))


class ModelServer(http.server.BaseHTTPRequestHandler):
    """A local server in place of Hugging Face, with small synthetic files."""

    def do_GET(self):
        server = self.server
        name = self.path.rsplit("/", 1)[1]
        start = int(self.headers.get("Range", "bytes=0-")[6:-1])
        server.requests.append((name, start))
        body = server.files[name][start:]
        self.send_response(206 if start else 200)
        if start:
            self.send_header("Content-Range", f"bytes {start}-{len(server.files[name]) - 1}/{len(server.files[name])}")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if server.cuts.get(name):
            server.cuts[name] -= 1
            body = body[:len(body) // 2]
        self.wfile.write(body)

    def log_message(self, *_):
        pass


class CaptureTests(unittest.TestCase):
    FILES = {"config.json": b"synthetic config", "tokenizer.json": b"synthetic tokens " * 50,
             "model.safetensors": bytes(range(256)) * 400}

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        app = Path(directory.name)
        self.settings = app / "app.json"
        self.settings.write_text(json.dumps({"listen": "x"}))
        self.folder = app / "models" / "whisper-tiny"
        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), ModelServer)
        self.server.files, self.server.requests, self.server.cuts = dict(self.FILES), [], {}
        self.addCleanup(self.server.server_close)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.shutdown)
        pins = {name: (len(body), hashlib.sha256(body).hexdigest()) for name, body in self.FILES.items()}
        self.enterContext(mock.patch.multiple(desktop_setup, APP=app, MODEL_FILES=pins, DISK_MARGIN=0,
                                              MODEL_ORIGIN=f"http://127.0.0.1:{self.server.server_port}"))
        self.enterContext(mock.patch.object(desktop_setup.time, "sleep"))
        # No proxy of this computer takes the requests to the local server.
        self.enterContext(mock.patch.dict(os.environ, {}, clear=True))

    def run_capture(self):
        with mock.patch("builtins.print") as shown:
            if desktop_setup.configure_capture():
                desktop_setup.fetch_model()
        return str(shown.mock_calls)

    def installed(self):
        return {path.name: path.read_bytes() for path in self.folder.iterdir()} if self.folder.is_dir() else {}

    def test_a_fresh_setup_turns_record_on_and_a_second_run_downloads_nothing(self):
        self.addCleanup(os.umask, os.umask(0o077))
        self.assertIn("ready", self.run_capture())
        self.assertEqual(self.installed(), self.FILES)
        written = json.loads(self.settings.read_text())
        self.assertEqual(written, {"listen": "x", "capture": desktop_setup.CAPTURE})
        self.assertTrue(all(path.stat().st_mode & 0o400 for path in (self.settings, *self.folder.iterdir())))
        self.server.requests.clear()
        self.run_capture()
        self.assertEqual(self.server.requests, [])

    def test_a_second_run_repairs_only_the_damaged_and_absent_files(self):
        self.run_capture()
        (self.folder / "config.json").unlink()
        (self.folder / "model.safetensors").write_bytes(b"x" * len(self.FILES["model.safetensors"]))
        self.server.requests.clear()
        self.run_capture()
        self.assertEqual(self.installed(), self.FILES)
        self.assertEqual({name for name, _ in self.server.requests}, {"config.json", "model.safetensors"})

    def test_an_interrupted_download_continues_where_it_stopped(self):
        self.server.cuts = {"model.safetensors": 1}
        self.run_capture()
        self.assertEqual(self.installed(), self.FILES)
        first, second = [start for name, start in self.server.requests if name == "model.safetensors"]
        self.assertGreater(second, first)

    def test_a_partial_file_stays_for_the_next_run(self):
        self.server.cuts = {"model.safetensors": 10}
        self.assertIn("docker compose run --rm init", self.run_capture())
        self.assertNotIn("model.safetensors", self.installed())
        kept = len(self.installed()["model.safetensors.part"])
        self.server.cuts, self.server.requests = {}, []
        self.run_capture()
        self.assertEqual((self.server.requests, self.installed()), ([("model.safetensors", kept)], self.FILES))

    def test_a_wrong_file_is_never_installed(self):
        self.server.files["model.safetensors"] = b"x" * len(self.FILES["model.safetensors"])
        shown = self.run_capture()
        self.assertIn("not the expected one", shown)
        self.assertEqual(set(self.installed()), {"config.json", "tokenizer.json"})
        self.assertEqual(len([name for name, _ in self.server.requests if name == "model.safetensors"]), desktop_setup.ATTEMPTS)

    def test_low_disk_downloads_nothing_and_setup_continues(self):
        with mock.patch.object(desktop_setup.shutil, "disk_usage", return_value=mock.Mock(free=10)):
            self.assertIn("too little free space", self.run_capture())
        self.assertEqual(self.server.requests, [])
        self.assertIn("capture", json.loads(self.settings.read_text()))

    def test_offline_setup_continues_and_takes_files_put_in_place_by_hand(self):
        with mock.patch.object(desktop_setup, "MODEL_ORIGIN", "http://127.0.0.1:1"):
            self.assertIn("no connection", self.run_capture())
            self.assertIn("capture", json.loads(self.settings.read_text()))
            for name, body in self.FILES.items():
                (self.folder / name).write_bytes(body)
            self.assertIn("ready", self.run_capture())

    def test_a_folder_that_setup_cannot_use_or_a_stop_by_the_person_does_not_stop_setup(self):
        self.folder.parent.write_text("not a folder")
        self.assertIn("could not use the model folder", self.run_capture())
        with mock.patch.object(desktop_setup, "download_model", side_effect=KeyboardInterrupt):
            self.assertIn("You stopped the download", self.run_capture())

    def test_a_setting_of_the_administrator_stays(self):
        for chosen in (None, {"data_dir": "/d", "model_dir": "/m"}):
            self.settings.write_text(json.dumps({"capture": chosen}))
            self.run_capture()
            self.assertEqual(json.loads(self.settings.read_text()), {"capture": chosen})
        self.assertEqual(self.server.requests, [])
        # Other data folder, our model folder: setup still repairs the model.
        chosen = {**desktop_setup.CAPTURE, "data_dir": "/d"}
        self.settings.write_text(json.dumps({"capture": chosen}))
        self.run_capture()
        self.assertEqual((json.loads(self.settings.read_text()), self.installed()), ({"capture": chosen}, self.FILES))

    def test_the_download_can_be_off(self):
        with mock.patch.dict(os.environ, {"LINCHPIN_MODEL_DOWNLOAD": "off"}):
            self.assertIn("download is off", self.run_capture())
        self.assertEqual(self.server.requests, [])


class StartHereTests(unittest.TestCase):
    def test_a_person_can_type_each_command(self):
        text = (Path(__file__).parents[1] / "pilot-start-here.txt").read_text()
        commands = [line.split() for line in text.splitlines() if line.startswith(" " * 7)]
        self.assertTrue(commands)
        for command in commands:
            self.assertIn(command[0], ("sh", "docker", "sudo", "gh"))


if __name__ == "__main__":
    unittest.main()
