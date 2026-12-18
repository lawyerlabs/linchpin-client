"""Render the #342 proposal with generated fake digests; never run a container."""

import json
import os
from pathlib import Path
import re
import subprocess
import unittest

HERE = Path(__file__).resolve().parent
ROLES = ("linchpin-web", "auth", "share", "init", "backup", "tailscale")


def fixture():
    # Deliberately nonexistent images; these are not release signing fixtures.
    return [(role, f"ghcr.io/lawyerlabs/linchpin/{role}@sha256:{i:064x}")
            for i, role in enumerate(ROLES, 1)]


def fixture_env(images):
    """Check the *proposed* role map before rendering; not a signature verifier."""
    if tuple(role for role, _ in images) != ROLES:
        raise ValueError("expected exactly the proposed ordered firm-local roles")
    result = {}
    for role, image in images:
        name = re.escape(f"ghcr.io/lawyerlabs/linchpin/{role}")
        if not re.fullmatch(name + r"@sha256:[0-9a-f]{64}", image):
            raise ValueError("expected an immutable digest from the proposed role repository")
        result["FIRM_IMAGE_" + role.upper().replace("-", "_")] = image
    return result


def render(images):
    env = fixture_env(images)
    output = subprocess.run(
        ["docker", "compose", "--env-file", os.devnull, "--profile", "topology-preview",
         "-f", str(HERE / "compose.preview.yaml"), "config", "--format", "json"],
        env=dict(os.environ, **env), capture_output=True, text=True, check=True, timeout=15,
    )
    return json.loads(output.stdout)


class PreviewTests(unittest.TestCase):
    def test_each_service_uses_its_role_and_both_edges_use_the_same_image(self):
        images = dict(fixture())
        services = render(fixture())["services"]
        self.assertEqual(set(services), set(ROLES) - {"tailscale"} | {"staff-edge", "recipient-edge"})
        for service, config in services.items():
            role = "tailscale" if service.endswith("-edge") else service
            self.assertEqual(config["image"], images[role])

    def test_only_recipient_transit_is_shared_and_no_host_ports_are_published(self):
        stack = render(fixture())
        services = stack["services"]
        for product in ("auth", "linchpin-web", "share"):
            self.assertEqual(services[product]["network_mode"], "service:staff-edge")
            self.assertFalse(services[product].get("networks"))
        for task in ("init", "backup"):
            self.assertEqual(services[task]["network_mode"], "none")
        staff, recipient = services["staff-edge"], services["recipient-edge"]
        self.assertEqual(set(staff["networks"]) & set(recipient["networks"]), {"share-recipient-transit"})
        self.assertTrue(stack["networks"]["share-recipient-transit"]["internal"])
        self.assertNotEqual(staff["volumes"][0]["source"], recipient["volumes"][0]["source"])
        self.assertFalse(any(s.get("ports") for s in services.values()))
        self.assertTrue(all(s["pull_policy"] == "never" and s["profiles"] == ["topology-preview"]
                            for s in services.values()))

    def test_rejects_wrong_roles_and_image_references(self):
        images = fixture()
        cases = (
            images[:-1],
            images + [("signing", images[-1][1])],
            images[:-1] + [images[0]],
            [(images[0][0], images[1][1])] + images[1:],
            [(images[0][0], images[0][1].replace("ghcr.io", "example.invalid"))] + images[1:],
            [(images[0][0], images[0][1].split("@")[0] + ":latest")] + images[1:],
        )
        for case in cases:
            with self.subTest(case=case), self.assertRaises(ValueError):
                fixture_env(case)


if __name__ == "__main__":
    unittest.main()
