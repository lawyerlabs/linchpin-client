"""Make the unsigned schema 5 manifest of a firm release from the image digests.

Usage: release_manifest.py TAG security|feature < DIGESTS > manifest.json
DIGESTS has one line for each image role: ROLE sha256:DIGEST. The owner signs the output as it is.
"""

import json
import re
import sys

REPOSITORY = "ghcr.io/lawyerlabs/linchpin"
# The order is part of the contract. Schema 5 drops the bundled `draft` image:
# Draft is an optional package, not a firm-stack image.
ROLES = ("app", "auth", "share", "init", "backup", "tailscale", "plugins", "canlii")


def revision(tag):
    """vMAJOR.MINOR.PATCH as one number that increases with the version."""
    match = re.fullmatch(r"v(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,2})", tag)
    if not match:
        raise ValueError(f"{tag!r} is not vMAJOR.MINOR.PATCH with numbers from 0 to 999")
    major, minor, patch = map(int, match.groups())
    number = major * 1_000_000 + minor * 1_000 + patch
    if number == 0:
        raise ValueError("v0.0.0 is not a release")
    return number


def manifest(tag, release_type, lines):
    if release_type not in ("security", "feature"):
        raise ValueError(f"{release_type!r} is not security or feature")
    digests = {}
    for line in lines:
        role, digest = line.split()
        if role not in ROLES or role in digests or not re.fullmatch(r"sha256:[0-9a-f]{64}", digest):
            raise ValueError(f"wrong image line: {line!r}")
        digests[role] = digest
    if len(digests) != len(ROLES):
        raise ValueError(f"no digest for {sorted(set(ROLES) - set(digests))}")
    return {
        "schema": 5, "product": "linchpin", "release_id": tag, "revision": revision(tag),
        "release_type": release_type, "state": "published", "channel": "stable", "recovery_guard": True,
        "images": [{"role": role, "reference": f"{REPOSITORY}/{role}@{digests[role]}"} for role in ROLES],
    }


if __name__ == "__main__":
    # No newline at the end: release-signer refuses white space around the manifest.
    sys.stdout.write(json.dumps(manifest(sys.argv[1], sys.argv[2], sys.stdin.read().splitlines()), indent=2))
