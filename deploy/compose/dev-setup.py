#!/usr/bin/env python3
"""Make a new test stack from the dev images. Synthetic data only. See DEV.md."""

import argparse
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
FIXTURE = HERE.parents[1] / "services/app/tests/it/plugin-activation-receipts.json"
CONFIG = "/instance/config"
MAIL_FILE = "/instance/mail/mail.json"
MAIL = {"smtp": {"host": "127.0.0.1", "port": 1025, "tls": "plain", "from": "auth@example.invalid"}}
FOLDERS = ("mail-config", "auth-config", "auth-state", "app-config", "plugins-config", "plugins-state/receipt",
           "plugins-state/draft-receipt", "plugins-vault-key", "draft-config", "draft-state", "draft-package",
           "canlii-token", "canlii-tls")


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n")


def parse_host(value):
    """Split HOST[:PORT] and refuse names that Auth or the environment file cannot use."""
    match = re.fullmatch(r"((?:[a-z0-9-]+\.){2,}[a-z]+)(?::([1-9][0-9]{0,4}))?", value)
    if not match or match[2] == "443":
        raise argparse.ArgumentTypeError("use a lowercase DNS name, with a port only if it is not 443")
    return value, match[1]


def auth_config(staff, name):
    origin = f"https://{staff}"
    return {
        "server_address": origin,
        "rp_id": name,
        "allowed_origins": [origin],
        "tls": "private_firm",
        "private_tls": {"certificate": f"{CONFIG}/auth-cert.pem", "key": f"{CONFIG}/auth-key.pem",
                        "ca": f"{CONFIG}/ca.pem"},
        "bind_address": "127.0.0.1:8443",
        "staff_bind_address": "127.0.0.1:8080",
        "data_directory": "/instance/state",
        "mail_file": MAIL_FILE,
    }


def app_config(staff, auth_id, ai_id):
    return {
        "listen": "127.0.0.1:7000",
        "auth_origin": "https://127.0.0.1:8443",
        "auth_ca_file": f"{CONFIG}/ca.pem",
        "auth_installation_id": auth_id,
        "audience": "linchpin:app:session",
        "service_credential_file": f"{CONFIG}/app.credential",
        "assistant": {"management": {"credential_file": f"{CONFIG}/ai-management.credential",
                                     "installation_id": ai_id}},
        "expected_hostname": staff,
        "mail_file": MAIL_FILE,
        "plugins": {"origin": "http://127.0.0.1:8784",
                    "credential_file": f"{CONFIG}/plugins-management.credential",
                    "staff_credential_file": f"{CONFIG}/plugins-staff.credential"},
        "draft": {"origin": "http://127.0.0.1:8098",
                  "credential_file": f"{CONFIG}/draft-staff.credential",
                  "editor_dir": "/opt/linchpin/draft-editor"},
    }


def plugins_config(name, auth_id, product_id, receipts):
    return {
        "listen": "127.0.0.1:8784",
        "database": "/instance/state/plugins.db",
        "auth_origin": "https://127.0.0.1:8443",
        "auth_ca_file": f"{CONFIG}/ca.pem",
        "auth_installation_id": auth_id,
        "product_installation_id": product_id,
        "management_credential_file": f"{CONFIG}/management.credential",
        "staff_credential_file": f"{CONFIG}/staff.credential",
        "deployment_id": receipts["deployment"],
        "receipt_file": "/instance/state/receipt/module.lm1",
        "receipt_keys": {receipts["key_id"]: receipts["public_key"]},
        "backends": {"firm.canlii": {"destination": f"https://{name}:8444/v2/action",
                                     "credential_file": "/instance/canlii-token/token"}},
        "canlii_key_mount": "/instance/canlii-key",
        "vault_key_file": "/instance/vault-key/plugin-vault.key",
        "draft": {"receipt_file": "/instance/state/draft-receipt/module.lm1",
                  "manifest_file": "/instance/draft-package/manifest.json",
                  "signature_file": "/instance/draft-package/manifest.sig",
                  "access_credential_file": f"{CONFIG}/draft-access.credential"},
    }


def draft_config(auth_id, product_id):
    return {
        "listen": "127.0.0.1:8098",
        "state_dir": "/instance/state",
        "auth_origin": "https://127.0.0.1:8443",
        "auth_ca_file": f"{CONFIG}/ca.pem",
        "auth_installation_id": auth_id,
        "product_installation_id": product_id,
        "auth_credential_file": f"{CONFIG}/staff.credential",
        "plugins_origin": "http://127.0.0.1:8784",
        "plugins_credential_file": f"{CONFIG}/draft-access.credential",
    }


def openssl(folder, *arguments):
    subprocess.run(["openssl", *arguments], cwd=folder, check=True, stderr=subprocess.PIPE)


