"""Render the canonical Linchpin wheel into crop-safe PWA icons.
Requires google-chrome on PATH and Pillow. Run from this directory: python3 make-icons.py"""
from pathlib import Path
import subprocess
import tempfile

from PIL import Image

assets = Path(__file__).parent
for size in (192, 512):
    mark_size = round(size * 0.8)
    with tempfile.TemporaryDirectory() as tmp:
        raster = Path(tmp) / "wheel.png"
        subprocess.run([
            "google-chrome", "--headless", "--disable-gpu", "--hide-scrollbars",
            "--default-background-color=00000000", f"--screenshot={raster}",
            f"--window-size={mark_size},{mark_size}", (assets / "linchpin-favicon.svg").as_uri(),
        ], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        with Image.open(raster) as rendered:
            mark = rendered.convert("RGBA")
        assert mark.size == (mark_size, mark_size)
    icon = Image.new("RGBA", (size, size), "white")
    icon.alpha_composite(mark, ((size - mark_size) // 2, (size - mark_size) // 2))
    icon.convert("RGB").save(assets / f"icon-{size}.png", optimize=True)
