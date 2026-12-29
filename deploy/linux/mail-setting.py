#!/usr/bin/env python3
"""Keep the firm's one mail setting for install.sh. Runs as root.

  new   Store the setting on standard input, with a copy of its password file.
  move  Move the settings of an earlier installation. An interruption at any point leaves each
        service with a setting that works, and a second run completes the move.
"""

import argparse
import json
import os
from pathlib import Path
import pwd
import subprocess
import sys
import uuid


def write(path, value, mode, uid, gid):
    temporary = path.with_name(path.name + ".tmp")
    temporary.unlink(missing_ok=True)
    with open(os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as file:
        file.write(value)
        os.fchown(file.fileno(), uid, gid)
        os.fchmod(file.fileno(), mode)
    temporary.replace(path)


def encode(value):
    return json.dumps(value, indent=2).encode() + b"\n"


def password_file(mail):
    """The password file that a mail setting names, or None."""
    path = mail["smtp"].get("password_file") if isinstance(mail, dict) and "smtp" in mail else None
    return Path(path) if path else None


def content(mail):
    """A mail setting with its password in place of the file name, to compare two of them."""
    path = password_file(mail)
    return {**mail["smtp"], "password_file": path.read_bytes() if path.is_file() else None} if path else mail


def describe(mail):
    if mail == "disabled":
        return "off"
    if "smtp" not in mail:
        return f"the program {mail['executable']}"
    return f"from {mail['smtp']['from']} through {mail['smtp']['host']}, port {mail['smtp']['port']}"


class Setting:
    def __init__(self, folder, service):
        self.folder, self.service, self.file = folder, service, folder / "mail.json"

    def save(self, mail, accept=lambda candidate: None):
        """Put a setting in use in one operation, if `accept` does not refuse it."""
        try:
            if path := password_file(mail):
                if not path.is_file():
                    sys.exit(f"install: the mail password file {path} is absent. Restore it and run this again.")
                copy = self.folder / f"smtp-password-{uuid.uuid4().hex}"
                write(copy, path.read_bytes(), 0o600, self.service.pw_uid, self.service.pw_gid)
                mail = {"smtp": {**mail["smtp"], "password_file": str(copy)}}
            candidate = self.folder / "mail.json.candidate"
            write(candidate, encode(mail), 0o600, self.service.pw_uid, self.service.pw_gid)
            accept(candidate)
            candidate.replace(self.file)
        finally:
            # After a refusal, this keeps the password in use and removes the new one.
            used = password_file(json.loads(self.file.read_text())) if self.file.is_file() else None
            for path in self.folder.glob("smtp-password-*"):
                if path != used:
                    path.unlink()


def select(ours, theirs, answer):
    """Auth and Sign each had a setting. If they are different, a person selects one."""
    if theirs is None or content(ours) == content(theirs):
        return ours
    if not answer:
        print("\nLinchpin now has one mail setting. This server has two, and they are different:\n"
              f"  auth: {describe(ours)}\n  sign: {describe(theirs)}", file=sys.stderr)
        if not sys.stdin.isatty():
            sys.exit("install: set MAIL_SETTING=auth or MAIL_SETTING=sign to select one. Nothing was changed.")
        while (answer := input("Which one do you want to use for all emails? [auth/sign]: ").strip()) not in ("auth", "sign"):
            pass
    return ours if answer == "auth" else theirs


def move(config, setting, check, answer=None):
    auth_file, app_file = config / "auth.json", config / "linchpin-app.json"
    auth, app = json.loads(auth_file.read_text()), json.loads(app_file.read_text())
    candidate = config / "auth.json.candidate"

    def replace(path, value, like):
        """An operator can have changed the owner or the mode of a configuration file."""
        info = like.stat()
        write(path, encode(value), info.st_mode & 0o777, info.st_uid, info.st_gid)

    def accept(mail_file):
        replace(candidate, {**wanted, "mail_file": str(mail_file)}, auth_file)
        check(candidate)

    wanted = {**auth, "mail_file": str(setting.file)}
    ours = wanted.pop("email_delivery", None)
    if ours is not None:
        setting.save(select(ours, app.get("sign", {}).get("mail"), answer), accept)
        accept(setting.file)
        candidate.replace(auth_file)
    wanted_app = {**app, "mail_file": str(setting.file)}
    if "sign" in app:
        wanted_app["sign"] = {key: value for key, value in app["sign"].items() if key != "mail"}
    if wanted_app != app:
        replace(app_file, wanted_app, app_file)
    # Only the file that an earlier install.sh made. A file of the operator stays.
    (config / "smtp-password").unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("action", choices=("new", "move"))
    parser.add_argument("config", type=Path)
    parser.add_argument("folder", type=Path)
    parser.add_argument("user")
    parser.add_argument("auth_server")
    parser.add_argument("--use", choices=("auth", "sign"), help="the setting to keep if the two are different")
    args = parser.parse_args()
    service = pwd.getpwnam(args.user)
    setting = Setting(args.folder, service)

    def check(path):
        # The service refuses a private file of another user, so the check runs as the service.
        if subprocess.run([args.auth_server, "check-config", "--config", str(path)], stdout=subprocess.DEVNULL,
                          user=service.pw_uid, group=service.pw_gid, extra_groups=[]).returncode:
            sys.exit("install: Auth refused the mail setting. The earlier one stays in use.")

    if args.action == "new":
        setting.save(json.load(sys.stdin))
    else:
        move(args.config, setting, check, args.use)


if __name__ == "__main__":
    main()
