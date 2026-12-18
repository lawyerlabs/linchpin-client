"""Maintain only this repository's Cargo targets on one Linux runner."""

import os
from pathlib import Path
import shutil
import subprocess


def prepare(tool_cache, repository_id, rebuild=False):
    if not repository_id.isdecimal():
        raise ValueError("Expected a numeric repository ID")
    root = Path(tool_cache)
    if not root.is_absolute() or "\n" in str(root) or root.resolve() != root:
        raise ValueError("Expected an absolute runner tool-cache path")
    base = root / "linchpin-apps" / repository_id
    target = base / "native"
    # A runner executes one job at a time; never share this path across runners.
    paths = [root, root / "linchpin-apps", base]
    paths += [base / name for name in ("native", "sign", "share", "admin")]
    if any(path.is_symlink() for path in paths):
        raise ValueError("Refusing a symlinked cache directory")
    base.mkdir(parents=True, exist_ok=True)
    previous = base / "sign"
    if previous.exists() and not target.exists():
        previous.rename(target)
    for name in ("sign", "share", "admin"):
        legacy = base / name
        if legacy.exists():
            shutil.rmtree(legacy)
    target.mkdir(exist_ok=True)
    size_kib = int(subprocess.check_output(["du", "-sk", str(target)], text=True).split()[0])
    if rebuild or size_kib > 8 * 1024**2 or shutil.disk_usage(base).free < 8 * 1024**3:
        print("Rebuilding Cargo cache: explicit request, size budget or low guest disk space")
        shutil.rmtree(target)
        target.mkdir()
    if shutil.disk_usage(base).free < 8 * 1024**3:
        raise RuntimeError("Less than 8 GiB free on runner filesystem after cache cleanup")
    return target


if __name__ == "__main__":
    target = prepare(os.environ["RUNNER_CACHE_ROOT"], os.environ["GITHUB_REPOSITORY_ID"], os.environ.get("REBUILD_CARGO_CACHE") == "true")
    with open(os.environ["GITHUB_ENV"], "a", encoding="utf-8") as env:
        env.write(f"CARGO_TARGET_DIR={target}\n")
    print(f"Using runner-local Cargo cache: {target}")
