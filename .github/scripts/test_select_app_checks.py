"""Guard affected-app selection, including transitive test dependencies."""

import copy
import importlib.util
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch


spec = importlib.util.spec_from_file_location("selection", Path(__file__).with_name("select-app-checks.py"))
selection = importlib.util.module_from_spec(spec)
spec.loader.exec_module(selection)


class SelectionTests(unittest.TestCase):
    def setUp(self):
        self.root = Path("/synthetic")
        names = set(package for group in selection.GROUPS.values() for package in group)
        locations = {
            "linchpin-sign": "apps/sign", "linchpin-admin": "apps/admin",
            "linchpin-share": "apps/share", "linchpin-share-cli": "apps/share-cli",
            "linchpin-share-server": "ee/services/share", "linchpin-share-viewer": "ee/services/share/viewer",
            "linchpin-web": "services/linchpin-web", "linchpin-web-share-module": "services/linchpin-web/share-module",
            "linchpin-graph": "ee/crates/graph",
        }
        names.add("linchpin-theme")
        locations.update({name: "crates/" + name.removeprefix("linchpin-") for name in names if name not in locations})
        self.locations = locations
        graph = {name: [] for name in names}
        graph["linchpin-sign"] = ["linchpin-workspace", "linchpin-graph"]
        graph["linchpin-graph"] = []
        graph["linchpin-admin"] = ["linchpin-workspace", "linchpin-share-client", "linchpin-share-server"]
        graph["linchpin-workspace"] = ["linchpin-theme"]
        graph["linchpin-share"] = ["linchpin-theme", "linchpin-share-client"]
        graph["linchpin-share-client"] = ["linchpin-share-workflow"]
        graph["linchpin-web"] = ["linchpin-auth-client"]
        graph["linchpin-web-share-module"] = ["linchpin-share-workflow"]
        self.metadata = {"packages": [
            {"name": name, "manifest_path": str(self.root / locations[name] / "Cargo.toml"),
             "dependencies": [{"path": str(self.root / locations[dep])} for dep in graph[name]]}
            for name in names
        ]}

    def selected(self, paths, product="all"):
        return selection.select(self.metadata, self.root, paths, product)

    def selected_without(self, name, paths, product="all"):
        metadata = {"packages": [p for p in self.metadata["packages"] if p["name"] != name]}
        return selection.select(metadata, self.root, paths, product)

    def test_browser_package_names_follow_current_manifest_directories(self):
        resolved = selection.resolved_groups(self.metadata, self.root)
        self.assertEqual(resolved["linchpin-web"][:2], ["linchpin-web", "linchpin-web-share-module"])

    def test_browser_package_names_follow_t0b_manifest_directories(self):
        metadata = copy.deepcopy(self.metadata)
        replacements = {
            "linchpin-web": ("linchpin-app", "services/app"),
            "linchpin-web-share-module": ("linchpin-app-share-module", "services/app/share-module"),
        }
        for package in metadata["packages"]:
            replacement = replacements.get(package["name"])
            if replacement:
                package["name"], relative_directory = replacement
                package["manifest_path"] = str(self.root / relative_directory / "Cargo.toml")
        for package in metadata["packages"]:
            for dependency in package["dependencies"]:
                for old_name, (new_name, _) in replacements.items():
                    if dependency.get("path", "").endswith(self.locations[old_name]):
                        dependency["path"] = str(self.root / replacements[old_name][1])
        resolved = selection.resolved_groups(metadata, self.root)
        self.assertEqual(resolved["linchpin-web"][:2], ["linchpin-app", "linchpin-app-share-module"])
        self.assertEqual(selection.select(metadata, self.root, ["services/app/src/router.rs"]), ["linchpin-web"])
        self.assertEqual(selection.select(metadata, self.root, ["services/app/share-module/src/lib.rs"]), ["linchpin-web"])

    def test_local_edit_selects_only_its_app(self):
        self.assertEqual(self.selected(["apps/sign/src/ui.rs"]), ["sign"])
        self.assertEqual(self.selected(["apps/admin/src/ui.rs"]), ["admin"])
        self.assertEqual(self.selected(["apps/share/src/ui.rs"]), ["share"])

    def test_shared_theme_and_upstream_pin_changes_select_all(self):
        for path in ["crates/linchpin-theme/src/lib.rs", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo/config.toml"]:
            with self.subTest(path=path):
                self.assertEqual(self.selected([path]), list(selection.GROUPS))

    def test_transitive_dev_dependency_selects_admin_and_share(self):
        self.assertEqual(self.selected(["crates/share-client/src/lib.rs"]), ["share", "admin"])
        self.assertEqual(self.selected(["crates/share-workflow/src/lib.rs"]), ["share", "admin", "linchpin-web"])

    def test_linchpin_web_and_its_share_module_select_linchpin_web(self):
        self.assertEqual(self.selected(["services/linchpin-web/src/router.rs"]), ["linchpin-web"])
        self.assertEqual(self.selected(["services/linchpin-web/share-module/src/lib.rs"]), ["linchpin-web"])
        self.assertEqual(self.selected(["crates/auth-client/src/admission.rs"]), ["linchpin-web"])

    def test_deleted_crate_unknown_to_current_graph_checks_all(self):
        self.assertEqual(self.selected(["crates/removed/src/lib.rs"]), list(selection.GROUPS))

    def test_service_move_pair_keeps_full_coverage(self):
        paths = ["services/linchpin-web/src/router.rs", "services/app/src/router.rs"]
        self.assertEqual(self.selected(paths), list(selection.GROUPS))

    def test_cross_app_move_checks_both_owners(self):
        self.assertEqual(self.selected(["apps/sign/src/old.rs", "apps/admin/src/new.rs"]), ["sign", "admin"])

    def test_manual_scope_and_no_comparison_base(self):
        self.assertEqual(self.selected(None), list(selection.GROUPS))
        self.assertEqual(self.selected(None, "share"), ["share"])
        with self.assertRaises(ValueError):
            self.selected(None, "unknown")
        with patch.object(selection.subprocess, "run", return_value=SimpleNamespace(returncode=1)):
            self.assertIsNone(selection.changed_paths({"before": "a" * 40}, "push"))
        self.assertIsNone(selection.changed_paths({"before": "0" * 40}, "push"))

    def test_graph_edit_selects_graph_and_dependents(self):
        self.assertEqual(self.selected(["ee/crates/graph/src/lib.rs"]), ["sign", "graph"])
        self.assertEqual(self.selected(["ee/crates/graph/tests/it/main.rs"]), ["sign", "graph"])
        self.assertEqual(self.selected(None, "graph"), ["graph"])

    def test_absent_graph_does_not_break_ordinary_selection(self):
        available = [g for g in selection.GROUPS if g != "graph"]
        self.assertEqual(self.selected_without("linchpin-graph", ["apps/sign/src/ui.rs"]), ["sign"])
        self.assertEqual(self.selected_without("linchpin-graph", ["crates/share-workflow/src/lib.rs"]), ["share", "admin", "linchpin-web"])
        self.assertEqual(self.selected_without("linchpin-graph", ["Cargo.toml"]), available)
        self.assertEqual(self.selected_without("linchpin-graph", None), available)
        self.assertEqual(self.selected_without("linchpin-graph", ["ee/crates/graph/src/lib.rs"]), available)
        self.assertEqual(self.selected_without("linchpin-graph", ["crates/removed/src/lib.rs"]), available)

    def test_graph_dispatch_reports_absent_package(self):
        with self.assertRaisesRegex(ValueError, "linchpin-graph"):
            self.selected_without("linchpin-graph", None, "graph")

    def test_graph_manifest_without_workspace_membership_is_not_masked(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            metadata = copy.deepcopy(self.metadata)
            for package in metadata["packages"]:
                package["manifest_path"] = str(root / Path(package["manifest_path"]).relative_to(self.root))
            manifest = root / "ee/crates/graph/Cargo.toml"
            manifest.parent.mkdir(parents=True)
            manifest.write_text('[package]\nname = "linchpin-graph"\n', encoding="utf-8")
            metadata = {"packages": [p for p in metadata["packages"] if p["name"] != "linchpin-graph"]}
            with self.assertRaisesRegex(ValueError, "linchpin-graph"):
                selection.select(metadata, root, None)

    def test_missing_unexpected_package_is_not_masked(self):
        with self.assertRaises(ValueError):
            self.selected_without("linchpin-sign", ["apps/sign/src/ui.rs"])
        with self.assertRaises(ValueError):
            self.selected_without("linchpin-sign", None)

    def test_docs_only_does_not_claim_app_execution(self):
        self.assertEqual(self.selected(["apps/admin/README.md"]), [])


if __name__ == "__main__":
    unittest.main()
