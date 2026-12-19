#!/usr/bin/env python3
"""Generate synthetic OCR fixtures for the doc-convert spike.

Our own work; no third-party content. Uses only the Python stdlib and PIL
(installed). Fonts are rendered (not embedded) from DejaVu/Liberation under
/usr/share/fonts/truetype. Output goes to fixtures/out/ (gitignored).

M0 (legal-page fixtures):
  scan.png    rendered synthetic legal-style page, ~300 dpi
  scan.pdf    one page embedding scan.png (PIL's PDF writer)
  tiled.pdf   one page, the same text as TWO separate JPEG XObjects
  expected.txt ground-truth text of the rendered lines

M0b (receipt / invoice fixtures):
  invoice.png         rendered synthetic invoice, ~300 dpi
  invoice-scan.pdf    one page embedding invoice.png (image only, PIL writer)
  invoice-text.pdf    the SAME invoice as a REAL text layer (hand-written PDF,
                      Base14 Helvetica, text placed with Tm/Tj, correct xref)
  receipt.jpg         rendered synthetic narrow receipt (JPEG)
  receipt-scan.pdf    one page embedding receipt.jpg (PIL writer)
  invoice.expected.json / receipt.expected.json
                      ground truth: {kv, amounts, dates, table}
"""
import io
import json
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

# ---------------------------------------------------------------------------
# M0b synthetic content. Invented firm/people/amounts only. Amounts add up.
# ---------------------------------------------------------------------------

INVOICE = {
    "firm": "Lakeshore Legal Services",
    "invoice_no": "INV-2026-0042",
    "date": "14 March 2026",
    "due": "13 April 2026",
    "bill_to": "Example Client Ltd.",
    "columns": ["Description", "Qty", "Unit price", "Amount"],
    "rows": [
        ["Consulting", "2", "150.00", "300.00"],
        ["Document review", "3", "75.00", "225.00"],
        ["Filing", "1", "400.00", "400.00"],
        ["Courier", "5", "12.00", "60.00"],
    ],
    "subtotal": "985.00",
    "hst": "128.05",
    "total": "1113.05",
}

RECEIPT = {
    "store": "Corner Mart",
    "datetime": "14 March 2026  10:42",
    "items": [
        ["Bread", "4.50"],
        ["Milk", "6.00"],
        ["Eggs", "3.50"],
        ["Coffee", "12.00"],
    ],
    "subtotal": "26.00",
    "tax": "3.38",
    "total": "29.38",
    "payment": "VISA",
}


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


# ---------------------------------------------------------------------------
# M0b: invoice and receipt.
# ---------------------------------------------------------------------------

def _pdf_escape(text: str) -> str:
    return text.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")


def write_text_pdf(path: str, layout, page_w: float, page_h: float) -> None:
    """Write a one-page PDF with a REAL text layer (Base14 Helvetica).

    layout: list of (text, x, y_baseline, font_key, size) in PDF points.
    font_key: "bold" -> /F2 Helvetica-Bold, else /F1 Helvetica.
    """
    parts = ["BT"]
    cur = None
    for text, x, y, fk, size in layout:
        font = "/F2" if fk == "bold" else "/F1"
        spec = f"{font} {size:.2f} Tf"
        if spec != cur:
            parts.append(spec)
            cur = spec
        parts.append(f"1 0 0 1 {x:.2f} {y:.2f} Tm ({_pdf_escape(text)}) Tj")
    parts.append("ET")
    content = "\n".join(parts).encode("latin-1")

    res = (
        "<< /Font << "
        "/F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> "
        "/F2 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >> "
        ">> >>"
    )
    objs = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        (
            f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w:.2f} {page_h:.2f}] "
            f"/Resources {res} /Contents 4 0 R >>"
        ).encode("ascii"),
        b"<< /Length %d >>\nstream\n%s\nendstream" % (len(content), content),
    ]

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


# Invoice layout in image pixels (2550x3300, top-left origin). Shared by the
# raster (image) and the text PDF (scaled to points) so both hold the same data.
def invoice_layout():
    lay = []
    lay.append((INVOICE["firm"], 200, 200, "bold", 76))
    lay.append((f"Invoice No: {INVOICE['invoice_no']}", 200, 340, "body", 48))
    lay.append((f"Date: {INVOICE['date']}", 200, 420, "body", 48))
    lay.append((f"Due: {INVOICE['due']}", 200, 500, "body", 48))
    lay.append((f"Bill to: {INVOICE['bill_to']}", 200, 620, "body", 48))
    cols_x = [200, 1300, 1600, 2000]
    y = 780
    for text, x in zip(INVOICE["columns"], cols_x):
        lay.append((text, x, y, "bold", 44))
    y += 100
    for row in INVOICE["rows"]:
        for text, x in zip(row, cols_x):
            lay.append((text, x, y, "body", 44))
        y += 90
    for label, value, bold in (
        ("Subtotal", INVOICE["subtotal"], "body"),
        ("HST 13%", INVOICE["hst"], "body"),
        ("Total", INVOICE["total"], "bold"),
    ):
        lay.append((label, 1600, y, "body", 48))
        lay.append((value, 2000, y, bold, 48))
        y += 90
    return lay


