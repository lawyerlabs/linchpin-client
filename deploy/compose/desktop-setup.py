"""Guided setup. Run it with `docker compose run --rm init`.

It connects the Tailscale devices, asks for the settings, prepares the
data folders, reuses the offline Auth bootstrap, sets up Share and
prints the first administrator's link. A repeated run continues, adds Share or
Sign, adds or changes the mail settings, or downloads the speech model again.
"""

import base64
import fcntl
import getpass
import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import uuid

AUTH = Path("/instance/config")
# The mail setting of the firm. Auth and the app read the same files at the same path.
MAIL = Path("/instance/mail")
APP = Path("/instance/app")
APP_STATE = Path("/instance/app-state")
STATE = Path("/instance/state")
SETUP = Path("/instance/setup")
SHARE = Path("/instance/share")
SHARE_STATE = Path("/instance/share-state")
PLUGINS = Path("/instance/plugins")
PLUGINS_STATE = Path("/instance/plugins-state")
DRAFT = Path("/instance/draft")
DRAFT_STATE = Path("/instance/draft-state")
# A plugin backend reads the folder with its name, and its proxy the folder with "-tls". Both are parts of the
# plugin configuration, so a backup has them. LegalX is optional: compose.legalx.yaml adds it to the stack.
CANLII, LEGALX = "canlii", "legalx"
# The settings and the data of the apps that a firm downloads separately, and their signed manifests.
# Setup always prepares them. linchpin-stack adds an app later, and changes no setting of Linchpin.
APPS, APP_PACKAGES = Path("/instance/apps"), Path("/instance/app-packages")
# The staff app downloads an app to the first folder. The installer on this computer answers in the second one.
APP_DOWNLOADS, APP_STATUS = Path("/instance/app-downloads"), Path("/instance/app-status")
# The services write to these. Setup only makes them private.
SERVICE_FOLDERS = (*(Path("/instance") / name for name in ("plugins-vault-key", "draft-state", "draft-package")),
                   APPS, APP_PACKAGES, APP_DOWNLOADS, APP_STATUS)
UID, GID = (int(os.environ.get(name, 10001)) for name in ("RUN_UID", "RUN_GID"))
TAILNET_SOCKET = "/run/linchpin-tailscale/tailscaled.sock"
SHARE_TAILNET_SOCKET = "/run/linchpin-share-tailscale/tailscaled.sock"
AUTH_SERVER = "/opt/linchpin/bin/auth-server"
SHARE_SERVER = "/opt/linchpin/bin/share-server"
# Tailscale passes connections for any port of the staff device to 127.0.0.1. Nothing may
# listen there, so that Tailscale Serve, which names the device, is the only way in.
LOOPBACK = "127.0.0.2"
# Linchpin's hosted services. .env can name others, and a saved address stays. licensing.lawyerxlabs.com
# stays live for the deployments that have it saved.
LICENCE_ORIGIN = "https://licensing.linchpinpractice.com"
SIGN_ORIGIN = "https://sign-api.linchpinpractice.com"
# Record (Capture) turns speech into text on this computer. The app has no network for it, so setup downloads
# the model, at a fixed revision. Each file has its size in bytes and its SHA-256.
MODEL_ORIGIN = "https://huggingface.co"
MODEL_PATH = "/openai/whisper-tiny/resolve/169d4a4341b33bc18d8881c4b69c2e104e1cc0af"
MODEL_FILES = {
    "config.json": (1983, "ffdccec4f3211f4c63310f2b7098f309fe70f3952cedc5e4d11e43f5b2379b98"),
    "tokenizer.json": (2480466, "27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566"),
    "model.safetensors": (151061672, "7ebd0e69e78190ffe1438491fa05cc1f5c1aa3a4c4db3bc1723adbb551ea2395"),
}
# The setting that setup writes. The paths are the ones that the app sees.
CAPTURE = {"data_dir": "/instance/app-state/capture", "model_dir": "/instance/config/models/whisper-tiny"}
# Free space that must remain on the disk after the download.
DISK_MARGIN = 256 * 1024 * 1024
ATTEMPTS, TIMEOUT = 3, 60
# Seconds between two "Still waiting" messages.
WAIT_NOTICE = 30
AUTH_ORIGIN = f"https://{LOOPBACK}:8443"


def write(path, value):
    temporary = path.with_suffix(path.suffix + ".tmp")
    temporary.write_bytes(value)
    temporary.replace(path)


def write_json(path, value):
    write(path, json.dumps(value, indent=2).encode() + b"\n")


def openssl(directory, *arguments):
    subprocess.run(["openssl", *arguments], cwd=directory, check=True, stderr=subprocess.PIPE)


def sign_certificate(directory, name, days, host=None):
    """Make NAME-key.pem and NAME-cert.pem for a loopback listener or a host, from the CA in this directory."""
    openssl(directory, "req", "-new", "-newkey", "rsa:2048", "-nodes", "-subj", f"/CN=linchpin-{name}",
            "-keyout", f"{name}-key.pem", "-out", f"{name}.csr")
    (directory / f"{name}.ext").write_text(f"subjectAltName={f'DNS:{host}' if host else f'IP:{LOOPBACK}'}\n")
    openssl(directory, "x509", "-req", "-in", f"{name}.csr", "-CA", "ca.pem", "-CAkey", "ca-key.pem",
            "-CAcreateserial", "-days", days, "-extfile", f"{name}.ext", "-out", f"{name}-cert.pem")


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
        openssl(paths, "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "3650",
                "-subj", "/CN=linchpin-local-ca", "-keyout", "ca-key.pem", "-out", "ca.pem")
        sign_certificate(paths, "auth", "825")
        write(SETUP / "ca-key.pem", (paths / "ca-key.pem").read_bytes())
        for name in ("ca.pem", "auth-key.pem", "auth-cert.pem"):
            write(AUTH / name, (paths / name).read_bytes())
        write(APP / "ca.pem", (paths / "ca.pem").read_bytes())


