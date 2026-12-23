"""Collect Docker Desktop setup settings interactively and emit JSON.

Prompts are read from /dev/tty and the SMTP password via getpass, so no
secret ever appears in command arguments, shell history or a host file.
The JSON goes to stdout only, for piping into `docker compose ... init`.
Takes no arguments.
"""

import getpass
import json
import sys


def prompt(text):
    """Read one line from the terminal, never from stdin or argv."""
    with open("/dev/tty") as tty:
        sys.stderr.write(text)
        sys.stderr.flush()
        return tty.readline().strip()


def read_password():
    """Read the SMTP password without echo, from the terminal only."""
    return getpass.getpass("SMTP password: ", stream=sys.stderr)


def build_config(hostname, admin_name, admin_email, smtp):
    config = {"hostname": hostname}
    if admin_name:
        config["admin_name"] = admin_name
    if admin_email:
        config["admin_email"] = admin_email
    if smtp:
        config["smtp"] = smtp
    return config


def main():
    hostname = prompt("Node hostname (assigned .ts.net DNS name): ")
    if not hostname:
        sys.exit("A hostname is required.")
    admin_name = prompt("First admin display name (blank to skip if already initialized): ")
    admin_email = prompt("First admin email (blank to skip if already initialized): ")
    smtp = None
    host = prompt("SMTP relay host (blank if Auth is already configured): ")
    if host:
        try:
            port = int(prompt("SMTP STARTTLS port [587]: ") or "587")
        except ValueError:
            sys.exit("SMTP port must be a number.")
        smtp = {
            "host": host,
            "port": port,
            "tls": "starttls",
            "from": prompt("SMTP sender address: "),
        }
        username = prompt("SMTP username (blank for a relay without authentication): ")
        if username:
            password = read_password()
            if not password:
                sys.exit("An SMTP password is required with an SMTP username.")
            smtp["username"] = username
            smtp["password"] = password
    json.dump(build_config(hostname, admin_name, admin_email, smtp), sys.stdout)
    sys.stdout.write("\n")


if __name__ == "__main__":
    main()
