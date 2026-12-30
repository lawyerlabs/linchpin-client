#!/usr/bin/env python3
"""Make the pilot download: the desktop stack with a ready .env, and no source build."""

import argparse
from pathlib import Path
import re
import zipfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
FILES = [HERE / name for name in ("compose.yaml", "compose.desktop.yaml", "compose.move.yaml", "compose.legalx.yaml", "serve.json", "share-serve.json",
                                  "share-manage.conf", "canlii-proxy.conf", "app-gate.conf", "legalx-proxy.conf", "bootstrap.sh", "desktop-setup.py", "setup.sh")]
FILES += [ROOT / name for name in ("LICENSE-MIT", "LICENSE-APACHE", "NOTICE")]


def environment(image):
    """desktop.env, but with a fixed image that Docker downloads."""
    text = (HERE / "desktop.env").read_text()
    text = text.replace("# Guided setup settings. Copy this file to .env. It holds no secrets.",
                        "# Linchpin settings. This file holds no secrets.")
    text = text.replace(":compose.build.yaml", "")
    return re.sub(r"^LINCHPIN_IMAGE=.*$", f"LINCHPIN_IMAGE={image}\nLINCHPIN_PULL_POLICY=missing", text, flags=re.M)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version")
    parser.add_argument("image", help="image reference; a release uses a digest")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    # A new top folder for each version, so that an unzip never mixes two versions.
    folder = f"linchpin-client-{args.version}"
    with zipfile.ZipFile(args.output, "x", zipfile.ZIP_DEFLATED) as archive:
        for file in FILES:
            archive.write(file, f"{folder}/{file.name}")
        archive.writestr(f"{folder}/.env", environment(args.image))
        # The person who unzips the download owns this folder. Docker would make it for root.
        for name in ("backups", "data"):
            archive.writestr(f"{folder}/{name}/", "")
        # Windows opens this file with a double click, so it is plain text.
        archive.writestr(f"{folder}/START-HERE.txt",
                         (HERE / "pilot-start-here.txt").read_text().replace("@VERSION@", args.version))


if __name__ == "__main__":
    main()
