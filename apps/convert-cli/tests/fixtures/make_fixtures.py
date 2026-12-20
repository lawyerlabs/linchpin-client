#!/usr/bin/env python3
"""Generate the synthetic convert-cli fixture. Our own work; stdlib only.

text.pdf - two pages of Base14 Helvetica text: a 24pt heading and 12pt
           body lines on page 1, one body line on page 2. Known phrases
           are checked in source order by the tests.

Regenerate with:  python3 make_fixtures.py
"""
import os
import struct
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))

PAGES = [
    [(24, "Sample Agreement"),
     (12, "This agreement is between Sample Holdings Inc"),
     (12, "and John Q. Sample of Toronto."),
     (12, "The client shall pay $4,250.00.")],
    [(12, "Second page body text follows here.")],
]


def text_ops(lines):
    """One (size, text) line per PDF text object."""
    out = []
    y = 720
    for size, text in lines:
        safe = text.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")
        out.append(f"BT /F1 {size} Tf 72 {y} Td ({safe}) Tj ET")
        y -= size + 8
    return "\n".join(out).encode()


def write_pdf(path, pages):
    """pages: one content-stream byte string per page."""
    font_num = 3 + 2 * len(pages)
    objs = {1: b"<< /Type /Catalog /Pages 2 0 R >>"}
    for i, content in enumerate(pages):
        page_num = 3 + 2 * i
        objs[page_num] = (
            f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
            f"/Resources << /Font << /F1 {font_num} 0 R >> >> "
            f"/Contents {page_num + 1} 0 R >>"
        ).encode()
        objs[page_num + 1] = (
            b"<< /Length %d >>\nstream\n" % len(content) + content + b"\nendstream"
        )
    objs[font_num] = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"
    kids = " ".join(f"{3 + 2 * i} 0 R" for i in range(len(pages)))
    objs[2] = f"<< /Type /Pages /Kids [{kids}] /Count {len(pages)} >>".encode()

    data = bytearray(b"%PDF-1.4\n")
    offsets = {}
    for num in sorted(objs):
        offsets[num] = len(data)
        data += f"{num} 0 obj\n".encode() + objs[num] + b"\nendobj\n"
    xref = len(data)
    top = max(objs) + 1
    data += f"xref\n0 {top}\n".encode() + b"0000000000 65535 f \n"
    for num in range(1, top):
        data += f"{offsets[num]:010d} 00000 n \n".encode()
    data += (f"trailer\n<< /Size {top} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").encode()
    with open(path, "wb") as f:
        f.write(data)


def write_png(path, width, height):
    """A flat grey PNG: enough for the image-input paths, no text layer."""
    raw = b"".join(b"\x00" + b"\x80" * width for _ in range(height))
    def chunk(tag, body):
        return (struct.pack(">I", len(body)) + tag + body
                + struct.pack(">I", zlib.crc32(tag + body) & 0xFFFFFFFF))
    png = (b"\x89PNG\r\n\x1a\n"
           + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 0, 0, 0, 0))
           + chunk(b"IDAT", zlib.compress(raw))
           + chunk(b"IEND", b""))
    with open(path, "wb") as f:
        f.write(png)


write_pdf(os.path.join(HERE, "text.pdf"), [text_ops(lines) for lines in PAGES])
write_png(os.path.join(HERE, "scan.png"), 64, 64)
