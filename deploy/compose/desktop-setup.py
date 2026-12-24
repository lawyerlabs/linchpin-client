"""Guided Docker Desktop setup. Run it with `docker compose run --rm init`.

It connects the Tailscale device, asks for the settings, prepares the
Docker-owned volumes, reuses the offline Auth bootstrap and prints the first
administrator's link. A repeated run continues or adds the mail settings.
"""

import fcntl
import getpass
import http.client
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import sys
import tempfile
import time

AUTH = Path("/instance/config")
APP = Path("/instance/app")
APP_STATE = Path("/instance/app-state")
STATE = Path("/instance/state")
SETUP = Path("/instance/setup")
UID = 10001
TAILNET_SOCKET = "/run/linchpin-tailscale/tailscaled.sock"
AUTH_SERVER = "/opt/linchpin/bin/auth-server"


def write(path, value):
    temporary = path.with_suffix(path.suffix + ".tmp")
    temporary.write_bytes(value)
    temporary.replace(path)


def write_json(path, value):
    write(path, json.dumps(value, indent=2).encode() + b"\n")


def prepare_tls():
    # Never overwrite existing TLS material. A retry uses a complete set, for
    # example after Auth refused the mail settings. A partial set stays as it
    # is, for diagnosis. APP / "ca.pem" is written last.
    paths = (AUTH / "ca.pem", AUTH / "auth-key.pem", AUTH / "auth-cert.pem", APP / "ca.pem")
    if all(path.exists() for path in paths):
        return
    for path in paths:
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
    for directory in (AUTH, APP, APP_STATE, STATE, SETUP):
        if directory.stat().st_uid == 0 and not any(directory.iterdir()):
            directory.chmod(0o700)
            os.chown(directory, UID, UID)
    os.setgroups([])
    os.setgid(UID)
    os.setuid(UID)

    if not sys.stdin.isatty():
        sys.exit("Run this in your own terminal: docker compose run --rm init")
    with (SETUP / ".install.lock").open("w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            sys.exit("Another Linchpin setup is running.")
        try:
            guide()
        except (KeyboardInterrupt, EOFError):
            sys.exit("\nSetup stopped. Run the same command to continue.")
        except subprocess.CalledProcessError:
            sys.exit("Setup did not finish. Read the message above, then run the same command again.")


def tailnet_status():
    """Ask the Tailscale device for its status, or None if it does not answer yet."""
    connection = http.client.HTTPConnection("local-tailscaled.sock")
    try:
        with socket.socket(socket.AF_UNIX) as connection.sock:
            connection.sock.settimeout(5)
            connection.sock.connect(TAILNET_SOCKET)
            connection.request("GET", "/localapi/v0/status")
            return json.load(connection.getresponse())
    except (OSError, http.client.HTTPException, ValueError):
        return None


def wait_for_tailnet():
    """Show what the person must do in Tailscale, and return the device's DNS name."""
    print("Connecting to Tailscale...", flush=True)
    shown = None
    while True:
        status = tailnet_status() or {}
        message = None
        if status.get("BackendState") == "Running":
            if status.get("CertDomains"):
                return status["CertDomains"][0]
            message = ("HTTPS is off in your tailnet. Turn on MagicDNS and HTTPS certificates here:\n"
                       "  https://login.tailscale.com/admin/dns")
        elif status.get("AuthURL"):
            message = f"Open this page and add the Linchpin device to your firm's tailnet:\n  {status['AuthURL']}"
        elif status.get("BackendState") == "NeedsMachineAuth":
            message = ("A Tailscale administrator must approve the Linchpin device here:\n"
                       "  https://login.tailscale.com/admin/machines")
        if message and message != shown:
            print(f"\n{message}\nSetup continues when this is done.", flush=True)
            shown = message
        time.sleep(2)


def ask(question):
    while not (answer := input(f"{question}: ").strip()):
        pass
    return answer


def ask_mail():
    """Ask for the mail server. Without one, the answer is an explicit email-off."""
    print("\nLinchpin emails sign-in codes and security notices. You can add email later.\n"
          "Until then, only a person with a passkey can sign in, new staff cannot sign in,\n"
          "and a lost passkey cannot be replaced.")
    if input("Set up email now? [y/N]: ").strip().lower() not in ("y", "yes"):
        return {"email": "disabled"}
    smtp = {"host": ask("Mail server (SMTP host)"), "tls": "starttls"}
    while not (port := input("Port [587]: ").strip() or "587").isdecimal():
        print("The port must be a number.")
    smtp.update(port=int(port), **{"from": ask("Send mail from this address")})
    username = input("Mail username (blank if the server needs none): ").strip()
    if username:
        smtp.update(username=username, password=getpass.getpass("Mail password (not shown): "))
    return {"smtp": smtp}


def guide():
    settings = {"hostname": wait_for_tailnet()}
    print(f"\nLinchpin's address is https://{settings['hostname']}")
    auth_config = AUTH / "auth.json"
    configured = auth_config.is_file()
    if not (APP / "auth-installation-id").is_file():
        settings["admin_name"] = ask("\nFirst administrator's name")
        settings["admin_email"] = ask("First administrator's email")
    if not configured or json.loads(auth_config.read_text())["email_delivery"] == "disabled":
        settings.update(ask_mail())
    print()
    configure(settings)

    print("\nSetup is complete. Start Linchpin with this command:\n  docker compose up -d")
    if configured and "smtp" in settings:
        print("If Linchpin was already running, load the mail settings:\n  docker compose restart auth")
    link = subprocess.run([AUTH_SERVER, "bootstrap-link", "--config", str(auth_config)],
                          capture_output=True, text=True)
    if link.returncode == 0:
        print(f"\nThen open this link to make your passkey and sign in:\n\n  {link.stdout.strip()}\n\n"
              "It works once, for 15 minutes. Do not share it.\n"
              "For a new link: docker compose run --rm admin-link")
    else:
        # Expected after the first completed sign-in.
        print(link.stderr.strip().removeprefix("error: "))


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


def check(value):
    """Write a candidate Auth configuration, and stop if Auth refuses it."""
    candidate = AUTH / "auth.json.candidate"
    write_json(candidate, value)
    subprocess.run([AUTH_SERVER, "check-config", "--config", str(candidate)],
                   check=True, stdout=subprocess.DEVNULL)
    return candidate


def configure(settings):
    auth_config = AUTH / "auth.json"
    app_config = APP / "app.json"
    host = settings["hostname"]
    if not re.fullmatch(r"[a-z0-9-]+\.[a-z0-9-]+\.ts\.net", host):
        sys.exit("Expected the enrolled node's .ts.net DNS name.")
    origin = f"https://{host}"
    candidate = None
    if auth_config.is_file():
        current = json.loads(auth_config.read_text())
        if current["server_address"] != origin:
            sys.exit("Auth belongs to another hostname. Preserve the existing volumes.")
        wanted = {**current, "staff_proxy": "tailscale_serve"}
        # Only a stack that runs with email off takes a relay later.
        if current["email_delivery"] == "disabled" and "smtp" in settings:
            wanted["email_delivery"] = email_setting(settings)
        if wanted != current:
            check(wanted).replace(auth_config)
    else:
        email = email_setting(settings)
        prepare_tls()
        candidate = check({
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
            "staff_proxy": "tailscale_serve",
            "data_directory": "/instance/state",
            "email_delivery": email,
        })

    subprocess.run(
        ["/bin/sh", "/instance/bootstrap.sh"],
        env={**os.environ, "ADMIN_NAME": settings.get("admin_name", ""),
             "ADMIN_EMAIL": settings.get("admin_email", "")},
        check=True, stdout=subprocess.DEVNULL,
    )
    # Publish this last. An Auth container that is already running restarts until
    # it finds its configuration, and it must not open the store before this point.
    if candidate:
        candidate.replace(auth_config)
    # Firm details need a private writable directory. Without the hosted Sign
    # settings, this block turns nothing else on, and the app does not read module_dir.
    sign = {"module_dir": "/opt/linchpin/sign", "state_dir": str(APP_STATE)}
    if app_config.exists():
        # A stack from an earlier release has no firm details. Keep every other setting.
        current = json.loads(app_config.read_text())
        if "sign" not in current:
            write_json(app_config, {**current, "sign": sign})
    else:
        write_json(app_config, {
            "listen": "127.0.0.1:7000",
            "auth_origin": "https://127.0.0.1:8443",
            "auth_ca_file": "/instance/config/ca.pem",
            "auth_installation_id": (APP / "auth-installation-id").read_text().strip(),
            "audience": "linchpin:app:session",
            "service_credential_file": "/instance/config/app.credential",
            "expected_hostname": host,
            "sign": sign,
        })


if __name__ == "__main__":
    main()
