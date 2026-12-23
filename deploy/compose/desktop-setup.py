"""Prepare Docker-owned volumes and reuse the offline Auth bootstrap."""

import fcntl
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

AUTH = Path("/instance/config")
APP = Path("/instance/app")
STATE = Path("/instance/state")
SETUP = Path("/instance/setup")
UID = 10001


def write(path, value):
    temporary = path.with_suffix(path.suffix + ".tmp")
    temporary.write_bytes(value)
    temporary.replace(path)


def write_json(path, value):
    write(path, json.dumps(value, indent=2).encode() + b"\n")


def prepare_tls():
    # Never overwrite existing TLS material: a retry after partial setup
    # (e.g. TLS written but auth.json not yet published) must preserve the
    # existing CA and certificate for diagnosis instead of replacing them.
    for path in (AUTH / "ca.pem", AUTH / "auth-key.pem", AUTH / "auth-cert.pem", APP / "ca.pem"):
        if path.exists():
            sys.exit(
                f"Existing TLS file {path} found. Preserve the existing "
                "TLS material and diagnose the partial setup instead of "
                "regenerating the CA."
            )
    with tempfile.TemporaryDirectory(dir=SETUP) as directory:
        paths = Path(directory)

        def openssl(*arguments):
            subprocess.run(["openssl", *arguments], cwd=paths, check=True, stderr=subprocess.PIPE)

        openssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "3650",
                "-subj", "/CN=linchpin-local-ca", "-keyout", "ca-key.pem", "-out", "ca.pem")
        openssl("req", "-new", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=linchpin-auth",
                "-keyout", "auth-key.pem", "-out", "auth.csr")
        (paths / "auth.ext").write_text("subjectAltName=IP:127.0.0.1\n")
        openssl("x509", "-req", "-in", "auth.csr", "-CA", "ca.pem", "-CAkey", "ca-key.pem",
                "-CAcreateserial", "-days", "825", "-extfile", "auth.ext", "-out", "auth-cert.pem")
        write(SETUP / "ca-key.pem", (paths / "ca-key.pem").read_bytes())
        for name in ("ca.pem", "auth-key.pem", "auth-cert.pem"):
            write(AUTH / name, (paths / name).read_bytes())
        write(APP / "ca.pem", (paths / "ca.pem").read_bytes())


def main():
    os.umask(0o077)
    for directory in (AUTH, APP, STATE, SETUP):
        if directory.stat().st_uid == 0 and not any(directory.iterdir()):
            directory.chmod(0o700)
            os.chown(directory, UID, UID)
    os.setgroups([])
    os.setgid(UID)
    os.setuid(UID)

    if sys.argv[1:] == ["--status"]:
        status()
        return
    with (SETUP / ".install.lock").open("w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            sys.exit("Another Linchpin setup is running.")
        configure(json.load(sys.stdin))


def status():
    print(json.dumps({
        "configured": (AUTH / "auth.json").is_file(),
        "initialized": (APP / "auth-installation-id").is_file(),
    }))


def email_setting(settings):
    """The Auth mail setting: an SMTP relay, or mail explicitly off."""
    if settings.get("email") == "disabled":
        return "disabled"
    if "smtp" not in settings:
        sys.exit("Give an SMTP relay, or choose to run with email off.")
    smtp = {key: settings["smtp"][key] for key in ("host", "port", "tls", "from")}
    if not smtp["host"] or not smtp["from"] or not 1 <= smtp["port"] <= 65535:
        sys.exit("A valid SMTP relay and sender are required.")
    if settings["smtp"].get("username"):
        password = settings["smtp"].get("password")
        if not password:
            sys.exit("An SMTP password is required with an SMTP username.")
        write(AUTH / "smtp-password", password.encode())
        smtp.update(username=settings["smtp"]["username"], password_file="/instance/config/smtp-password")
    return {"smtp": smtp}


def publish(auth_config, value):
    """Replace the Auth configuration only after Auth accepts the new one."""
    candidate = AUTH / "auth.json.candidate"
    write_json(candidate, value)
    subprocess.run(
        ["/opt/linchpin/bin/auth-server", "check-config", "--config", str(candidate)],
        check=True,
    )
    candidate.replace(auth_config)


def configure(settings):
    auth_config = AUTH / "auth.json"
    app_config = APP / "app.json"
    host = settings["hostname"]
    if not re.fullmatch(r"[a-z0-9-]+\.[a-z0-9-]+\.ts\.net", host):
        sys.exit("Expected the enrolled node's .ts.net DNS name.")
    origin = f"https://{host}"
    if auth_config.is_file():
        current = json.loads(auth_config.read_text())
        if current["server_address"] != origin:
            sys.exit("Auth belongs to another hostname. Preserve the existing volumes.")
        # Only a stack that runs with email off takes a relay later.
        if current["email_delivery"] == "disabled" and "smtp" in settings:
            publish(auth_config, {**current, "email_delivery": email_setting(settings)})
    else:
        email = email_setting(settings)
        prepare_tls()
        publish(auth_config, {
            "server_address": origin,
            "rp_id": host.split(".", 1)[1],
            "allowed_origins": [origin],
            "tls": "private_firm",
            "private_tls": {
                "certificate": "/instance/config/auth-cert.pem",
                "key": "/instance/config/auth-key.pem",
                "ca": "/instance/config/ca.pem",
            },
            "bind_address": "127.0.0.1:8443",
            "staff_bind_address": "127.0.0.1:8080",
            "data_directory": "/instance/state",
            "email_delivery": email,
        })

    subprocess.run(
        ["/bin/sh", "/instance/bootstrap.sh"],
        env={**os.environ, "ADMIN_NAME": settings.get("admin_name", ""),
             "ADMIN_EMAIL": settings.get("admin_email", "")},
        check=True,
    )
    if not app_config.exists():
        write_json(app_config, {
            "listen": "127.0.0.1:7000",
            "auth_origin": "https://127.0.0.1:8443",
            "auth_ca_file": "/instance/config/ca.pem",
            "auth_installation_id": (APP / "auth-installation-id").read_text().strip(),
            "audience": "linchpin:app:session",
            "service_credential_file": "/instance/config/app.credential",
            "expected_hostname": host,
        })


if __name__ == "__main__":
    main()
