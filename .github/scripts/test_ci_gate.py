from pathlib import Path
import unittest

import yaml

from ci_gate import applies, judge


def run(path, conclusion, identifier=1, status="completed"):
    return {"id": identifier, "path": path, "status": status, "conclusion": conclusion}


class GateTests(unittest.TestCase):
    def test_verdict(self):
        for conclusion in ("failure", "cancelled", "timed_out", "startup_failure"):
            self.assertEqual(judge(["a"], [run("a", conclusion)])[0], ["a"])
        self.assertEqual(judge(["a"], [run("a", "success")]), ([], [], []))
        self.assertEqual(judge(["a"], [run("a", None, status="queued")])[1], ["a"])
        self.assertEqual(judge(["a"], [])[2], ["a"])
        self.assertEqual(judge([], []), ([], [], []))
        # A run that the filters did not predict still counts.
        self.assertEqual(judge([], [run("b", "failure")])[0], ["b"])
        # A newer run of one workflow replaces the older one.
        self.assertEqual(judge(["a"], [run("a", "success", 2), run("a", "cancelled", 1)])[0], [])

    def test_the_repository_filters(self):
        def selected(base, *files):
            return {
                file.name for file in Path(__file__).parents[1].glob("workflows/*.yml")
                if file.name != "ci-gate.yml" and applies(yaml.safe_load(file.read_text()), base, files)
            }

        for base in ("dev", "main"):
            self.assertIn("services-and-go.yml", selected(base, "services/auth/src/lib.rs"))
            self.assertIn("services-and-go.yml", selected(base, "deploy/firm/backup/go.mod"))
            self.assertIn("apps.yml", selected(base, "Cargo.toml"))
            self.assertEqual(selected(base, "README.md"), set())


if __name__ == "__main__":
    unittest.main()
