#!/usr/bin/env python3
"""Rehearse the guided setup with a signed release: prepare, setup, install, update, rollback,
recovery, and a restore on a new computer. The two Tailscale devices are synthetic.

Synthetic data and the public test key only. See RELEASE.md, Rehearse.
"""

import re
import shutil
import sqlite3
import subprocess
import sys

import rehearse_pilot_zip as pilot
import rehearse_release
from rehearse_release import COMPOSE, bad, run


class Guided(rehearse_release.Rehearsal):
    schema = 5
    recovery_guard = True
    compose_dir = COMPOSE
    roles = tuple(role for role in rehearse_release.ROLES if role != "draft")
    services = ("app", "auth", "share", "plugins", "canlii")
    folders = ("auth-state", "app-state", "share-state", "plugins-state")
    data_root = "data"
    bad_updates = (bad("plugins", "plugins.db"), bad("share", "share.sqlite", "share-server", "/instance/share-state"),)

    def source(self, role):
        # The stack does not use the Tailscale image of the release yet.
        return self.args.images.format(role="auth" if role == "tailscale" else role)

    def new_folder(self):
        """Unzip the guided setup, with synthetic devices from an image with Python."""
        archive = self.work / "guided.zip"
        archive.unlink(missing_ok=True)
        run(sys.executable, str(self.compose_dir / "make-pilot-zip.py"), "rehearsal", self.others["init"], str(archive))
        shutil.unpack_archive(archive, self.work / "zip")
        (self.work / "zip/linchpin-client-rehearsal").rename(self.stack)
        settings = self.stack / ".env"
        text = settings.read_text()
        user = self.stack.stat()
        for name, value in {"COMPOSE_PROJECT_NAME": self.project, "RUN_UID": user.st_uid, "RUN_GID": user.st_gid}.items():
            text = re.sub(rf"(?m)^{name}=.*$", f"{name}={value}", text)
        text = re.sub(r"(?m)^(COMPOSE_FILE=.*)$", r"\1:rehearsal.yaml", text)
        # No rehearsal downloads the speech model.
        settings.write_text(text + f"SHARE_NETWORK={self.args.share_network}\nLINCHPIN_MODEL_DOWNLOAD=off\n")
        (self.stack / "rehearsal.yaml").write_text(pilot.OVERLAY)
        (self.stack / "device.py").write_text(pilot.DEVICE)
        (self.stack / "canlii.py").write_text(pilot.CANLII)

    def set_up(self, release, name):
        self.new_folder()
        self.tool("install", self.stack, release, "--approve", name, code=1)
        self.tool("prepare", self.stack, release, "--approve", name)
        pilot.token(pilot.in_terminal(self.stack, ["init"], pilot.ANSWERS))
        # Register the recovery recipient before the first unattended update.
        pilot.compose(self.stack, "stop")
        self.key = pilot.recovery_key(pilot.in_terminal(self.stack, ["backup"], [("(not shown):", pilot.recovery_key)]))

    def probe(self):
        pilot.compose(self.stack, "exec", "-T", "edge", "python3", "-c", pilot.PROBE)
        pilot.compose(self.stack, "exec", "-T", "share-edge", "python3", "-c", pilot.SHARE_PROBE)
        pilot.probe_canlii(self.stack)

    def steps(self):
        (release, name), before = super().steps()
        self.probe()
        self.restore(release, name, before)

    def restore(self, release, name, before):
        revision = int(name.rsplit("-", 1)[1])
        print("Backup, then restore on a new computer")
        self.tool("stop", self.stack)
        pilot.in_terminal(self.stack, ["backup"], [])
        backups = self.work / "backups"
        shutil.copytree(self.stack / "backups", backups)
        self.docker_compose("--profile", "*", "down", "--volumes")
        subprocess.run(["docker", "run", "--rm", "--network", "none", "--user", "0:0", "--volume", f"{self.stack}:/stack", "--entrypoint",
                        "/bin/rm", self.source("auth"), "-rf", "/stack/data", "/stack/.release"], check=True)
        shutil.rmtree(self.stack)
        self.new_folder()
        shutil.copytree(backups, self.stack / "backups", dirs_exist_ok=True)
        self.tool("prepare", self.stack, release, "--approve", name)
        pilot.in_terminal(self.stack, ["restore"], [("(not shown):", self.key), ("Type yes:", "yes")])
        kept = ("app-state/firm-settings.bin", "app-state/firm.key", "app-state/draft.key", "app-state/records",
                "app-state/drafts", "app-state/sign-registration-required", "app-state/registration.json")
        restored = self.data()
        for path in set(before) | set(restored):
            if not path.startswith("app-state/") or path.startswith(kept):
                assert before.get(path) == restored.get(path), path

        def plan():
            with sqlite3.connect(self.stack / "data/share-state/share.sqlite") as db:
                return db.execute("SELECT deployment_id, receipt, revision, clock_high_water FROM plan").fetchone()

        previous = plan()
        # Recreate configuration and empty mounts that the encrypted archive excludes.
        pilot.in_terminal(self.stack, ["init"], [("[y/N]:", "")])
        self.tool("install", self.stack, release, "--approve", name)
        # Setup issues a fresh sign-in link and advances Share's clock.
        assert (self.stack / "data/app-state/lock").read_bytes() == b""
        current = plan()
        assert current[:3] == previous[:3] and current[3] >= previous[3]
        self.assert_in_service(revision, restored, lambda path: path in {
            "app-state/lock", "auth-state/auth.db:bootstrap_links", "share-state/share.sqlite:plan"})
        self.probe()


if __name__ == "__main__":
    rehearse_release.main(Guided, __doc__)