def renew_certificate(directory, name, host=None):
    """Replace a listener's certificate that is absent, for another address, or near its end."""
    in_90_days = str(int(time.time()) + 90 * 24 * 3600)
    if subprocess.run(["openssl", "verify", "-CAfile", str(AUTH / "ca.pem"), *(["-verify_hostname", host] if host else ["-verify_ip", LOOPBACK]),
                       "-attime", in_90_days, str(directory / f"{name}-cert.pem")],
                      stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode == 0:
        return
    with tempfile.TemporaryDirectory(dir=SETUP) as temporary:
        paths = Path(temporary)
        (paths / "ca.pem").write_bytes((AUTH / "ca.pem").read_bytes())
        (paths / "ca-key.pem").write_bytes((SETUP / "ca-key.pem").read_bytes())
        sign_certificate(paths, name, "825", host)
        for file in ("ca.pem", f"{name}-key.pem", f"{name}-cert.pem"):
            write(directory / file, (paths / file).read_bytes())


def move_listener(current, key):
    """An earlier stack listens on 127.0.0.1. Keep an address that a person chose."""
    earlier = {"bind_address": "127.0.0.1:8443", "staff_bind_address": "127.0.0.1:8080",
               "listen": "127.0.0.1:7000", "auth_origin": "https://127.0.0.1:8443"}
    if current.get(key) == earlier[key]:
        current[key] = earlier[key].replace("127.0.0.1", LOOPBACK)


def own_folders():
    """If the stack started before setup, Docker made these folders for root. Give each empty one to the user of the stack."""
    inner = {name for backend in (CANLII, LEGALX) for name in (backend, f"{backend}-tls")}
    for directory in (AUTH, MAIL, APP, APP_STATE, STATE, SETUP, SHARE, SHARE_STATE, PLUGINS, PLUGINS_STATE, DRAFT, *SERVICE_FOLDERS):
        known = inner if directory == PLUGINS else ()
        if directory.stat().st_uid == 0 and all(path.name in known for path in directory.iterdir()):
            directory.chmod(0o700)
            os.chown(directory, UID, GID)
    # Setup has no right to open a private folder of another user, also as root. Thus open the inner folders as that user.
    os.seteuid(UID)
    try:
        folders = [os.open(PLUGINS / name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW) for name in inner if (PLUGINS / name).is_dir()]
    finally:
        os.seteuid(0)
    for folder in folders:
        if os.fstat(folder).st_uid == 0 and not os.listdir(folder):
            os.fchmod(folder, 0o700)
            os.fchown(folder, UID, GID)
        os.close(folder)


def main():
    os.umask(0o077)
    owner = Path(__file__).stat().st_uid
    if UID == 0 or owner not in (0, UID):
        # Only its owner can manage the stack folder, and linchpin-stack reads the settings in it.
        sys.exit(f"In .env, set RUN_UID and RUN_GID to the user that owns this folder{f': {owner}' if owner else ', not to root'}.")
    own_folders()
    os.setgroups([])
    os.setgid(GID)
    os.setuid(UID)

    if not sys.stdin.isatty():
        sys.exit("Run this in your own terminal: docker compose run --rm init")
    with (SETUP / ".install.lock").open("w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            sys.exit("Another Linchpin setup is running.")
        guard = Path("/instance/restore-guard")
        if (SETUP / ".restore-incomplete").exists() or (guard / ".restore-incomplete").exists():
            sys.exit("A restore or a move of data did not finish. Run that command again.")
        try:
            guide()
        except (KeyboardInterrupt, EOFError):
            sys.exit("\nSetup stopped. Run the same command to continue.")
        except subprocess.CalledProcessError:
            sys.exit("Setup did not finish. Read the message above, then run the same command again.")


def begin(step, title, new):
    """Show the start of a step. A repeated run does not do each step, so it shows no numbers."""
    print(f"\nStep {step} of 4: {title}" if new else f"\n{title[0].upper()}{title[1:]}", flush=True)


def done():
    print("Done.", flush=True)


def tailnet_status(device):
    """Ask the Tailscale device for its status, or None if it does not answer yet."""
    connection = http.client.HTTPConnection("local-tailscaled.sock")
    try:
        with socket.socket(socket.AF_UNIX) as connection.sock:
            connection.sock.settimeout(5)
            connection.sock.connect(device)
            connection.request("GET", "/localapi/v0/status")
            return json.load(connection.getresponse())
    except (OSError, http.client.HTTPException, ValueError):
        return None


def wait_for_tailnet(device=TAILNET_SOCKET, name="Linchpin", public=False):
    """Show what the person must do in Tailscale, and return the device's DNS name."""
    shown, last = None, time.monotonic()
    while True:
        status = tailnet_status(device) or {}
        message = link = None
        if status.get("BackendState") == "Running":
            if not status.get("CertDomains"):
                message = "HTTPS is off in your tailnet. Turn on MagicDNS and HTTPS certificates here:"
                link = "https://login.tailscale.com/admin/dns"
            elif public and "funnel" not in ((status.get("Self") or {}).get("CapMap") or {}):
                message = ("Your tailnet does not permit a public address (Tailscale Funnel).\n"
                           "A Tailscale administrator must open this page, expand Funnel, and select\n"
                           "\"Add Funnel to policy\":")
                link = "https://console.tailscale.com/admin/acls"
            else:
                return status["CertDomains"][0]
        elif status.get("AuthURL"):
            message = ("This is a second, different link.\n" if public else "") + \
                f"Open this page and add the {name} device to your firm's tailnet:"
            link = status["AuthURL"]
        elif status.get("BackendState") == "NeedsMachineAuth":
            message = f"A Tailscale administrator must approve the {name} device here:"
            link = "https://login.tailscale.com/admin/machines"
        if link and (message, link) != shown:
            print(f"\n{message}\n  {link}\nSetup continues when this is done.", flush=True)
            shown, last = (message, link), time.monotonic()
        elif time.monotonic() - last >= WAIT_NOTICE:
            print(f"Still waiting. Open this page:\n  {link}" if link else "Still waiting for Tailscale.", flush=True)
            last = time.monotonic()
        time.sleep(2)


def wait_for_share():
    """Return the public device's DNS name, or None if the person leaves Share for later."""
    try:
        print("The people who receive files from your firm open them at the address of this device\n"
              "on the internet, without Tailscale. It serves only those pages.\n"
              "To set up Share later, press Ctrl+C now.", flush=True)
        return wait_for_tailnet(SHARE_TAILNET_SOCKET, "Linchpin Share", public=True)
    except KeyboardInterrupt:
        print("\nShare is not set up. To set it up, run this command again.")
        return None


def ask(question):
    while not (answer := input(f"{question}: ").strip()):
        pass
    return answer


def ask_mail():
    """Ask for the mail server. Without one, the answer is an explicit email-off."""
    print("\nLinchpin emails sign-in codes and security notices. You can add email later.\n"
          "Until then, only a person with a passkey can sign in, new staff cannot sign in,\n"
          "and email cannot be used to recover access.")
    if input("Set up email now? [y/N]: ").strip().lower() not in ("y", "yes"):
        return {"email": "disabled"}
    return ask_relay()


def ask_new_mail(smtp):
    """Show the mail server in use, and ask for another one only if the person wants to change it."""
    print(f"\nLinchpin sends mail from {smtp['from']} through {smtp['host']}, port {smtp['port']}.")
    if input("Change the mail settings? [y/N]: ").strip().lower() not in ("y", "yes"):
        return {}
    return ask_relay()


def ask_relay():
    smtp = {"host": ask("Mail server (SMTP host)"), "tls": "starttls"}
    while not (port := input("Port [587]: ").strip() or "587").isdecimal():
        print("The port must be a number.")
    smtp.update(port=int(port), **{"from": ask("Send mail from this address")})
    username = input("Mail username (blank if the server needs none): ").strip()
    if username:
        smtp.update(username=username, password=getpass.getpass("Mail password (not shown): "))
    return {"smtp": smtp}


def confirm_new():
    """An earlier stack has its data in Docker volumes. Setup cannot see them, and must not start again."""
    if (AUTH / "auth.json").is_file() or any(STATE.iterdir()):
        return
    print("This folder has no Linchpin data yet.\nIf you already use Linchpin on this computer, do not continue. "
          "First move its data. See\n\"Move the data of an earlier setup\" in the instructions.")
    if input("Is this a new installation? [y/N]: ").strip().lower() not in ("y", "yes"):
        sys.exit("Nothing was changed.")


def check_draft_transition():
    """Check restored identities before setup could mint replacements or change manifest paths."""
    path = PLUGINS / "plugins.json"
    current = json.loads(path.read_text()).get("draft") if path.exists() else None
    if not current:
        if any(DRAFT_STATE.iterdir()):
            sys.exit("Draft data exists without its plugin settings. Restore them together.")
        return
    if current.get("manifest_file") == "/instance/app-packages/draft/manifest.json":
        return
    if (current.get("manifest_file"), current.get("signature_file")) != (
            "/instance/draft-package/manifest.json", "/instance/draft-package/manifest.sig"):
        sys.exit("Draft has custom manifest paths. Preserve the installation and review its configuration before migration.")
    try:
        config = json.loads((DRAFT / "draft.json").read_text())
        ids = json.loads((SETUP / "deployment.json").read_text())
        auth = (APP / "auth-installation-id").read_text().strip()
        if (ids["draft_installation_id"] != config["product_installation_id"] or auth != config["auth_installation_id"]
                or config["state_dir"] != "/instance/state" or config["listen"] != f"{LOOPBACK}:8785"
                or config["plugins_origin"] != f"http://{LOOPBACK}:8784"
                or config["auth_origin"] != AUTH_ORIGIN or config.get("template_assistant")):
            sys.exit("Draft has different identities, storage or connections. Keep the original stopped and review before migration.")
        for key in (PLUGINS / "draft-access.credential", DRAFT / "staff.credential", APP / "draft-staff.credential"):
            if key.is_symlink() or not re.fullmatch(rb"[0-9a-f]{64}", key.read_bytes()):
                sys.exit("Restore the original Draft credentials before migration.")
        if (DRAFT / "draft-access.credential").read_bytes() != (PLUGINS / "draft-access.credential").read_bytes():
            sys.exit("The restored Draft and Plugins credentials disagree.")
        if not any(DRAFT_STATE.iterdir()):
            return
        if (DRAFT_STATE / "lock").is_symlink():
            sys.exit("Invalid Draft state lock.")
        with (DRAFT_STATE / "lock").open("rb") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            key = DRAFT_STATE / "key"
            if not key.is_file() or key.is_symlink() or key.stat().st_mode & 0o077 or key.stat().st_size not in (32, 33):
                sys.exit("Restore the original Draft key with owner-only permissions.")
            if key.stat().st_size == 33:
                with key.open("rb") as raw:
                    if raw.read(1) != b"\x02":
                        sys.exit("The backup needs a different Draft reader.")
            for name in ("drafts", "contents", "proceedings", "audit", "state"):
                folder = DRAFT_STATE / name
                if folder.is_symlink() or not folder.is_dir():
                    sys.exit("The Draft restore is incomplete. Keep the original backup.")
    except BlockingIOError:
        sys.exit("Stop the legacy Draft service before migration.")
    except (OSError, ValueError, KeyError, TypeError):
        sys.exit("Cannot verify the restored Draft state and identities. No settings have changed.")


def guide():
    check_draft_transition()
    licence_keys()  # A wrong value stops setup here, before anything changes.
    confirm_new()
    auth_config = AUTH / "auth.json"
    configured = auth_config.is_file()
    begin(1, "staff device", not configured)
    print("Only your firm's tailnet can open this device.", flush=True)
    settings = {"hostname": wait_for_tailnet()}
    print(f"\nLinchpin's address is https://{settings['hostname']}")
    done()
    begin(2, "public Share device", not configured)
    share_host = wait_for_share()
    if share_host:
        print(f"\nShare's public address is https://{share_host}")
        done()
    begin(3, "email" if configured else "administrator and email", not configured)
    if not (APP / "auth-installation-id").is_file():
        settings["admin_name"] = ask("First administrator's name")
        settings["admin_email"] = ask("First administrator's email")
    settings["earlier_mail"] = earlier_mail() if configured else None
    mail = settings["earlier_mail"][0] if settings["earlier_mail"] else mail_setting()
    settings.update(ask_mail() if mail == "disabled" else ask_new_mail(mail["smtp"]))
    done()
    begin(4, "save settings", not configured)
    configure(settings)
    configure_plugins()
    if share_host:
        configure_share(share_host)
    configure_hosted(sign=bool(share_host))
    wants_model = configure_capture()
    publish_app_settings()
    done()
    if wants_model:
        fetch_model()

    # setup.sh starts Linchpin after this program ends.
    script = os.environ.get("LINCHPIN_SETUP_SCRIPT") == "on"
    print("\nSetup is complete. "
          + ("Linchpin starts now." if script else "Start Linchpin with this command:\n  docker compose up -d"))
    if configured:
        print("If Linchpin was already running, load the new settings:\n"
              "  docker compose restart auth app share share-manage plugins canlii canlii-proxy"
              + (" legalx legalx-proxy" if has_legalx() else ""))
    link = subprocess.run([AUTH_SERVER, "bootstrap-link", "--config", str(auth_config)],
                          capture_output=True, text=True)
    if link.returncode == 0:
        when = "Wait until Linchpin is started. Then" if script else "Then"
        print(f"\n{when} open this link to make your passkey and sign in:\n\n  {link.stdout.strip()}\n\n"
              "It works once, for 15 minutes. Do not share it.\n"
              "For a new link: docker compose run --rm admin-link")
    else:
        # Expected after the first completed sign-in.
        print(link.stderr.strip().removeprefix("error: "))


def mail_setting():
    """The mail setting in use. An installation that is not complete has none."""
    path = MAIL / "mail.json"
    return json.loads(path.read_text()) if path.is_file() else "disabled"


def read_password(mail, directory):
    """The password of a mail setting, or None if it has none or its file is absent."""
    name = password_name(mail)
    return (directory / name).read_text() if name and (directory / name).is_file() else None


def earlier_mail():
    """The mail setting of a stack from before mail.json, with the folder of its password.

    Auth and Sign each had a setting. If they are different, the person selects one.
    """
    ours = json.loads((AUTH / "auth.json").read_text()).get("email_delivery")
    if ours is None:
        return None
    app = app_settings()
    theirs = json.loads(app.read_text()).get("sign", {}).get("mail") if app.is_file() else None

    def content(mail, directory):
        return mail if mail == "disabled" else {**mail["smtp"], "password_file": read_password(mail, directory)}

    if theirs is None or content(ours, AUTH) == content(theirs, APP):
        return ours, AUTH
    print("\nLinchpin now has one mail setting. Your stack has two, and they are different:")
    for number, use, mail in ((1, "Sign-in emails", ours), (2, "Sign emails", theirs)):
        place = "off" if mail == "disabled" else f"from {mail['smtp']['from']} through {mail['smtp']['host']}, port {mail['smtp']['port']}"
        print(f"  {number}. {use}: {place}")
    while (answer := input("Which one do you want to use for all emails? [1/2]: ").strip()) not in ("1", "2"):
        pass
    return (ours, AUTH) if answer == "1" else (theirs, APP)


def save_password(password):
    """A new name for each password: the settings in use keep theirs until the new ones replace them."""
    path = MAIL / f"smtp-password-{uuid.uuid4().hex}"
    write(path, password.encode())
    return str(path)


def move_mail(mail, directory):
    """Copy an earlier mail setting. Its own files stay until no service uses them."""
    if not password_name(mail):
        return mail
    password = read_password(mail, directory)
    if password is None:
        sys.exit("The file with the mail password is absent. Run this command again, and enter the mail settings again.")
    return {"smtp": {**mail["smtp"], "password_file": save_password(password)}}


def save_mail(mail, auth):
    """Put a mail setting in use in one operation, if Auth accepts it."""
    candidate = MAIL / "mail.json.candidate"
    write_json(candidate, mail)
    check({**auth, "mail_file": str(candidate)}).unlink()
    candidate.replace(MAIL / "mail.json")


def email_setting(settings):
    """The mail setting that the person entered: an SMTP relay, or mail explicitly off."""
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
        smtp.update(username=settings["smtp"]["username"], password_file=save_password(password))
    return {"smtp": smtp}


def password_name(mail):
    """The name of the password file that a mail setting uses, or None."""
    path = None if mail == "disabled" else mail["smtp"].get("password_file")
    return Path(path).name if path else None


def remove_old_passwords(directory, mail):
    for path in directory.glob("smtp-password*"):
        if path.name != password_name(mail):
            path.unlink()


def check(value):
    """Write a candidate Auth configuration, and stop if Auth refuses it."""
    candidate = AUTH / "auth.json.candidate"
    write_json(candidate, value)
    subprocess.run([AUTH_SERVER, "check-config", "--config", str(candidate)],
                   check=True, stdout=subprocess.DEVNULL)
    return candidate


def app_settings():
    """The app's settings. During a new installation, they are in a pending file until setup is complete."""
    pending = APP / "app.json.pending"
    return pending if pending.is_file() else APP / "app.json"


def publish_app_settings():
    """An app that already runs reads its settings once. It must not see them before Share is in them."""
    if (settings := app_settings()).suffix == ".pending":
        settings.replace(APP / "app.json")


def configure(settings):
    auth_config = AUTH / "auth.json"
    app_config = app_settings()
    host = settings["hostname"]
    if not re.fullmatch(r"[a-z0-9-]+\.[a-z0-9-]+\.ts\.net", host):
        sys.exit("Expected the enrolled node's .ts.net DNS name.")
    origin = f"https://{host}"
    candidate = None
    if auth_config.is_file():
        current = json.loads(auth_config.read_text())
        if current["server_address"] != origin:
            sys.exit("Auth belongs to another hostname. Preserve the existing volumes.")
        wanted = {**current, "staff_proxy": "tailscale_serve", "mail_file": str(MAIL / "mail.json")}
        earlier = wanted.pop("email_delivery", None)
        renew_certificate(AUTH, "auth")
        for key in ("bind_address", "staff_bind_address"):
            move_listener(wanted, key)
        try:
            # A repeated run never turns email off: that could lock people out.
            # Without its file, Auth does not start, so the answer is used then too.
            if "smtp" in settings or (earlier is None and not (MAIL / "mail.json").is_file()):
                save_mail(email_setting(settings), wanted)
            elif earlier is not None:
                save_mail(move_mail(*settings["earlier_mail"]), wanted)
            if wanted != current:
                check(wanted).replace(auth_config)
        finally:
            # After a refusal, this keeps the password in use and removes the new one.
            remove_old_passwords(MAIL, mail_setting())
    else:
        email = email_setting(settings)
        prepare_tls()
        renew_certificate(AUTH, "auth")
        wanted = {
            "server_address": origin,
            "rp_id": host.split(".", 1)[1],
            "allowed_origins": [origin],
            "tls": "private_firm",
            "private_tls": {
                "certificate": "/instance/config/auth-cert.pem",
                "key": "/instance/config/auth-key.pem",
                "ca": "/instance/config/ca.pem",
            },
            "bind_address": f"{LOOPBACK}:8443",
            "staff_bind_address": f"{LOOPBACK}:8080",
            "staff_proxy": "tailscale_serve",
            "data_directory": "/instance/state",
            "mail_file": str(MAIL / "mail.json"),
        }
        save_mail(email, wanted)
        candidate = check(wanted)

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
        remove_old_passwords(MAIL, email)
    # Firm details need a private writable directory. Without the hosted Sign
    # settings, this block turns nothing else on, and the app does not read module_dir.
    sign = {"module_dir": "/opt/linchpin/sign", "state_dir": str(APP_STATE)}
    # Convert keeps no data and needs no other service. A value of null turns it off, and setup keeps that.
    convert = {"module_dir": "/opt/linchpin/convert"}
    if app_config.exists():
        # A stack from an earlier release has no firm details and no Convert. Keep every other setting.
        current = json.loads(app_config.read_text())
        wanted = {"sign": sign, "convert": convert, **current, "mail_file": str(MAIL / "mail.json")}
        wanted["sign"] = {key: value for key, value in wanted["sign"].items() if key != "mail"}
        for key in ("listen", "auth_origin"):
            move_listener(wanted, key)
        if wanted != current:
            write_json(app_config, wanted)
    else:
        write_json(APP / "app.json.pending", {
            "listen": f"{LOOPBACK}:7000",
            "auth_origin": AUTH_ORIGIN,
            "auth_ca_file": "/instance/config/ca.pem",
            "auth_installation_id": (APP / "auth-installation-id").read_text().strip(),
            "audience": "linchpin:app:session",
            "service_credential_file": "/instance/config/app.credential",
            "expected_hostname": host,
            "mail_file": str(MAIL / "mail.json"),
            "sign": sign,
            "convert": convert,
        })
    # The passwords of an earlier stack. No service uses them now.
    for directory in (AUTH, APP):
        remove_old_passwords(directory, "disabled")


def update_app(**blocks):
    """Add these blocks to the app's configuration. Keep every setting that it already has."""
    path = app_settings()
    current = json.loads(path.read_text())
    wanted = {**blocks, **current}
    if wanted != current:
        write_json(path, wanted)


def identifiers():
    """This deployment's own identifiers. They never change after the first setup."""
    path = SETUP / "deployment.json"
    current = json.loads(path.read_text()) if path.is_file() else {}
    products = {f"{name}_installation_id": f"lps_{uuid.uuid4().hex}" for name in ("share", "sign", "plugins", "draft", "finance", "time", "ai")}
    # A stack from an earlier release does not have each product.
    wanted = {"deployment_id": str(uuid.uuid4()), **products, **current}
    if wanted != current:
        write_json(path, wanted)
    return wanted


def credential(path, audience, installation):
    """Mint a service credential once. Auth keeps only its hash, so an interrupted run uses the pending file."""
    if not path.is_file():
        pending = path.with_suffix(".pending")
        if not pending.exists():
            subprocess.run([AUTH_SERVER, "admission", "credential", "--data-dir", str(STATE), "--audience", audience,
                            "--product-installation-id", installation, "--out", str(pending)],
                           check=True, stdout=subprocess.DEVNULL)
        if not re.fullmatch(r"[0-9a-f]{64}", pending.read_text()):
            sys.exit(f"Incomplete credential {pending}. Preserve the state for diagnosis.")
        pending.replace(path)
    return f"/instance/config/{path.name}"


def configure_share(host):
    if not re.fullmatch(r"[a-z0-9-]+\.[a-z0-9-]+\.ts\.net", host):
        sys.exit("Expected the Share device's .ts.net DNS name.")
    # Share takes LP2 and LM1 receipts, and the key ID names the type, so it gets every key.
    new = licence_keys()
    plan_path = SHARE / "plan.json"
    saved = {}
    if plan_path.is_file():
        try:
            saved = json.loads(plan_path.read_bytes())["keys"]
        except (ValueError, KeyError, TypeError):
            saved = None
        if not isinstance(saved, dict):
            sys.exit("Share's plan.json is damaged, and setup did not change it. Restore it from a backup, "
                     "or ask Linchpin.")
    keys = {**saved, **new}
    origin = f"https://{host}"
    public_url = SHARE / "public-url"
    if public_url.is_file() and public_url.read_text() != origin:
        sys.exit("Share belongs to another hostname. Preserve the existing volumes.")
    ids = identifiers()
    share, sign = ids["share_installation_id"], ids["sign_installation_id"]
    auth = (APP / "auth-installation-id").read_text().strip()
    renew_certificate(SHARE, "manage")
    for command in (["management", "bind", "--share-installation", share, "--auth-installation", auth],
                    ["plan", "provision", ids["deployment_id"]]):
        subprocess.run([SHARE_SERVER, "admin", "--db", str(SHARE_STATE / "share.sqlite"), *command],
                       check=True, stdout=subprocess.DEVNULL)

    manage, staff = "linchpin:share:management", "linchpin:share:staff"
    binding = {"auth_origin": AUTH_ORIGIN, "auth_installation_id": auth, "product_installation_id": share}
    manage_file = credential(SHARE / "manage.credential", manage, share)
    write_json(plan_path, {"deployment_id": ids["deployment_id"], "keys": keys})
    write_json(SHARE / "plan-management.json",
               {**binding, "listen": f"{LOOPBACK}:8097", "service_credential_file": manage_file})
    write_json(SHARE / "senders.json", {**binding, "listen": f"{LOOPBACK}:8098", "binding_firm_id": "firm",
                                        "service_credential_file": manage_file})
    write_json(SHARE / "staff.json", {
        **binding, "listen": f"{LOOPBACK}:8095", "binding_firm_id": "firm",
        "staff_service_credential_file": credential(SHARE / "staff.credential", staff, share)})
    update_app(
        plan={
            # share-manage serves both. It answers "unavailable" for the Sign plan.
            "sign_origin": f"https://{LOOPBACK}:8099",
            "sign_credential_file": credential(APP / "sign-manage.credential", "linchpin:sign:management", sign),
            "share_origin": f"https://{LOOPBACK}:8096",
            "share_credential_file": credential(APP / "share-manage.credential", manage, share),
            "admission": {"sign_installation_id": sign, "share_installation_id": share},
        },
        share={
            "staff_origin": f"http://{LOOPBACK}:8095",
            "credential_file": credential(APP / "share-staff.credential", staff, share),
            "public_origin": origin,
            "module_dir": "/opt/linchpin/share",
        },
    )
    # Publish this last. The Share containers wait for it.
    write(public_url, origin.encode())


def public_keys(name, decode):
    """Linchpin's public keys from .env, as ID:KEY with a comma between them. They are not secret."""
    keys = {}
    for entry in filter(None, os.environ.get(name, "").strip().split(",")):
        identity, _, key = entry.strip().partition(":")
        try:
            valid = identity and len(decode(key)) == 32
        except ValueError:
            valid = False
        if not valid:
            sys.exit(f"{name} in .env is not correct. Copy it again from Linchpin. Nothing was changed.")
        keys[identity] = key
    return keys


def decode_receipt_key(key):
    """Base64url without padding, as strict as the services: they refuse any other spelling of the same bytes."""
    raw = base64.urlsafe_b64decode(key + "=")
    if base64.urlsafe_b64encode(raw).rstrip(b"=").decode() != key:
        raise ValueError("not base64url without padding")
    return raw


def licence_keys():
    """The public keys of licence receipts."""
    return public_keys("LINCHPIN_LICENCE_KEYS", decode_receipt_key)


def has_legalx():
    return os.environ.get("LINCHPIN_LEGALX") == "on"


def prepare_backend(name):
    """Make the token and the proxy certificate of a plugin backend. Return its entry in plugins.json."""
    for folder in (name, f"{name}-tls"):
        (PLUGINS / folder).mkdir(exist_ok=True)
    token = PLUGINS / name / "token"
    if not token.is_file():
        write(token, os.urandom(32).hex().encode())
    renew_certificate(PLUGINS / f"{name}-tls", name, f"{name}-proxy")
    return backend_settings(name)


def backend_settings(name):
    return {"destination": f"https://{name}-proxy:8443/v2/action",
            "credential_file": f"/instance/config/{name}/token",
            "ca_file": "/instance/config/ca.pem"}


def configure_legalx(wanted):
    """Use hosted LegalX unless a local overlay or operator settings take precedence."""
    package, mount = "firm.legalx", "/instance/legalx-key"
    backends, mounts = dict(wanted["backends"]), dict(wanted.get("key_mounts", {}))
    generated = backends.get(package) == backend_settings(LEGALX) and mounts.get(package) == mount
    wanted.pop("hosted_legalx", None)
    if not generated and (package in backends or package in mounts):
        return
    if has_legalx():
        backends[package], mounts[package] = prepare_backend(LEGALX), mount
    else:
        wanted["hosted_legalx"] = True
        if not generated:
            return
        # The overlay is gone. Drop only the pair that setup wrote, leaving the vault alone.
        del backends[package], mounts[package]
    wanted["backends"], wanted["key_mounts"] = backends, mounts


def shared_credential(name, *folders):
    """A credential that only the services with these folders know. Auth does not. A second run keeps it."""
    if not (folders[0] / name).is_file():
        write(folders[0] / name, os.urandom(32).hex().encode())
    for folder in folders[1:]:
        write(folder / name, (folders[0] / name).read_bytes())
    return f"/instance/config/{name}"


def register_credential(name, register, app, *copies):
    # Both service folders are outside the stack backup. Keep a copy with setup.
    saved = SETUP / name
    previous = register / name
    if not saved.exists() and previous.is_file() and not previous.is_symlink():
        value = previous.read_bytes()
        if not re.fullmatch(rb"[0-9a-f]{64}", value):
            sys.exit(f"Invalid existing Register credential: {name}.")
        write(saved, value)
    if saved.is_symlink() or (saved.exists() and not re.fullmatch(rb"[0-9a-f]{64}", saved.read_bytes())):
        sys.exit(f"Invalid Register credential in setup-data: {name}.")
    return shared_credential(name, SETUP, register, app, *copies)


def app_credential(name, folder, audience, installation):
    # A stack backup keeps Auth and setup-data, but excludes downloaded apps.
    # Reuse the same binding after restore, leaving the second slot for rotation.
    saved = SETUP / f"{name}-auth.credential"
    installed = folder / "auth.credential"
    if not saved.exists() and not saved.with_suffix(".pending").exists() and installed.is_file() and not installed.is_symlink():
        previous = installed.read_bytes()
        if not re.fullmatch(rb"[0-9a-f]{64}", previous):
            sys.exit(f"Invalid existing {name} service credential.")
        write(saved, previous)
    credential(saved, audience, installation)
    value = saved.read_bytes()
    if not re.fullmatch(rb"[0-9a-f]{64}", value):
        sys.exit(f"Invalid {name} service credential in setup-data.")
    write(installed, value)
    return "/instance/config/auth.credential"


def package_files(name, module):
    (PLUGINS_STATE / f"{module}-receipt").mkdir(exist_ok=True)
    return {"receipt_file": f"/instance/state/{module}-receipt/module.lm1",
            "manifest_file": f"{APP_PACKAGES}/{name}/manifest.json",
            "signature_file": f"{APP_PACKAGES}/{name}/manifest.sig"}


def configure_apps(connection, plugins_origin, ids):
    """Provision distinct credentials and receipt paths before each signed app is installed."""
    register = APPS / "register" / "config"
    legacy = APPS / "register" / "config-v1"
    legacy.mkdir(parents=True, exist_ok=True)
    register_origin = f"http://{LOOPBACK}:8787"
    products, plugins, staff = {}, {}, {}
    settings = json.loads(app_settings().read_text())
    hostname = settings["expected_hostname"]
    for name in ("finance", "time", "register", "assistant"):
        for folder in ("config", "state"):
            (APPS / name / folder).mkdir(parents=True, exist_ok=True)
    for name, port in (("finance", 8786), ("time", 8790)):
        folder = APPS / name / "config"
        installation, audience = ids[f"{name}_installation_id"], f"linchpin:{name}:staff"
        origin = f"http://{LOOPBACK}:{port}"
        write(folder / "ca.pem", (APP / "ca.pem").read_bytes())
        access = shared_credential(f"{name}-access.credential", PLUGINS, folder)
        copies = (legacy,) if name == "finance" else ()
        own = register_credential(f"{name}-register.credential", register, folder, *copies)
        question = register_credential(f"register-{name}.credential", register, folder, *copies)
        products[name] = {"credential_file": own, "origin": origin, "question_credential_file": question}
        write_json(folder / f"{name}.json", {
            **connection,
            "listen": origin.removeprefix("http://"),
            "origin": f"https://{hostname}",
            "product_installation_id": installation,
            "auth_credential_file": app_credential(name, folder, audience, installation),
            "plugins_origin": plugins_origin,
            "plugins_credential_file": access,
            "register_origin": register_origin,
            "register_credential_file": own,
            "register_question_credential_file": question,
        })
        staff[name] = {"origin": origin,
                       "credential_file": credential(APP / f"{name}-staff.credential", audience, connection["auth_installation_id"])}
        plugins[name] = {**package_files(name, name), "access_credential_file": access}
    # Register revision 1 asks every configured product, even when it is absent.
    listen = register_origin.removeprefix("http://")
    write_json(legacy / "register.json", {"listen": listen, "products": {"finance": products["finance"]}})
    write_json(register / "register.json", {"listen": listen, "products": products})
    write(register / "installed-dir", str(APP_PACKAGES).encode())
    # The Assistant listener must never receive a Time credential.
    earlier = settings.get("time")
    if isinstance(earlier, dict) and earlier.get("origin") == f"http://{LOOPBACK}:8788":
        earlier["origin"] = staff["time"]["origin"]
        write_json(app_settings(), settings)
    update_app(**staff, installer={"downloads_dir": str(APP_DOWNLOADS), "status_dir": str(APP_STATUS)})
    plugins["assistant"] = configure_assistant(connection["auth_installation_id"], ids["ai_installation_id"])
    return plugins


def configure_assistant(auth, ai_installation):
    """Prepare the optional Assistant package without starting it or choosing a model."""
    assistant = APPS / "assistant" / "config"
    origin = f"http://{LOOPBACK}:8788"
    runtime_path = assistant / "assistant.json"
    runtime = json.loads(runtime_path.read_text()) if runtime_path.is_file() else {}
    # The previous package always wrote these fields for its bundled model.
    runtime.pop("model_origin", None)
    runtime.pop("model", None)
    credential_file = shared_credential("assistant.credential", APP, assistant)
    admin_file = shared_credential("assistant-admin.credential", APP, assistant)
    ai_credential = credential(APP / "ai-management.credential", "linchpin:ai:management", ai_installation)
    write_json(runtime_path, {
        **runtime,
        "listen": f"{LOOPBACK}:8788",
        "firm": auth,
        "credential_file": credential_file,
        "admin": {**runtime.get("admin", {}), "credential_file": admin_file},
    })
    update_app(assistant_plugin={
        "origin": origin,
        "credential_file": credential_file,
        "admin": {
            "credential_file": admin_file,
            "management": {"credential_file": ai_credential, "installation_id": ai_installation},
        },
    })
    return package_files("assistant", "chat")


def configure_plugins():
    """Set up External Plugins, Draft and the separate apps. They do nothing until an administrator activates them."""
    keys = licence_keys()
    ids = identifiers()
    plugins, draft = ids["plugins_installation_id"], ids["draft_installation_id"]
    auth = (APP / "auth-installation-id").read_text().strip()
    for folder in (PLUGINS, DRAFT):
        write(folder / "ca.pem", (APP / "ca.pem").read_bytes())
    for name in ("receipt", "draft-receipt"):
        (PLUGINS_STATE / name).mkdir(exist_ok=True)
    access = shared_credential("draft-access.credential", PLUGINS, DRAFT)
    connection = {"auth_origin": AUTH_ORIGIN, "auth_ca_file": "/instance/config/ca.pem", "auth_installation_id": auth}
    management, staff, draft_staff = "linchpin:plugins:management", "linchpin:plugins:staff", "linchpin:draft:staff"
    canlii = prepare_backend(CANLII)
    plugins_origin, draft_origin = f"http://{LOOPBACK}:8784", f"http://{LOOPBACK}:8785"
    path = PLUGINS / "plugins.json"
    # An operator can add a plugin backend here. Keep every setting that the file already has.
    current = json.loads(path.read_text()) if path.is_file() else {}
    wanted = {
        **connection,
        "listen": f"{LOOPBACK}:8784",
        "database": "/instance/state/plugins.db",
        "product_installation_id": plugins,
        "management_credential_file": credential(PLUGINS / "management.credential", management, plugins),
        "staff_credential_file": credential(PLUGINS / "staff.credential", staff, plugins),
        "deployment_id": ids["deployment_id"],
        "receipt_file": "/instance/state/receipt/module.lm1",
        "receipt_keys": {},
        "backends": {},
        "vault_key_file": "/instance/vault-key/plugin-vault.key",
        **configure_apps(connection, plugins_origin, ids),
        **current,
    }
    # Keep the original receipt and service credentials. Only the installer publishes a manifest.
    wanted["draft"] = {**package_files("draft", "draft"), "access_credential_file": access}
    if keys:
        wanted["receipt_keys"] = keys
    if "firm.canlii" not in wanted["backends"]:
        wanted["backends"] = {**wanted["backends"], "firm.canlii": canlii}
        wanted["canlii_key_mount"] = "/instance/canlii-key"
    configure_legalx(wanted)
    draft_path = DRAFT / "draft.json"
    current_draft = json.loads(draft_path.read_text()) if draft_path.is_file() else {}
    wanted_draft = {
        **connection,
        "listen": f"{LOOPBACK}:8785",
        "state_dir": "/instance/state",
        "product_installation_id": draft,
        "auth_credential_file": credential(DRAFT / "staff.credential", draft_staff, draft),
        "plugins_origin": plugins_origin,
        "plugins_credential_file": access,
        **current_draft,
    }
    # The app asks Auth about its own installation, not about the product.
    update_app(
        plugins={"origin": plugins_origin,
                 "credential_file": credential(APP / "plugins-management.credential", management, auth),
                 "staff_credential_file": credential(APP / "plugins-staff.credential", staff, auth)},
        draft={"origin": draft_origin,
               "credential_file": credential(APP / "draft-staff.credential", draft_staff, auth),
               "editor_dir": "/opt/linchpin/draft-editor"},
    )
    # Publish these last. The services restart until they find them.
    if wanted != current:
        write_json(path, wanted)
    if wanted_draft != current_draft:
        write_json(draft_path, wanted_draft)


def enrol(origin, deployment_id, secret):
    """Bind this deployment's credential at the licensing service. A repeat is accepted."""
    request = urllib.request.Request(
        f"{origin}/v1/firm/enrol", method="POST",
        # Cloudflare refuses Python's own name with 403 before the service gets the request.
        headers={"Content-Type": "application/json", "User-Agent": "linchpin-setup"},
        data=json.dumps({"deployment": deployment_id, "credential": secret}).encode())
    with urllib.request.urlopen(request, timeout=30):
        pass


def configure_hosted(sign=True):
    """Prepare the connection to Linchpin's hosted services, and send nothing to them.

    Sign is ready for an administrator to register in the browser. Setup enrols this deployment
    only when .env names the licensing service, which an operator does for the plugins."""
    named_licence, named_sign = (os.environ.get(name, "").strip().rstrip("/")
                                 for name in ("LINCHPIN_LICENCE_ORIGIN", "LINCHPIN_SIGN_ORIGIN"))
    path = app_settings()
    current = json.loads(path.read_text())
    saved_licence, saved_sign = current.get("licence", {}).get("origin"), current["sign"].get("firm_origin")
    if any(old and new and old != new for old, new in ((saved_licence, named_licence), (saved_sign, named_sign))):
        # A request that Linchpin's services already hold stays with them. Send nothing to another address.
        sys.exit("Linchpin already uses other hosted addresses. Put the earlier values back in .env, or ask Linchpin.\n"
                 "Nothing was changed.")
    if not sign and not named_licence:
        if not saved_sign:
            print("\nSign is not set up, because it needs the Share device. Run this command again to add both.")
        return
    licence_origin = named_licence or saved_licence or LICENCE_ORIGIN
    sign_origin = saved_sign or named_sign or SIGN_ORIGIN
    if not all(re.fullmatch(r"https://[A-Za-z0-9.-]+(:\d+)?", origin) for origin in (licence_origin, sign_origin)):
        sys.exit("LINCHPIN_LICENCE_ORIGIN and LINCHPIN_SIGN_ORIGIN in .env are https:// and a host name.")
    catalogue_keys = public_keys("LINCHPIN_CATALOGUE_KEYS", lambda key: base64.b64decode(key, validate=True))
    ids = identifiers()
    secret_file = APP / "licence.credential"
    if not secret_file.is_file():
        write(secret_file, base64.urlsafe_b64encode(os.urandom(32)).rstrip(b"="))
    if named_licence:
        try:
            enrol(licence_origin, ids["deployment_id"], secret_file.read_text())
        except (OSError, http.client.HTTPException) as error:
            reason = f"HTTP {error.code}" if isinstance(error, urllib.error.HTTPError) else "no connection"
            print(f"\nThe licensing service did not accept this deployment ({reason}).\n"
                  "Sign is not set up, and nobody can activate External Plugins or Draft.\n"
                  "The other parts work. To try again, run this command again.")
            return
    update_app(licence={"origin": licence_origin, "deployment_id": ids["deployment_id"],
                        "credential_file": "/instance/config/licence.credential"})
    current = json.loads(path.read_text())
    # The plugin service reads the catalogue by itself, so only an operator's setting turns it on.
    if catalogue_keys and named_licence:
        current["plugins"]["catalogue"] = {"url": f"{licence_origin}/v1/plugins/catalogue", "keys": catalogue_keys}
        write_json(path, current)
    if not sign:
        return
    if not saved_sign:
        # The app asks an administrator to register before it calls either service. A deployment
        # that already named the Sign service has no such file: an operator added that firm.
        write(APP_STATE / "sign-registration-required", b"")
    settings = {
        "firm_origin": sign_origin,
        "credential_file": credential(APP / "sign-staff.credential", "linchpin:sign:staff", ids["sign_installation_id"]),
        "installation_id": ids["sign_installation_id"],
        **current["sign"],
    }
    write_json(path, {**current, "sign": settings})
    if (APP_STATE / "sign-registration-required").is_file():
        print("\nTo send documents for signature, an administrator registers the firm on Admin > Signing.\n"
              "Until then, nothing is sent to Linchpin's services.")
    else:
        print(f"\nSign is connected. Linchpin must add your firm before you can send. Give Linchpin this\n"
              f"deployment ID. It is not a secret:\n  {ids['deployment_id']}")
    if mail_setting() == "disabled":
        print("Sign cannot send invitations until you set up email. Run this command again to add it.")


def configure_capture():
    """Turn Record on, unless the settings already say something about it. Return whether it uses our model."""
    path = app_settings()
    current = json.loads(path.read_text())
    if "capture" not in current:
        current["capture"] = dict(CAPTURE)
        write_json(path, current)
    # An administrator can turn Record off with null, or use another model folder. Keep each choice.
    chosen = current["capture"]
    return isinstance(chosen, dict) and chosen.get("model_dir") == CAPTURE["model_dir"]


def fetch_model():
    """Put the speech model in the configuration folder. Nothing here stops setup: Record can get its model later."""
    print("\nRecord needs a speech model to turn speech into text.", flush=True)
    try:
        problem = download_model(APP / "models" / "whisper-tiny")
    except KeyboardInterrupt:
        problem = "You stopped the download."
    except Exception as error:
        problem = f"Setup could not get the speech model ({error})."
    if problem:
        print(f"\n{problem}\nThe rest of Linchpin is not affected. Record cannot make text until it has the model.\n"
              "To try again, run this command in the Linchpin folder:\n  docker compose run --rm init\n"
              "Then restart Linchpin:\n  docker compose restart app")
    else:
        print("The speech model is ready.", flush=True)


def matches(path, name):
    """Whether this file is the pinned one."""
    size, digest = MODEL_FILES[name]
    if not path.is_file() or path.stat().st_size != size:
        return False
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest() == digest


def download_model(folder):
    """Download each model file that is absent or damaged. Return what went wrong, or None."""
    try:
        folder.mkdir(parents=True, exist_ok=True)
        missing = [name for name in MODEL_FILES if not matches(folder / name, name)]
        if not missing:
            return None
        if os.environ.get("LINCHPIN_MODEL_DOWNLOAD") == "off":
            # For a test, or a computer on which a person puts the files in place.
            return f"The download is off. The model files are not in {folder.name}."
        parts = {name: folder / f"{name}.part" for name in missing}
        needed = sum(max(MODEL_FILES[name][0] - (part.stat().st_size if part.is_file() else 0), 0)
                     for name, part in parts.items()) + DISK_MARGIN
        if (free := shutil.disk_usage(folder).free) < needed:
            return (f"The disk has too little free space for the speech model: {free // 1_000_000} MB free, "
                    f"{needed // 1_000_000} MB needed.")
        for name, part in parts.items():
            if problem := download_file(name, part):
                return problem
            part.replace(folder / name)
    except OSError as error:
        return (f"Setup could not use the model folder data/app-config/models ({error.strerror or error}). "
                "Check the owner of the folder, and the free space.")
    return None


def download_file(name, part):
    """Complete PART with the pinned file, and continue an earlier partial download. Return what went wrong, or None.

    An OSError of the local disk goes to the caller."""
    size = MODEL_FILES[name][0]
    reason = None
    for attempt in range(ATTEMPTS):
        if attempt:
            time.sleep(5 * attempt)
        have = part.stat().st_size if part.is_file() else 0
        if have >= size:
            if matches(part, name):
                return None
            part.unlink()
            have = 0
        print(f"Downloading {name} ({max(size // 1_000_000, 1)} MB)...", flush=True)
        request = urllib.request.Request(f"{MODEL_ORIGIN}{MODEL_PATH}/{name}",
                                         headers={"User-Agent": "linchpin-setup", **({"Range": f"bytes={have}-"} if have else {})})
        try:
            response = urllib.request.urlopen(request, timeout=TIMEOUT)
        except urllib.error.HTTPError as error:
            reason = f"the server answered HTTP {error.code}"
            if error.code == 416:
                part.unlink(missing_ok=True)
            continue
        except (OSError, http.client.HTTPException, ValueError):
            reason = "no connection"
            continue
        with response:
            # A server that ignores the range sends the whole file.
            if response.status != 206 or not response.headers.get("Content-Range", "").startswith(f"bytes {have}-"):
                have = 0
            shown = have * 10 // size
            with part.open("ab" if have else "wb") as file:
                while have <= size:
                    try:
                        block = response.read1(1 << 20)
                    except (OSError, http.client.HTTPException):
                        block = b""
                    if not block:
                        break
                    file.write(block)
                    have += len(block)
                    if size > 10_000_000 and have * 10 // size > shown:
                        shown = have * 10 // size
                        print(f"  {min(shown * 10, 100)}%", flush=True)
        if have < size:
            reason = "the connection broke"
        elif matches(part, name):
            return None
        else:
            part.unlink()
            reason = "the downloaded file is not the expected one"
    return f"Setup could not download {name} from huggingface.co: {reason}."


def migrate_legalx():
    """Run on the Docker host, from the existing guided stack folder."""
    path = Path(".env")
    if os.getuid() == 0 or path.is_symlink() or path.stat().st_uid != os.getuid():
        sys.exit("Run the migration as the owner of this stack.")
    if any(name.startswith(("COMPOSE_", "LINCHPIN_", "DOCKER_HOST", "DOCKER_CONTEXT")) for name in os.environ):
        sys.exit("Unset Docker, Compose and Linchpin overrides before migrating this local stack.")
    original = path.read_bytes()
    text = original.decode()

    def setting(name, pattern):
        lines = re.findall(rf"(?m)^[ \t]*(?:export[ \t]+)?{name}[ \t]*=.*$", text)
        if len(lines) != 1 or not re.fullmatch(rf"{name}={pattern}\r?", lines[0]):
            sys.exit(f"Expected the guided {name} setting in .env.")
        return lines[0].split("=", 1)[1].rstrip("\r")

    project = setting("COMPOSE_PROJECT_NAME", "[a-z0-9][a-z0-9_-]*")
    files = setting("COMPOSE_FILE", r"[a-z.:]+")
    base = "compose.yaml:compose.desktop.yaml"
    if files not in {base + suffix for suffix in (":compose.legalx.yaml", ":compose.build.yaml:compose.legalx.yaml",
                                                  ":compose.release.yaml:compose.legalx.yaml", ":compose.legalx.yaml:compose.release.yaml")}:
        sys.exit("Unexpected Compose overlays. Leave this stack with its operator.")
    # Both shipped versions differ only in the introductory comments. Never migrate a customised overlay.
    overlay = "".join(line for line in Path("compose.legalx.yaml").read_text().splitlines(True) if not line.startswith("#"))
    if hashlib.sha256(overlay.encode()).hexdigest() != "62051f43a4838d0f893591d3f12942a8eaa43b357a65be3572dc5c4ec4281320":
        sys.exit("Expected the original compose.legalx.yaml.")
    setting("LINCHPIN_LEGALX_IMAGE", r"[a-zA-Z0-9./:_-]+@sha256:[a-f0-9]{64}")
    config = Path("data/plugins-config/plugins.json")
    settings = json.loads(config.read_bytes())
    if (settings["backends"].get("firm.legalx") != backend_settings(LEGALX)
            or settings.get("key_mounts", {}).get("firm.legalx") != "/instance/legalx-key"):
        sys.exit("Only the original guided LegalX settings can be migrated.")

    def docker(*args):
        return subprocess.check_output(["docker", *args], text=True).strip()

    # Compare the running services to the project in this folder, before stopping anything.
    labels = "com.docker.compose."
    hashes = dict(line.split() for line in docker("compose", "config", "--hash", "legalx,legalx-proxy").splitlines())
    ids = {}
    for name in ("plugins", "net", "legalx", "legalx-proxy"):
        identifier = docker("compose", "ps", "--no-trunc", "-q", name)
        if not re.fullmatch("[0-9a-f]{64}", identifier):
            sys.exit(f"Expected one running {name} container.")
        actual = json.loads(docker("inspect", "--format", "{{json .Config.Labels}}", identifier))
        expected = {"project": project, "service": name, "project.working_dir": str(Path.cwd())}
        if name in ("legalx", "legalx-proxy"):
            expected["config-hash"] = hashes[name]
        if any(actual.get(labels + key) != value for key, value in expected.items()):
            sys.exit(f"The {name} container does not match this guided stack.")
        ids[name] = identifier
    networks = []
    for name, services in (("legalx", ("legalx", "legalx-proxy")), ("legalx-ingress", ("net", "legalx-proxy")),
                           ("legalx-egress", ("legalx-proxy",))):
        network, = json.loads(docker("network", "inspect", f"{project}_{name}"))
        owners = network["Labels"]
        if (owners.get(labels + "project") != project or owners.get(labels + "network") != name
                or set(network["Containers"]) != {ids[service] for service in services}):
            sys.exit(f"Unexpected ownership or attachments on {name}.")
        networks.append(network["Id"])

    print(f"Move {project} to hosted LegalX? This stops plugins, removes the local LegalX backend, proxy and their three networks,"
          " and restarts the stack. Saved keys and access stay in place. Review the new destination before use.")
    if input("Type MIGRATE to continue: ") != "MIGRATE":
        sys.exit("No changes made.")
    if path.read_bytes() != original or json.loads(config.read_bytes()) != settings:
        sys.exit("The settings changed. Start again.")
    updated = re.sub(r"(?m)^COMPOSE_FILE=[^\r\n]*", "COMPOSE_FILE=" + files.replace(":compose.legalx.yaml", ""), text)
    updated = re.sub(r"(?m)^LINCHPIN_LEGALX_IMAGE=.*\n?", "", updated)
    # Never overwrite a previous rollback copy. Replace .env atomically.
    os.link(path, ".env.before-legalx")
    print("To roll back, restore .env.before-legalx and run setup again. See DESKTOP.md.")
    with tempfile.NamedTemporaryFile(dir=".", delete=False) as temp:
        temp.write(updated.encode())
    Path(temp.name).replace(path)
    subprocess.run(["docker", "stop", ids["plugins"], ids["legalx"], ids["legalx-proxy"]], check=True)
    subprocess.run(["docker", "compose", "run", "--rm", "init"], check=True)
    migrated = json.loads(config.read_bytes())
    if (migrated.get("hosted_legalx") is not True or "firm.legalx" in migrated["backends"]
            or "firm.legalx" in migrated.get("key_mounts", {})):
        sys.exit("Setup did not switch to hosted LegalX. Restore .env.before-legalx and run setup again.")
    subprocess.run(["docker", "rm", ids["legalx"], ids["legalx-proxy"]], check=True)
    start = ["linchpin-stack", "start", "."] if ":compose.release.yaml" in files else ["docker", "compose", "up", "-d"]
    subprocess.run(start, check=True)
    # Docker refuses to remove a network that still has an endpoint.
    subprocess.run(["docker", "network", "rm", *networks], check=True)
    print("In Manage plugins, review LegalX again and check the hosted destination.")


if __name__ == "__main__":
    if sys.argv[1:] == ["--migrate-legalx"]:
        try:
            migrate_legalx()
        except (OSError, subprocess.CalledProcessError, ValueError, KeyError, EOFError):
            sys.exit("Migration stopped. Check the stack settings and Docker. See the rollback steps in DESKTOP.md.")
    elif len(sys.argv) == 1:
        main()
    else:
        sys.exit("Unknown setup option.")
