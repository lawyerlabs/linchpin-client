"""Exercise a schema 5 stack with three synthetic Draft package revisions. See RELEASE.md."""

import os
import subprocess
from pathlib import Path

import rehearse_pilot_zip as pilot
import rehearse_release
from rehearse_guided_release import Guided


class OptionalDraft(Guided):
    def steps(self):
        packages = Path(os.environ["DRAFT_REHEARSAL"]).resolve(strict=True)
        self.others = {role: self.image("all", role) for role in self.roles if role not in self.services}
        first, name = self.release(11, {})
        self.set_up(first, name)
        self.tool("install", self.stack, first, "--approve", name)
        self.probe()
        key = self.stack / "data/draft-state/key"
        assert not key.exists() and "No apps" in self.tool("app-list", self.stack)

        def install(revision, code=0):
            folder = packages / f"rev{revision}"
            title = self.tool("app-show", folder, "draft").splitlines()[0]
            assert title.endswith(f" (revision {revision})") and title.startswith("linchpin.draft ")
            result = self.tool("app-install", self.stack, folder, "--approve", title.split(" (")[0], code=code)
            if code:
                assert "The app did not start correctly" in result

        def check(revision):
            assert key.read_bytes() == original
            assert f"(revision {revision})" in self.tool("app-list", self.stack)
            pilot.compose(self.stack, "exec", "-T", "edge", "python3", "-c", """
import http.client
connection = http.client.HTTPConnection('127.0.0.2', 8785, timeout=5)
connection.request('GET', '/')
assert 400 <= connection.getresponse().status < 500
""")

        try:
            install(1)
            original = key.read_bytes()
            check(1)
            install(2, code=1)
            check(1)
            install(3)
            check(3)
            release, name = self.release(12, {})
            self.tool("update", self.stack, release, "--approve", name)
            check(3)
            self.tool("app-remove", self.stack, "draft")
            assert "No apps" in self.tool("app-list", self.stack)
            install(3)
            check(3)
            self.tool("app-remove", self.stack, "draft")
            self.restore(release, name, self.data())
            install(3)
            check(3)
            self.tool("app-remove", self.stack, "draft")
        finally:
            # The app uses a separate project, even when the installation was interrupted.
            subprocess.run(["docker", "compose", "-p", self.project + "-draft", "-f", "-",
                            "down", "--remove-orphans"], input=b"services: {}", capture_output=True, check=False)


if __name__ == "__main__":
    rehearse_release.main(OptionalDraft, __doc__)
