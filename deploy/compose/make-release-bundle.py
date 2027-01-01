#!/usr/bin/env python3
"""Package a signed Linux x86-64 release for an install without Git or a build."""

import argparse
from io import BytesIO
import json
from pathlib import Path
import re
import subprocess
import tarfile

ROOT = Path(__file__).resolve().parents[2]
SETUP_FILES = (
    "compose.yaml", "compose.desktop.yaml", "serve.json", "share-serve.json",
    "share-manage.conf", "canlii-proxy.conf", "app-gate.conf", "bootstrap.sh",
    "desktop-setup.py", "setup.sh",
)
WORKFLOW = "lawyerlabs/linchpin-client/.github/workflows/release-images.yml"


def source(commit, path):
    return subprocess.check_output(["git", "show", f"{commit}:{path}"], cwd=ROOT)


def add(archive, name, data, mode=0o644):
    entry = tarfile.TarInfo(name)
    entry.size = len(data)
    entry.mode = mode
    archive.addfile(entry, BytesIO(data))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tool", type=Path, help="built linchpin-stack")
    parser.add_argument("manifest", type=Path, help="unsigned release manifest from the same build")
    parser.add_argument("envelope", type=Path, help="release-signer output for this manifest")
    parser.add_argument("output", type=Path)
    parser.add_argument("--rehearsal", action="store_true", help="local synthetic build without GitHub attestation")
    args = parser.parse_args()

    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    manifest = args.manifest.read_bytes()
    envelope = args.envelope.read_bytes()
    release = json.loads(manifest)
    signed = json.loads(envelope)
    if signed.get("manifest") != release or b'\n  "manifest": ' + manifest + b',\n  "signature": ' not in envelope:
        parser.error("the envelope must embed the exact attested manifest from release-signer")
    version = release.get("release_id", "")
    if release.get("schema") != 5 or not re.fullmatch(r"v[0-9]{1,3}\.[0-9]{1,3}\.[0-9]{1,3}", version):
        parser.error("expected a versioned schema 5 release")
    if release.get("recovery_guard") is not True:
        parser.error("the release manifest must require the recovery guard")
    if not args.rehearsal:
        for artifact in (args.tool, args.manifest):
            subprocess.run([
                "gh", "attestation", "verify", str(artifact), "--repo", "lawyerlabs/linchpin-client",
                "--signer-workflow", WORKFLOW, "--source-digest", commit,
            ], check=True)
    subprocess.run([args.tool.resolve(), "show", args.envelope.resolve()], check=True)

    label = "-rehearsal" if args.rehearsal else ""
    folder = f"linchpin-{version}-linux-x86_64{label}"
    settings = source(commit, "deploy/compose/desktop.env").replace(b":compose.build.yaml", b"")
    with tarfile.open(args.output, "x:gz") as archive:
        # Restore excludes these working directories, but signed install needs
        # their bind mounts to exist and the stack owner must be able to use them.
        for name in ("backups", "data", "data/app-packages", "data/app-downloads", "data/app-status"):
            directory = tarfile.TarInfo(f"{folder}/{name}")
            directory.type = tarfile.DIRTYPE
            directory.mode = 0o700
            archive.addfile(directory)
        for name in SETUP_FILES:
            add(archive, f"{folder}/{name}", source(commit, f"deploy/compose/{name}"))
        for name in ("LICENSE-MIT", "LICENSE-APACHE", "NOTICE"):
            add(archive, f"{folder}/{name}", source(commit, name))
        add(archive, f"{folder}/EE-LICENSE", source(commit, "ee/LICENSE"))
        add(archive, f"{folder}/.env", settings)
        add(archive, f"{folder}/linchpin-stack", args.tool.read_bytes(), 0o755)
        add(archive, f"{folder}/release.json", envelope)
        add(archive, f"{folder}/BUILD.txt", f"Source: {commit}\nRehearsal only: {args.rehearsal}\n".encode())
        add(archive, f"{folder}/INSTALL.md", source(commit, "deploy/compose/LINUX-BUNDLE.md"))


if __name__ == "__main__":
    main()
