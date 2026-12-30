"""Select app checks from changed paths and Cargo's local dependency graph."""

import json
import os
from pathlib import Path
import subprocess


GROUPS = {
    "share": ["linchpin-share-workflow", "linchpin-share-server", "linchpin-share-client", "linchpin-share-cli", "linchpin-share-viewer"],
    "linchpin-web": ["linchpin-web", "linchpin-web-share-module", "linchpin-auth-client", "linchpin-app-sign-module", "linchpin-app-convert-module", "linchpin-pdf-pages", "linchpin-sealed-store"],
    "mcp": ["linchpin-mcp-http-transport", "linchpin-mcp-admission", "linchpin-canlii-plugin", "capture-mcp"],
    "plugins": ["linchpin-plugins-service"],
    "draft": ["linchpin-draft-service"],
    "firm-setup": ["linchpin-firm-setup", "linchpin-app-package", "linchpin-sendmail", "linchpin-theme"],
    "convert-cli": ["linchpin-convert-cli"],
}

EE_CRATES_GROUP = "ee-crates"

# Files outside a crate that only the tests of that crate check.
DATA_DIRECTORIES = {
    "deploy/firm/backup/rehearsal": "apps/firm-setup",
    "linchpin/contracts/draft": "ee/crates/draft-contract",
    "linchpin/contracts/shared/mcp/session-admission": "apps/capture-mcp",
}

BROWSER_PACKAGE_DIRECTORIES = {
    "linchpin-web": ("services/linchpin-web", "services/app"),
    "linchpin-web-share-module": ("services/linchpin-web/share-module", "services/app/share-module"),
}


def package_at(metadata, root, *relative_directories):
    packages = {
        Path(package["manifest_path"]).parent.resolve(): package["name"]
        for package in metadata["packages"]
    }
    for relative_directory in relative_directories:
        package = packages.get((root / relative_directory).resolve())
        if package:
            return package
    raise ValueError("Cargo metadata has no browser package at the expected manifest directory")


def ee_crates(metadata, root):
    root = Path(root)
    names = []
    for package in metadata["packages"]:
        directory = Path(package["manifest_path"]).parent
        try:
            relative = directory.relative_to(root)
        except ValueError:
            try:
                relative = directory.resolve().relative_to(root.resolve())
            except ValueError:
                continue
        if len(relative.parts) >= 3 and relative.parts[:2] == ("ee", "crates"):
            names.append(package["name"])
    return sorted(names)


def resolved_groups(metadata, root):
    groups = {group: list(names) for group, names in GROUPS.items()}
    groups["linchpin-web"][:2] = [
        package_at(metadata, root, *BROWSER_PACKAGE_DIRECTORIES[package])
        for package in ("linchpin-web", "linchpin-web-share-module")
    ]
    groups[EE_CRATES_GROUP] = ee_crates(metadata, root)
    return groups


def select(metadata, root, paths, product="all"):
    if product not in ("all", *GROUPS, EE_CRATES_GROUP):
        raise ValueError("Unknown app selection")
    groups = resolved_groups(metadata, Path(root))

    def all_groups():
        return [group for group, names in groups.items() if group != EE_CRATES_GROUP or names]

    if paths is None or any(
        p in ("Cargo.toml", "Cargo.lock", "rustfmt.toml", "rust-toolchain", "rust-toolchain.toml")
        or p.startswith((".cargo/", ".github/")) for p in paths
    ):
        if product == "all":
            return all_groups()
        if product == EE_CRATES_GROUP:
            return [EE_CRATES_GROUP] if groups[EE_CRATES_GROUP] else []
        return [product]
    root = Path(root)
    packages = {p["name"]: p for p in metadata["packages"]}
    directories = {Path(p["manifest_path"]).parent: name for name, p in packages.items()}
    owners = {str(directory.relative_to(root)): name for directory, name in directories.items()}
    owners.update({data: owners[crate] for data, crate in DATA_DIRECTORIES.items() if crate in owners})
    changed = set()
    for path in paths:
        matches = [(directory, name) for directory, name in owners.items() if path.startswith(directory + "/")]
        if matches:
            changed.add(max(matches, key=lambda item: len(item[0]))[1])
        elif not path.endswith(".md"):
            # Deleted/moved crates may no longer appear in the current graph.
            return all_groups()

    def closure(names):
        found = set()
        todo = list(names)
        while todo:
            name = todo.pop()
            if name in found:
                continue
            found.add(name)
            for dependency in packages[name]["dependencies"]:
                local = directories.get(Path(dependency["path"])) if dependency.get("path") else None
                if local:
                    todo.append(local)
        return found

    return [group for group, names in groups.items() if changed & closure(names)]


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
    resolved = resolved_groups(metadata, root)
    packages = list(dict.fromkeys(package for group in groups for package in resolved[group]))
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        output.write("packages=" + " ".join(packages) + "\n")
        output.write(f"all={'true' if groups == select(metadata, root, None) else 'false'}\n")
        for group in GROUPS:
            output.write(f"{group}={'true' if group in groups else 'false'}\n")
        output.write(f"{EE_CRATES_GROUP}={'true' if EE_CRATES_GROUP in groups else 'false'}\n")
        output.write(f"browser_app={resolved['linchpin-web'][0]}\n")
        output.write(f"browser_share_module={resolved['linchpin-web'][1]}\n")
    if not groups and product == EE_CRATES_GROUP and not resolved[EE_CRATES_GROUP]:
        summary = "Selected app checks: none; no ee crate exists"
    else:
        summary = "Selected app checks: " + (", ".join(groups) if groups else "none; no affected app code")
    print(summary)
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as output:
        output.write(summary + "\n")
