"""Select app checks from changed paths and Cargo's local dependency graph."""

import json
import os
from pathlib import Path
import subprocess


GROUPS = {
    "sign": ["linchpin-sign", "linchpin-workspace"],
    "share": ["linchpin-share-workflow", "linchpin-share-server", "linchpin-share-client", "linchpin-share-cli", "linchpin-share", "linchpin-share-viewer"],
    "admin": ["linchpin-admin", "linchpin-workspace"],
    "linchpin-web": ["linchpin-web", "linchpin-web-share-module", "linchpin-auth-client"],
    "graph": ["linchpin-graph"],
}


def select(metadata, root, paths, product="all"):
    if product not in ("all", *GROUPS):
        raise ValueError("Unknown app selection")
    packages = {p["name"]: p for p in metadata["packages"]}
    # linchpin-graph lands with its crate (PR #72); until then it is the
    # only group package that may be absent. Any other missing group
    # package is a real metadata/workspace error and must not be masked.
    missing = {name for names in GROUPS.values() for name in names if name not in packages}
    if missing - {"linchpin-graph"}:
        raise ValueError(f"Group packages missing from workspace metadata: {sorted(missing - {'linchpin-graph'})}")
    available = [group for group, names in GROUPS.items() if all(name in packages for name in names)]
    if paths is None or any(
        p in ("Cargo.toml", "Cargo.lock", "rustfmt.toml", "rust-toolchain", "rust-toolchain.toml")
        or p.startswith((".cargo/", ".github/")) for p in paths
    ):
        return available if product == "all" else ([product] if product in available else [])
    root = Path(root)
    directories = {Path(p["manifest_path"]).parent: name for name, p in packages.items()}
    owners = {str(directory.relative_to(root)): name for directory, name in directories.items()}
    changed = set()
    for path in paths:
        # Preserve the existing Admin docs-only exclusion.
        if path.startswith("apps/admin/") and path.endswith(".md"):
            continue
        matches = [(directory, name) for directory, name in owners.items() if path.startswith(directory + "/")]
        if matches:
            changed.add(max(matches, key=lambda item: len(item[0]))[1])
        elif not path.endswith(".md"):
            # Deleted/moved crates may no longer appear in the current graph.
            return available

    def closure(names):
        found = set()
        todo = list(names)
        while todo:
            name = todo.pop()
            if name in found or name not in packages:
                continue
            found.add(name)
            for dependency in packages[name]["dependencies"]:
                local = directories.get(Path(dependency["path"])) if dependency.get("path") else None
                if local:
                    todo.append(local)
        return found

    return [group for group in available if changed & closure(GROUPS[group])]


def changed_paths(event, event_name):
    if event_name == "workflow_dispatch":
        return None
    if event_name == "pull_request":
        base = event["pull_request"]["base"]["sha"]
    elif event_name == "push":
        base = event["before"]
    else:
        raise ValueError("Unsupported CI event")
    if not base or set(base) == {"0"}:
        return None
    available = subprocess.run(["git", "cat-file", "-e", base + "^{commit}"], capture_output=True)
    if available.returncode:
        # A shallow checkout or force push can omit the prior commit. Check all.
        return None
    result = subprocess.check_output(["git", "diff", "--name-only", "--no-renames", "-z", base, "HEAD", "--"])
    return [os.fsdecode(p) for p in result.split(b"\0") if p]


if __name__ == "__main__":
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
    root = Path.cwd()
    metadata = json.loads(subprocess.check_output(["cargo", "metadata", "--no-deps", "--locked", "--offline", "--format-version", "1"], text=True))
    product = event.get("inputs", {}).get("product", "all") if os.environ["GITHUB_EVENT_NAME"] == "workflow_dispatch" else "all"
    groups = select(metadata, root, changed_paths(event, os.environ["GITHUB_EVENT_NAME"]), product)
    packages = list(dict.fromkeys(package for group in groups for package in GROUPS[group]))
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        output.write("packages=" + " ".join(packages) + "\n")
        for group in GROUPS:
            output.write(f"{group}={'true' if group in groups else 'false'}\n")
    summary = "Selected app checks: " + (", ".join(groups) if groups else "none; no affected app code")
    print(summary)
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as output:
        output.write(summary + "\n")
