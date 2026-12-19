#!/usr/bin/env python3
"""Generate synthetic OCR fixtures for the M0 doc-convert spike.

Our own work; no third-party content. Uses only the Python stdlib and PIL
(installed). Fonts are rendered (not embedded) from DejaVu/Liberation under
/usr/share/fonts/truetype. Output goes to fixtures/out/ (gitignored).

Produces:
  scan.png    rendered synthetic legal-style page, ~300 dpi
  scan.pdf    one page embedding scan.png (PIL's PDF writer)
  tiled.pdf   one page, the same text as TWO separate JPEG XObjects
              (top half / bottom half), hand-written PDF with correct xref
  expected.txt ground-truth text of the rendered lines
"""
import io
import os

from PIL import Image, ImageDraw, ImageFont

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "out")
FONT_DIR = "/usr/share/fonts/truetype/dejavu"
FALLBACK_DIR = "/usr/share/fonts/truetype/liberation"

# ~300 dpi on US Letter.
W, H = 2550, 3300
MARGIN = 300

LINES = [
    ("AGREEMENT dated 12 March 2026", "bold"),
    ("", None),
    ("THIS AGREEMENT is made between Sample Holdings Inc.", "body"),
    ("and John Q. Sample, of the City of Toronto.", "body"),
    ("", None),
    ("1. The Client shall pay $4,250.00 on or before", "body"),
    ("   30 April 2026, by cheque payable to the firm.", "body"),
    ("", None),
    ("Signed: ______________________", "body"),
    ("A. Example, Barrister & Solicitor", "body"),
]


def load_font(bold: bool, size: int) -> ImageFont.FreeTypeFont:
    name = "DejaVuSans-Bold.ttf" if bold else "DejaVuSans.ttf"
    for d in (FONT_DIR, FALLBACK_DIR):
        p = os.path.join(d, name)
        if os.path.exists(p):
            return ImageFont.truetype(p, size)
    # Liberation uses -Bold suffix naming.
    alt = "LiberationSans-Bold.ttf" if bold else "LiberationSans-Regular.ttf"
    return ImageFont.truetype(os.path.join(FALLBACK_DIR, alt), size)


def render() -> Image.Image:
    img = Image.new("RGB", (W, H), "white")
    d = ImageDraw.Draw(img)
    body = load_font(False, 52)
    bold = load_font(True, 74)
    y = MARGIN
    for text, kind in LINES:
        if text:
            font = bold if kind == "bold" else body
            d.text((MARGIN, y), text, fill="black", font=font)
        y += 96
    return img


def write_minimal_tiled_pdf(path: str, top: Image.Image, bottom: Image.Image) -> None:
    """Write a one-page PDF with two JPEG (DCTDecode) XObjects."""
    def jpeg(i: Image.Image) -> bytes:
        b = io.BytesIO()
        i.save(b, "JPEG", quality=95)
        return b.getvalue()

    j1, j2 = jpeg(top), jpeg(bottom)
    w1, h1 = top.size
    w2, h2 = bottom.size
    page_w, page_h = w1, h1 + h2

    # Upper image sits at the top of the page (PDF y grows upward).
    content = (
        f"q {w1} 0 0 {h1} 0 {h2} cm /Im1 Do Q\n"
        f"q {w2} 0 0 {h2} 0 0 cm /Im2 Do Q\n"
    ).encode("ascii")

    objs = []
    objs.append(b"<< /Type /Catalog /Pages 2 0 R >>")
    objs.append(b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
    objs.append(
        (
            f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w} {page_h}] "
            f"/Resources << /XObject << /Im1 4 0 R /Im2 5 0 R >> >> "
            f"/Contents 6 0 R >>"
        ).encode("ascii")
    )
    objs.append(
        (
            f"<< /Type /XObject /Subtype /Image /Width {w1} /Height {h1} "
            f"/ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode "
            f"/Length {len(j1)} >>\nstream\n"
        ).encode("ascii")

        + j1
        + b"\nendstream"
    )
    objs.append(
        (
            f"<< /Type /XObject /Subtype /Image /Width {w2} /Height {h2} "
            f"/ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode "
            f"/Length {len(j2)} >>\nstream\n"
        ).encode("ascii")

        + j2
        + b"\nendstream"
    )
    objs.append(b"<< /Length %d >>\nstream\n%s\nendstream" % (len(content), content))

    out = bytearray(b"%PDF-1.4\n")
    offsets = [0]
    for i, body in enumerate(objs, start=1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % i + body + b"\nendobj\n"
    xref_off = len(out)
    n = len(objs) + 1
    out += b"xref\n0 %d\n0000000000 65535 f \n" % n
    for off in offsets[1:]:
        out += b"%010d 00000 n \n" % off
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (n, xref_off)

    with open(path, "wb") as f:
        f.write(bytes(out))


def main() -> None:
    os.makedirs(OUT, exist_ok=True)
    img = render()
    png = os.path.join(OUT, "scan.png")
    img.save(png, "PNG")
    img.save(os.path.join(OUT, "scan.pdf"), "PDF", resolution=300.0)

    mid = H // 2
    top = img.crop((0, 0, W, mid))
    bottom = img.crop((0, mid, W, H))
    write_minimal_tiled_pdf(os.path.join(OUT, "tiled.pdf"), top, bottom)

    with open(os.path.join(OUT, "expected.txt"), "w", encoding="utf-8") as f:
        f.write("\n".join(t for t, _ in LINES) + "\n")

    print("wrote:", ", ".join(sorted(os.listdir(OUT))))


if __name__ == "__main__":
    main()
