import json
from pathlib import Path
import unittest

import release_manifest as release

FIXTURE = Path(__file__).parents[2] / "linchpin/contracts/firm-apps/fixtures/release-v4-envelope.json"


class ReleaseManifest(unittest.TestCase):
    lines = [f"{role} sha256:{index:064x}" for index, role in enumerate(release.ROLES)]

    def test_is_schema_5_without_the_bundled_draft_image(self):
        made = release.manifest("v1.2.3", "security", reversed(self.lines))
        # The order of the digests does not matter. The order of the images does.
        self.assertEqual(made["schema"], 5)
        self.assertIs(made["recovery_guard"], True)
        self.assertEqual([image["role"] for image in made["images"]], list(release.ROLES))
        self.assertNotIn("draft", [image["role"] for image in made["images"]])
        self.assertEqual(len(made["images"]), 8)
        for index, image in enumerate(made["images"]):
            self.assertEqual(image["reference"], f"{release.REPOSITORY}/{image['role']}@sha256:{index:064x}")
        self.assertEqual((made["product"], made["state"], made["channel"]), ("linchpin", "published", "stable"))
        self.assertEqual((made["release_id"], made["revision"], made["release_type"]), ("v1.2.3", 1002003, "security"))
        # Schema 5 carries no payloads, like schema 4.
        self.assertNotIn("payloads", made)
        # The schema-4 fixture keeps its nine roles and draft, so it stays strict:
        # a schema-4 manifest must not be produced by this generator.
        fixture = json.loads(FIXTURE.read_text())["manifest"]
        self.assertEqual(fixture["schema"], 4)
        self.assertEqual(len(fixture["images"]), 9)
        self.assertIn("draft", [image["role"] for image in fixture["images"]])
        self.assertNotEqual([image["role"] for image in made["images"]], [image["role"] for image in fixture["images"]])

    def test_revision_increases_with_the_version(self):
        tags = ["v0.0.1", "v0.0.999", "v0.1.0", "v0.999.999", "v1.0.0", "v999.999.999"]
        numbers = [release.revision(tag) for tag in tags]
        self.assertEqual(numbers, sorted(set(numbers)))

    def test_refuses_wrong_input(self):
        for tag in ("1.2.3", "v1.2", "v1.2.3-rc1", "v01.2.3", "v1.1000.0", "v0.0.0", "v1.2.3\n"):
            with self.assertRaises(ValueError, msg=tag):
                release.manifest(tag, "feature", self.lines)
        with self.assertRaises(ValueError):
            release.manifest("v1.2.3", "other", self.lines)
        # A draft digest is refused: schema 5 has no bundled draft image.
        with self.assertRaises(ValueError):
            release.manifest("v1.2.3", "feature", self.lines + ["draft sha256:" + "0" * 64])
        for lines in (self.lines[1:], self.lines + self.lines[:1], self.lines[1:] + ["other sha256:" + "0" * 64],
                      self.lines[1:] + ["app sha256:" + "0" * 63], self.lines[1:] + ["app"]):
            with self.assertRaises(ValueError):
                release.manifest("v1.2.3", "feature", lines)


if __name__ == "__main__":
    unittest.main()
