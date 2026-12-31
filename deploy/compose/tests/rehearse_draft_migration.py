"""Restore a synthetic bundled Draft stack on the new host. See RELEASE.md."""

import json
import os
from pathlib import Path

import rehearse_release
from rehearse_guided_release import Guided


class Migration(Guided):
    def source(self, role):
        if self.schema == 4 and role in ("draft", "init"):
            return os.environ["LEGACY_IMAGES"].format(role=role)
        return super().source(role)

    def steps(self):
        self.schema = 4
        self.roles = rehearse_release.ROLES
        self.services = (*Guided.services, "draft")
        self.compose_dir = Path(os.environ["LEGACY_COMPOSE"]).resolve(strict=True)
        self.others = {role: self.image("old", role) for role in self.roles if role not in self.services}
        first, name = self.release(21, {})
        self.set_up(first, name)
        self.tool("install", self.stack, first, "--approve", name)
        key = self.stack / "data/draft-state/key"
        original = key.read_bytes()
        config = self.stack / "data/plugins-config/plugins.json"
        assert json.loads(config.read_text())["draft"]["manifest_file"] == "/instance/draft-package/manifest.json"
        package = Path(os.environ["DRAFT_REHEARSAL"]).resolve(strict=True) / "rev1"
        title = self.tool("app-show", package, "draft").split(" (")[0]
        command = ("app-install", self.stack, package, "--approve", title)
        assert "bundled Draft" in self.tool(*command, code=1)

        self.schema, self.roles, self.services = Guided.schema, Guided.roles, Guided.services
        self.compose_dir = Guided.compose_dir
        self.others = {role: self.image("new", role) for role in self.roles if role not in self.services}
        release, name = self.release(22, {})
        self.restore(release, name, self.data())
        assert key.read_bytes() == original
        assert json.loads(config.read_text())["draft"]["manifest_file"] == "/instance/app-packages/draft/manifest.json"
        self.tool(*command)
        try:
            assert key.read_bytes() == original
        finally:
            self.tool("app-remove", self.stack, "draft")


if __name__ == "__main__":
    rehearse_release.main(Migration, __doc__)
