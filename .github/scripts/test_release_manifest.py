import json
from pathlib import Path
import unittest

import release_manifest as release

FIXTURE = Path(__file__).parents[2] / "linchpin/contracts/firm-apps/fixtures/release-v4-envelope.json"


class ReleaseManifest(unittest.TestCase):
    lines = [f"{role} sha256:{index:064x}" for index, role in enumerate(release.ROLES)]

    def test_has_the_fields_and_images_of_the_signed_contract_fixture(self):
        fixture = json.loads(FIXTURE.read_text())["manifest"]
        # The order of the digests does not matter. The order of the images does.
        made = release.manifest("v1.2.3", "security", reversed(self.lines))
        self.assertEqual(set(made), set(fixture))
        self.assertEqual([image["role"] for image in made["images"]], [image["role"] for image in fixture["images"]])
        for index, (image, expected) in enumerate(zip(made["images"], fixture["images"])):
            self.assertEqual(image["reference"].split("@")[0], expected["reference"].split("@")[0])
            self.assertTrue(image["reference"].endswith(f"@sha256:{index:064x}"))
        for field in ("schema", "product", "state", "channel"):
            self.assertEqual(made[field], fixture[field])
        self.assertEqual((made["release_id"], made["revision"], made["release_type"]), ("v1.2.3", 1002003, "security"))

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
        for lines in (self.lines[1:], self.lines + self.lines[:1], self.lines[1:] + ["other sha256:" + "0" * 64],
                      self.lines[1:] + ["app sha256:" + "0" * 63], self.lines[1:] + ["app"]):
            with self.assertRaises(ValueError):
                release.manifest("v1.2.3", "feature", lines)


if __name__ == "__main__":
    unittest.main()
