"""Exercise cache eviction boundaries without compiling or deleting real output."""

import importlib.util
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch


spec = importlib.util.spec_from_file_location("cache", Path(__file__).with_name("prepare-apps-cache.py"))
cache = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cache)


class CacheTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.base = self.root / "linchpin-apps" / "42"
        self.base.mkdir(parents=True)
        self.space = patch.object(cache.shutil, "disk_usage", return_value=SimpleNamespace(free=20 * 1024**3))
        self.space.start()
        self.addCleanup(self.space.stop)

    def test_migrate_once_and_reuse_across_app_jobs(self):
        for app in ("sign", "admin", "share"):
            (self.base / app).mkdir()
            (self.base / app / "artifact").write_text(app)
        other_repo = self.root / "linchpin-apps" / "99"
        other_repo.mkdir()
        (other_repo / "keep").write_text("other repository")
        target = cache.prepare(str(self.root), "42")
        self.assertEqual((target / "artifact").read_text(), "sign")
        self.assertFalse((self.base / "admin").exists())
        self.assertFalse((self.base / "share").exists())
        self.assertEqual(cache.prepare(str(self.root), "42"), target)
        self.assertTrue((target / "artifact").exists())
        self.assertTrue((other_repo / "keep").exists())

    def test_low_space_fails_before_build_if_eviction_cannot_help(self):
        target = self.base / "native"
        target.mkdir()
        (target / "artifact").write_text("disposable")
        cache.shutil.disk_usage.return_value = SimpleNamespace(free=1)
        with self.assertRaises(RuntimeError):
            cache.prepare(str(self.root), "42")
        self.assertEqual(list(target.iterdir()), [])

    def test_oversized_output_is_evicted_but_small_output_survives(self):
        target = self.base / "native"
        target.mkdir()
        (target / "artifact").write_text("disposable")
        with patch.object(cache.subprocess, "check_output", return_value=str(9 * 1024**2)):
            cache.prepare(str(self.root), "42")
        self.assertEqual(list(target.iterdir()), [])

    def test_symlinked_legacy_cache_cannot_delete_outside_data(self):
        outside = self.root / "outside"
        outside.mkdir()
        (outside / "keep").write_text("preserve")
        (self.base / "admin").symlink_to(outside, target_is_directory=True)
        with self.assertRaises(ValueError):
            cache.prepare(str(self.root), "42")
        self.assertTrue((outside / "keep").exists())

    def test_repository_id_cannot_escape_cache_root(self):
        with self.assertRaises(ValueError):
            cache.prepare(str(self.root), "../outside")

    def test_explicit_rebuild_removes_only_this_repository_output(self):
        target = self.base / "native"
        target.mkdir()
        (target / "old-output").write_text("old compiler output")
        other = self.root / "linchpin-apps" / "99"
        other.mkdir()
        (other / "keep").write_text("another repository")
        cache.prepare(str(self.root), "42", rebuild=True)
        self.assertEqual(list(target.iterdir()), [])
        self.assertTrue((other / "keep").exists())


if __name__ == "__main__":
    unittest.main()
