"""Extra synthetic fixtures for the ADR 0020 v1 acceptance run.

Adds inputs that the library's fixture scripts do not generate:
- invoice.jpg: the invoice PNG re-encoded as JPEG.
- blank.pdf: a scanned page (one large image) that holds no text.
- mixed.pdf: page 1 has a native text layer; page 2 is a scanned image.
- blank-plus-scan.pdf: page 1 is a blank scan; page 2 is the invoice scan.
- truncated.pdf / truncated.docx: the first half of valid files.

Run after make_ocr_fixtures.py. Requires Pillow.
"""

import io
import os

import PIL.Image

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "out")


def jpeg(img):
    b = io.BytesIO()
    img.convert("RGB").save(b, "JPEG", quality=90)
    return b.getvalue()


def write_pdf(path, pages):
    """pages: list of ("text", [lines]) or ("image", jpeg_bytes, w, h)."""
    objs = [None, None]  # 1 catalog, 2 pages; filled in below
    kids = []
    font_id = None
    for page in pages:
        if page[0] == "text":
            if font_id is None:
                objs.append(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
                font_id = len(objs)
            ops = ["BT /F1 14 Tf 72 720 Td 18 TL"]
            for line in page[1]:
                ops.append("(%s) Tj T*" % line.replace("(", "").replace(")", ""))
            ops.append("ET")
            stream = "\n".join(ops).encode("ascii")
            objs.append(b"<< /Length %d >>\nstream\n%s\nendstream" % (len(stream), stream))
            content_id = len(objs)
            res = b"<< /Font << /F1 %d 0 R >> >>" % font_id
        else:
            _, data, w, h = page
            objs.append(
                b"<< /Type /XObject /Subtype /Image /Width %d /Height %d "
                b"/ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode "
                b"/Length %d >>\nstream\n" % (w, h, len(data))
                + data
                + b"\nendstream"
            )
            img_id = len(objs)
            stream = b"q 612 0 0 792 0 0 cm /Im1 Do Q"
            objs.append(b"<< /Length %d >>\nstream\n%s\nendstream" % (len(stream), stream))
            content_id = len(objs)
            res = b"<< /XObject << /Im1 %d 0 R >> >>" % img_id
        objs.append(
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
            b"/Resources " + res + b" /Contents %d 0 R >>" % content_id
        )
        kids.append(len(objs))
    objs[0] = b"<< /Type /Catalog /Pages 2 0 R >>"
    objs[1] = b"<< /Type /Pages /Kids [%s] /Count %d >>" % (
        b" ".join(b"%d 0 R" % k for k in kids),
        len(kids),
    )

    out = bytearray(b"%PDF-1.4\n")
    offsets = []
    for i, body in enumerate(objs, start=1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % i + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
    for off in offsets:
        out += b"%010d 00000 n \n" % off
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, xref)
    with open(path, "wb") as f:
        f.write(bytes(out))


def main():
    inv = PIL.Image.open(os.path.join(OUT, "invoice.png"))
    with open(os.path.join(OUT, "invoice.jpg"), "wb") as f:
        f.write(jpeg(inv))

    blank = PIL.Image.new("RGB", (1240, 1754), "white")
    write_pdf(os.path.join(OUT, "blank.pdf"), [("image", jpeg(blank), 1240, 1754)])

    scan = PIL.Image.open(os.path.join(OUT, "invoice.png"))
    write_pdf(
        os.path.join(OUT, "mixed.pdf"),
        [
            ("text", ["Native Page Marker", "This page has a real text layer."]),
            ("image", jpeg(scan), scan.width, scan.height),
        ],
    )

    write_pdf(
        os.path.join(OUT, "blank-plus-scan.pdf"),
        [("image", jpeg(blank), 1240, 1754), ("image", jpeg(scan), scan.width, scan.height)],
    )

    for src, dst in (("../text.pdf", "truncated.pdf"), ("../doc.docx", "truncated.docx")):
        with open(os.path.join(OUT, src), "rb") as f:
            data = f.read()
        with open(os.path.join(OUT, dst), "wb") as f:
            f.write(data[: len(data) // 2])

    print("wrote: invoice.jpg, blank.pdf, mixed.pdf, blank-plus-scan.pdf, truncated.pdf, truncated.docx")


if __name__ == "__main__":
    main()
