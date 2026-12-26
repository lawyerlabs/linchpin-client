"""Exercise workspace-local target safety/rebuild without compiling."""

import importlib.util
from pathlib import Path
import tempfile
import unittest


spec = importlib.util.spec_from_file_location("cache", Path(__file__).with_name("prepare-apps-cache.py"))
cache = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cache)


class CacheTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()

    def test_creates_and_reuses_workspace_target(self):
        target = cache.prepare(str(self.root), "42")
        self.assertEqual(target, self.root / ".cargo-target")
        (target / "artifact").write_text("built")
        self.assertEqual(cache.prepare(str(self.root), "42"), target)
        self.assertEqual((target / "artifact").read_text(), "built")

    def test_explicit_rebuild_removes_only_target(self):
        target = cache.prepare(str(self.root), "42")
        (target / "old-output").write_text("stale")
        (self.root / "keep").write_text("workspace file")
        cache.prepare(str(self.root), "42", rebuild=True)
        self.assertEqual(list(target.iterdir()), [])
        self.assertEqual((self.root / "keep").read_text(), "workspace file")

    def test_symlinked_target_cannot_delete_outside_data(self):
        outside = self.root / "outside"
        outside.mkdir()
        (outside / "keep").write_text("preserve")
        (self.root / ".cargo-target").symlink_to(outside, target_is_directory=True)
        with self.assertRaises(ValueError):
            cache.prepare(str(self.root), "42", rebuild=True)
        self.assertTrue((outside / "keep").exists())

    def test_repository_id_cannot_escape_workspace(self):
        with self.assertRaises(ValueError):
            cache.prepare(str(self.root), "../outside")

    def test_relative_workspace_rejected(self):
        with self.assertRaises(ValueError):
            cache.prepare("relative/path", "42")


if __name__ == "__main__":
    unittest.main()