def render_invoice_image() -> Image.Image:
    img = Image.new("RGB", (W, H), "white")
    d = ImageDraw.Draw(img)
    for text, x, y, fk, size in invoice_layout():
        d.text((x, y), text, fill="black", font=load_font(fk == "bold", size))
    return img


def invoice_text_pdf(path: str) -> None:
    # Image pixels -> PDF points: 2550 px = 612 pt (300 dpi).
    scale = 612.0 / W
    lay = []
    for text, x, y, fk, size in invoice_layout():
        baseline = (H - y - size) * scale
        lay.append((text, x * scale, baseline, fk, size * scale))
    write_text_pdf(path, lay, 612.0, 792.0)


def render_receipt_image() -> Image.Image:
    wi, hi = 1200, 1150
    img = Image.new("RGB", (wi, hi), "white")
    d = ImageDraw.Draw(img)
    body = load_font(False, 44)
    small = load_font(False, 40)
    bold = load_font(True, 44)
    left, right = 100, 1100

    def center(text, y, font):
        w = d.textlength(text, font=font)
        d.text(((wi - w) / 2, y), text, fill="black", font=font)

    def pair(name, value, y, font):
        d.text((left, y), name, fill="black", font=font)
        w = d.textlength(value, font=font)
        d.text((right - w, y), value, fill="black", font=font)

    def rule(y):
        d.line([(left, y), (right, y)], fill="black", width=3)

    center(RECEIPT["store"], 100, load_font(True, 60))
    center(RECEIPT["datetime"], 200, small)
    rule(280)
    y = 340
    for name, price in RECEIPT["items"]:
        pair(name, price, y, body)
        y += 80
    rule(y)
    y += 60
    pair("Subtotal", RECEIPT["subtotal"], y, body)
    y += 70
    pair("Tax", RECEIPT["tax"], y, body)
    y += 70
    pair("Total", RECEIPT["total"], y, bold)
    y += 80
    rule(y)
    y += 60
    d.text((left, y), f"Payment: {RECEIPT['payment']}", fill="black", font=body)
    return img


def write_expected() -> None:
    invoice_exp = {
        "kv": {
            "Invoice No": INVOICE["invoice_no"],
            "Date": INVOICE["date"],
            "Due": INVOICE["due"],
            "Bill to": INVOICE["bill_to"],
        },
        "amounts": [r[3] for r in INVOICE["rows"]]
        + [INVOICE["subtotal"], INVOICE["hst"], INVOICE["total"]],
        "dates": [INVOICE["date"], INVOICE["due"]],
        "table": [INVOICE["columns"]] + INVOICE["rows"],
    }
    receipt_exp = {
        "kv": {"Store": RECEIPT["store"], "Payment": RECEIPT["payment"]},
        "amounts": [p for _, p in RECEIPT["items"]]
        + [RECEIPT["subtotal"], RECEIPT["tax"], RECEIPT["total"]],
        "dates": [RECEIPT["datetime"].split("  ")[0]],
        "table": RECEIPT["items"],
    }
    for name, data in (("invoice", invoice_exp), ("receipt", receipt_exp)):
        with open(os.path.join(OUT, f"{name}.expected.json"), "w", encoding="utf-8") as f:
            json.dump(data, f, indent=2)
            f.write("\n")


def main() -> None:
    os.makedirs(OUT, exist_ok=True)

    # M0 legal-page fixtures.
    img = render()
    png = os.path.join(OUT, "scan.png")
    img.save(png, "PNG")
    img.save(os.path.join(OUT, "scan.pdf"), "PDF", resolution=300.0)
    mid = H // 2
    write_minimal_tiled_pdf(
        os.path.join(OUT, "tiled.pdf"),
        img.crop((0, 0, W, mid)),
        img.crop((0, mid, W, H)),
    )
    with open(os.path.join(OUT, "expected.txt"), "w", encoding="utf-8") as f:
        f.write("\n".join(t for t, _ in LINES) + "\n")

    # M0b invoice / receipt fixtures.
    inv = render_invoice_image()
    inv.save(os.path.join(OUT, "invoice.png"), "PNG")
    inv.save(os.path.join(OUT, "invoice-scan.pdf"), "PDF", resolution=300.0)
    invoice_text_pdf(os.path.join(OUT, "invoice-text.pdf"))

    rec = render_receipt_image()
    rec.save(os.path.join(OUT, "receipt.jpg"), "JPEG", quality=92)
    rec.save(os.path.join(OUT, "receipt-scan.pdf"), "PDF", resolution=200.0)

    write_expected()
    print("wrote:", ", ".join(sorted(os.listdir(OUT))))


if __name__ == "__main__":
    main()
