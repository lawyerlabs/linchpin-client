"""Populate the ignored, hash-verified font cache for the offline design reference."""
import hashlib
import json
from pathlib import Path
import urllib.request


def main():
    root = Path(__file__).resolve().parent
    manifest = json.loads((root / "font-provenance.json").read_text())
    output = root / "fonts"
    output.mkdir(exist_ok=True)
    for asset in manifest["assets"]:
        target = output / asset["file"]
        if target.exists() and hashlib.sha256(target.read_bytes()).hexdigest() == asset["sha256"]:
            print(f"Verified cached {target.name}")
            continue
        with urllib.request.urlopen(asset["source"], timeout=30) as response:
            data = response.read()
        if hashlib.sha256(data).hexdigest() != asset["sha256"]:
            raise ValueError(f"Font hash mismatch: {target.name}")
        temporary = target.with_suffix(".download")
        temporary.write_bytes(data)
        temporary.replace(target)
        print(f"Fetched and verified {target.name}")


if __name__ == "__main__":
    main()
