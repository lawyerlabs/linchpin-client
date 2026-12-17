"""Draws the Linchpin PWA icons. Our own work: a white "L" on #1a1a1a, drawn
with Pillow rectangles. Run from this directory: python3 make-icons.py"""
from PIL import Image, ImageDraw

for size in (192, 512):
    img = Image.new("RGB", (size, size), (26, 26, 26))
    d = ImageDraw.Draw(img)
    m, w = size // 5, max(2, size // 20)
    d.rectangle([m, m, m + w, size - m], fill="white")
    d.rectangle([m, size - m - w, size - m, size - m], fill="white")
    img.save(f"icon-{size}.png", optimize=True)
