"""Point Cargo at a workspace-local target dir restored by actions/cache.

Hosted runners are ephemeral, so the target directory lives inside the
workspace (``.cargo-target``) and is restored/saved by actions/cache in the
prepare-apps composite. This script only validates the path, creates it, and
optionally discards it on explicit rebuild. No disk-space floor: hosted
runners vary and actions/cache handles eviction.
"""

import os
from pathlib import Path
import shutil


def prepare(workspace, repository_id, rebuild=False):
    if not repository_id.isdecimal():
        raise ValueError("Expected a numeric repository ID")
    root = Path(workspace)
    if not root.is_absolute() or "\n" in str(root) or root.resolve() != root:
        raise ValueError("Expected an absolute, resolved workspace path")
    target = root / ".cargo-target"
    if target.is_symlink():
        raise ValueError("Refusing a symlinked Cargo target directory")
    target.mkdir(exist_ok=True)
    if rebuild:
        shutil.rmtree(target)
        target.mkdir()
    return target


if __name__ == "__main__":
    target = prepare(os.environ["GITHUB_WORKSPACE"], os.environ["GITHUB_REPOSITORY_ID"], os.environ.get("REBUILD_CARGO_CACHE") == "true")
    with open(os.environ["GITHUB_ENV"], "a", encoding="utf-8") as env:
        env.write(f"CARGO_TARGET_DIR={target}\n")
    print(f"Using workspace-local Cargo cache: {target}")
