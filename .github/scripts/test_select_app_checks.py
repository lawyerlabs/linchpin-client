"""Guard affected-app selection, including transitive test dependencies."""

import copy
import importlib.util
import json
from pathlib import Path
import tomllib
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
            "linchpin-share-cli": "apps/share-cli",
            "linchpin-share-server": "ee/services/share", "linchpin-share-viewer": "ee/services/share/viewer",
            "linchpin-plugins-service": "ee/services/plugins", "linchpin-draft-service": "ee/services/draft", "capture-mcp": "apps/capture-mcp",
            "linchpin-firm-setup": "apps/firm-setup", "linchpin-convert-cli": "apps/convert-cli",
            "linchpin-web": "services/linchpin-web", "linchpin-web-share-module": "services/linchpin-web/share-module",
            "linchpin-app-sign-module": "services/app/sign-module",
            "linchpin-app-convert-module": "services/app/convert-module",
        }
        names.update({"linchpin-assistant", "linchpin-graph", "linchpin-auth-server"})
        locations.update({
            "linchpin-assistant": "ee/crates/assistant",
            "linchpin-graph": "ee/crates/graph",
            "linchpin-auth-server": "services/auth",
        })
        locations.update({name: "crates/" + name.removeprefix("linchpin-") for name in names if name not in locations})
        self.locations = locations
        graph = {name: [] for name in names}
        graph["linchpin-assistant"] = ["linchpin-graph"]
        graph["linchpin-share-cli"] = ["linchpin-share-client"]
        graph["linchpin-share-client"] = ["linchpin-share-workflow"]
        graph["linchpin-web"] = ["linchpin-app-package", "linchpin-auth-client", "linchpin-assistant", "linchpin-auth-server"]
        graph["linchpin-web-share-module"] = ["linchpin-share-workflow"]
        graph["linchpin-plugins-service"] = ["linchpin-auth-client"]
        graph["linchpin-draft-service"] = ["linchpin-auth-client", "linchpin-sealed-store"]
        graph["linchpin-canlii-plugin"] = []
        graph["linchpin-firm-setup"] = ["linchpin-app-package", "linchpin-sendmail"]
        graph["linchpin-mcp-admission"] = ["linchpin-mcp-http-transport"]
        self.metadata = {"packages": [
            {"name": name, "manifest_path": str(self.root / locations[name] / "Cargo.toml"),
             "dependencies": [{"path": str(self.root / locations[dep])} for dep in graph[name]]}
            for name in names
        ]}

    def selected(self, paths, product="all", metadata=None):
        return selection.select(metadata if metadata is not None else self.metadata, self.root, paths, product)

    def all_groups(self):
        return list(selection.GROUPS) + [selection.EE_CRATES_GROUP]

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
        self.assertEqual(self.selected(["apps/share-cli/src/main.rs"]), ["share"])
        self.assertEqual(self.selected(["services/linchpin-web/src/main.rs"]), ["linchpin-web"])

    def test_toolchain_and_upstream_pin_changes_select_all(self):
        for path in ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo/config.toml"]:
            with self.subTest(path=path):
                self.assertEqual(self.selected([path]), self.all_groups())

    def test_transitive_dependency_selects_each_dependent(self):
        self.assertEqual(self.selected(["crates/share-client/src/lib.rs"]), ["share"])
        self.assertEqual(self.selected(["crates/share-workflow/src/lib.rs"]), ["share", "linchpin-web"])

    def test_linchpin_web_and_its_share_module_select_linchpin_web(self):
        self.assertEqual(self.selected(["services/linchpin-web/src/router.rs"]), ["linchpin-web"])
        self.assertEqual(self.selected(["services/app/sign-module/src/placement.rs"]), ["linchpin-web"])
        self.assertEqual(self.selected(["services/linchpin-web/share-module/src/lib.rs"]), ["linchpin-web"])
        self.assertEqual(self.selected(["crates/auth-client/src/admission.rs"]), ["linchpin-web", "plugins", "draft"])

    def test_plugin_service_edit_selects_plugins(self):
        self.assertEqual(self.selected(["ee/services/plugins/src/lib.rs"]), ["plugins"])

    def test_draft_service_edit_selects_draft(self):
        self.assertEqual(self.selected(["ee/services/draft/src/store.rs"]), ["draft"])

    def test_firm_setup_and_its_dependencies_select_firm_setup(self):
        for path in ["apps/firm-setup/src/stack.rs", "crates/sendmail/src/lib.rs", "deploy/firm/backup/rehearsal/retained.go"]:
            with self.subTest(path=path):
                self.assertEqual(self.selected([path]), ["firm-setup"])

    def test_app_package_edit_selects_the_staff_app_and_firm_setup(self):
        self.assertEqual(self.selected(["crates/app-package/src/lib.rs"]), ["linchpin-web", "firm-setup"])

    def test_convert_cli_edit_selects_convert_cli(self):
        self.assertEqual(self.selected(["apps/convert-cli/src/main.rs"]), ["convert-cli"])

    def test_auth_service_edit_selects_the_app_that_tests_against_it(self):
        self.assertEqual(self.selected(["services/auth/src/lib.rs"]), ["linchpin-web"])

    def test_workflow_starts_for_and_checks_every_workspace_package(self):
        root = Path(__file__).resolve().parents[2]
        workflow = (root / ".github/workflows/apps.yml").read_text(encoding="utf-8")
        triggers = [json.loads(line.split(":", 1)[1]) for line in workflow.splitlines() if line.strip().startswith("paths:")]
        self.assertEqual(len(triggers), 2, "push and pull_request")
        selectable = set(package for group in selection.GROUPS.values() for package in group)
        browser = [directory for directories in selection.BROWSER_PACKAGE_DIRECTORIES.values() for directory in directories]
        # services-and-go.yml checks Auth. The Windows store is empty on Linux.
        elsewhere = ("linchpin-auth-server", "linchpin-windows-store")
        members = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["members"]
        for member in members:
            name = tomllib.loads((root / member / "Cargo.toml").read_text(encoding="utf-8"))["package"]["name"]
            if name not in elsewhere and not member.startswith("ee/crates/"):
                # The browser packages have their old names in GROUPS.
                self.assertIn(name.replace("linchpin-app", "linchpin-web", 1) if member in browser else name, selectable)
            for paths in triggers:
                with self.subTest(member=member):
                    self.assertTrue(any(path.endswith("/**") and f"{member}/".startswith(path[:-2]) for path in paths))

    def test_mcp_crate_change_selects_mcp(self):
        for crate in ["mcp-admission", "mcp-http-transport", "canlii-plugin"]:
            with self.subTest(crate=crate):
                self.assertEqual(self.selected([f"crates/{crate}/src/lib.rs"]), ["mcp"])
        for path in ["apps/capture-mcp/src/main.rs", "linchpin/contracts/shared/mcp/session-admission/vectors/basic.json"]:
            with self.subTest(path=path):
                self.assertEqual(self.selected([path]), ["mcp"])

    def test_deleted_crate_unknown_to_current_graph_checks_all(self):
        self.assertEqual(self.selected(["crates/removed/src/lib.rs"]), self.all_groups())

    def test_service_move_pair_keeps_full_coverage(self):
        paths = ["services/linchpin-web/src/router.rs", "services/app/src/router.rs"]
        self.assertEqual(self.selected(paths), self.all_groups())

    def test_cross_app_move_checks_both_owners(self):
        self.assertEqual(self.selected(["apps/share-cli/src/old.rs", "crates/mcp-admission/src/new.rs"]), ["share", "mcp"])

    def test_manual_scope_and_no_comparison_base(self):
        self.assertEqual(self.selected(None), self.all_groups())
        self.assertEqual(self.selected(None, "share"), ["share"])
        self.assertEqual(self.selected(None, "ee-crates"), ["ee-crates"])
        with self.assertRaises(ValueError):
            self.selected(None, "unknown")
        with patch.object(selection.subprocess, "run", return_value=SimpleNamespace(returncode=1)):
            self.assertIsNone(selection.changed_paths({"before": "a" * 40}, "push"))
        self.assertIsNone(selection.changed_paths({"before": "0" * 40}, "push"))

    def test_ee_crates_are_discovered_sorted(self):
        resolved = selection.resolved_groups(self.metadata, self.root)
        self.assertEqual(resolved[selection.EE_CRATES_GROUP], ["linchpin-assistant", "linchpin-graph"])
        self.assertEqual(selection.ee_crates(self.metadata, self.root), ["linchpin-assistant", "linchpin-graph"])

    def test_ee_crate_change_selects_ee_crates_and_dependents(self):
        self.assertEqual(self.selected(["ee/crates/assistant/src/lib.rs"]), ["linchpin-web", "ee-crates"])
        self.assertEqual(self.selected(["ee/crates/graph/src/lib.rs"]), ["linchpin-web", "ee-crates"])

    def test_draft_contract_data_selects_the_crate_that_checks_it(self):
        path = "linchpin/contracts/draft/contract-v1.json"
        self.assertEqual(self.selected([path]), self.all_groups(), "without the crate, check all")
        metadata = copy.deepcopy(self.metadata)
        metadata["packages"].append({
            "name": "linchpin-draft-contract",
            "manifest_path": str(self.root / "ee/crates/draft-contract/Cargo.toml"),
            "dependencies": [],
        })
        self.assertEqual(self.selected([path], metadata=metadata), ["ee-crates"])

    def test_root_and_github_changes_select_ee_crates(self):
        for path in ["Cargo.toml", "Cargo.lock", ".github/workflows/apps.yml"]:
            with self.subTest(path=path):
                self.assertEqual(self.selected([path]), self.all_groups())

    def test_no_ee_crates_never_selects_ee_crates(self):
        metadata = copy.deepcopy(self.metadata)
        metadata["packages"] = [
            package for package in metadata["packages"]
            if not package["manifest_path"].startswith(str(self.root / "ee/crates/"))
        ]
        for package in metadata["packages"]:
            package["dependencies"] = [
                dependency for dependency in package["dependencies"]
                if "/ee/crates/" not in dependency.get("path", "")
            ]
        self.assertEqual(selection.resolved_groups(metadata, self.root)[selection.EE_CRATES_GROUP], [])
        self.assertEqual(self.selected(["Cargo.toml"], metadata=metadata), list(selection.GROUPS))
        self.assertEqual(self.selected(None, metadata=metadata), list(selection.GROUPS))
        self.assertEqual(self.selected(None, "ee-crates", metadata), [])
        self.assertEqual(self.selected(["apps/share-cli/src/main.rs"], metadata=metadata), ["share"])
        self.assertEqual(self.selected(["ee/crates/assistant/src/lib.rs"], metadata=metadata), list(selection.GROUPS))

    def test_docs_only_does_not_claim_app_execution(self):
        self.assertEqual(self.selected(["docs/README.md"]), [])


if __name__ == "__main__":
    unittest.main()