def make_tls(stack, name):
    ca = stack / "tls-ca"
    ca.mkdir()
    openssl(ca, "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "3650",
            "-subj", "/CN=linchpin-dev-ca", "-keyout", "ca-key.pem", "-out", "ca.pem")
    openssl(ca, "req", "-new", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=linchpin-auth",
            "-keyout", "../auth-config/auth-key.pem", "-out", "auth.csr")
    (ca / "auth.ext").write_text("subjectAltName=IP:127.0.0.1\n")
    openssl(ca, "x509", "-req", "-in", "auth.csr", "-CA", "ca.pem", "-CAkey", "ca-key.pem",
            "-CAcreateserial", "-days", "825", "-extfile", "auth.ext", "-out", "../auth-config/auth-cert.pem")
    for folder in ("auth-config", "app-config", "plugins-config", "draft-config"):
        shutil.copyfile(ca / "ca.pem", stack / folder / "ca.pem")
    # A placeholder, so that the edge starts. The plugin service refuses it until the
    # operator puts a public certificate in its place.
    openssl(stack / "canlii-tls", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "825",
            "-subj", "/CN=placeholder", "-addext", f"subjectAltName=DNS:{name}",
            "-keyout", "key.pem", "-out", "cert.pem")


def compose(stack, *arguments, **options):
    subprocess.run(["docker", "compose", *arguments], cwd=stack, check=True, **options)


def mint(stack, audience, product_id, target):
    """Make one Auth service credential and move it to its folder."""
    compose(stack, "--profile", "setup", "run", "--rm", "--no-deps", "--entrypoint", "/opt/linchpin/bin/auth-server",
            "init", "admission", "credential", "--data-dir", "/instance/state", "--audience", audience,
            "--product-installation-id", product_id, "--out", "/instance/app/new.credential",
            stdout=subprocess.DEVNULL)
    (stack / "app-config/new.credential").replace(stack / target)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stack", type=Path, help="new folder for the stack, outside Git")
    parser.add_argument("--project", required=True, help="unique Compose project name")
    parser.add_argument("--staff-host", required=True, type=parse_host, metavar="HOST[:PORT]",
                        help="HTTPS name, and port if not 443, that the browser uses")
    parser.add_argument("--auth-port", required=True, type=int)
    parser.add_argument("--app-port", required=True, type=int)
    parser.add_argument("--mail-port", required=True, type=int)
    parser.add_argument("--tag", default="dev", help="image tag: dev or sha-<full commit>")
    args = parser.parse_args()
    if os.getuid() == 0:
        sys.exit("Run this as the user that will own the stack, not as root.")
    staff, name = args.staff_host
    stack = args.stack.resolve()
    receipts = json.loads(FIXTURE.read_text())

    os.umask(0o077)
    # An existing folder stops the setup. It never replaces an earlier stack.
    stack.mkdir(parents=True)
    for folder in FOLDERS:
        (stack / folder).mkdir(parents=True)
    for file in ("compose.yaml", "compose.dev.yaml", "edge.conf", "edge.dev.conf", "bootstrap.sh"):
        shutil.copyfile(HERE / file, stack / file)
    environment = {
        "COMPOSE_PROJECT_NAME": args.project,
        "COMPOSE_FILE": "compose.yaml:compose.dev.yaml",
        "LINCHPIN_IMAGE": "not-used-by-compose.dev.yaml",
        "LINCHPIN_DEV_TAG": args.tag,
        "RUN_UID": os.getuid(),
        "RUN_GID": os.getgid(),
        "AUTH_HOST_PORT": args.auth_port,
        "APP_HOST_PORT": args.app_port,
        "MAIL_HOST_PORT": args.mail_port,
        "CANLII_TLS_NAME": name,
    }
    (stack / ".env").write_text("".join(f"{key}={value}\n" for key, value in environment.items()))
    make_tls(stack, name)
    write_json(stack / "mail-config/mail.json", MAIL)
    write_json(stack / "auth-config/auth.json", auth_config(staff, name))
    (stack / "canlii-token/token").write_text(secrets.token_hex(32) + "\n")
    (stack / "plugins-state/receipt/module.lm1").write_text(receipts["first"])

    compose(stack, "--profile", "setup", "run", "--rm", "--interactive=false",
            "-e", "ADMIN_EMAIL=admin@example.invalid", "-e", "ADMIN_NAME=Test Admin", "init")
    auth_id = (stack / "app-config/auth-installation-id").read_text().strip()
    product_id = "lps_" + secrets.token_hex(16)
    for role in ("management", "staff"):
        audience = f"linchpin:plugins:{role}"
        mint(stack, audience, auth_id, f"app-config/plugins-{role}.credential")
        mint(stack, audience, product_id, f"plugins-config/{role}.credential")
    ai_id = "lps_" + secrets.token_hex(16)
    mint(stack, "linchpin:ai:management", ai_id, "app-config/ai-management.credential")
    draft_id = "lps_" + secrets.token_hex(16)
    mint(stack, "linchpin:draft:staff", auth_id, "app-config/draft-staff.credential")
    mint(stack, "linchpin:draft:staff", draft_id, "draft-config/staff.credential")
    # Only the Draft service and the plugin service know this credential. Auth does not.
    access = secrets.token_hex(32) + "\n"
    for folder in ("plugins-config", "draft-config"):
        (stack / folder / "draft-access.credential").write_text(access)
    write_json(stack / "draft-config/draft.json", draft_config(auth_id, draft_id))
    write_json(stack / "app-config/app.json", app_config(staff, auth_id, ai_id))
    write_json(stack / "plugins-config/plugins.json", plugins_config(name, auth_id, product_id, receipts))
    print(f"The stack is ready. Go to {stack} and run: docker compose up -d --wait")


if __name__ == "__main__":
    main()
