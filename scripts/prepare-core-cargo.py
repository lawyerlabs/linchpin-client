#!/usr/bin/env python3
"""Remove private Share workspace references from an already reviewed core export."""

import argparse
from pathlib import Path


def replace_once(path, old, new):
    contents = path.read_text()
    if contents.count(old) != 1:
        raise SystemExit(f"Unexpected Share workspace wiring in {path}")
    path.write_text(contents.replace(old, new, 1))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("snapshot", type=Path)
    root = parser.parse_args().snapshot
    if (root / "ee").exists() or (root / ".git").exists():
        parser.error("Use a source snapshot without ee/ or Git history")

    replace_once(root / "Cargo.toml", ', "ee/services/share", "ee/services/share/viewer"', '')
    for package in ("apps/admin", "apps/share", "apps/share-cli", "crates/share-client"):
        replace_once(
            root / package / "Cargo.toml",
            'linchpin-share-server = { path = "../../ee/services/share" }\n',
            "",
        )

    # These checks use the real private server and run in the private workspace.
    replace_once(root / "apps/share/tests/it/main.rs", "mod commands;\n", "")
    for path in (
        "apps/share/tests/it/commands.rs",
        "apps/admin/examples/share_verification_fixture.rs",
        "apps/share-cli/tests/it/main.rs",
        "crates/share-client/tests/it/main.rs",
    ):
        (root / path).unlink()
    for package in ("apps/share-cli", "crates/share-client"):
        replace_once(root / package / "Cargo.toml", '[[test]]\nname = "it"\npath = "tests/it/main.rs"\n', "")


if __name__ == "__main__":
    main()
