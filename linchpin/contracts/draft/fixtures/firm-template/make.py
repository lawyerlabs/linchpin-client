"""Writes the synthetic firm-template/v1 fixture package. All content is our own and invented.

Run it from any folder: `python3 make.py`. It makes a new test key each time, signs the package
and writes the public key to `test-key.json`. The private key is not kept.
"""

import base64
import hashlib
import json
import pathlib
import zipfile

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

HERE = pathlib.Path(__file__).resolve().parent
W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
NS = f'xmlns:w="{W}" xmlns:r="{R}"'
CT = "application/vnd.openxmlformats-officedocument.wordprocessingml"


def run(text, bold=False):
    props = "<w:rPr><w:b/></w:rPr>" if bold else ""
    return f'<w:r>{props}<w:t xml:space="preserve">{text}</w:t></w:r>'


def field(key, placeholder, bold=False):
    return (
        f'<w:sdt><w:sdtPr><w:tag w:val="field:{key}"/><w:lock w:val="contentLocked"/></w:sdtPr>'
        f"<w:sdtContent>{run(placeholder, bold)}</w:sdtContent></w:sdt>"
    )


def para(*parts):
    return "<w:p>" + "".join(parts) + "</w:p>"


def cell(*paras):
    return '<w:tc><w:tcPr><w:tcW w:w="4500" w:type="dxa"/></w:tcPr>' + "".join(paras) + "</w:tc>"


def row(*cells):
    return "<w:tr>" + "".join(cells) + "</w:tr>"


body = "".join(
    [
        para(run("Synthetic Retainer Agreement", bold=True)),
        # A bookmark around a field, as a firm file has it.
        para(
            run("This agreement is between "),
            '<w:bookmarkStart w:id="1" w:name="ClientName"/>',
            field("client_name", "[Client Name]", bold=True),
            '<w:bookmarkEnd w:id="1"/>',
            run(" and the firm."),
        ),
        "<w:tbl><w:tblPr><w:tblW w:w=\"9000\" w:type=\"dxa\"/></w:tblPr>"
        "<w:tblGrid><w:gridCol w:w=\"4500\"/><w:gridCol w:w=\"4500\"/></w:tblGrid>",
        row(cell(para(run("Address", bold=True))), cell(para(field("client_address", "[Address]")))),
        row(cell(para(run("Deposit", bold=True))), cell(para(field("deposit", "[Deposit]")))),
        "</w:tbl>",
        para(run("The fee is "), field("fee_kind", "[an hourly fee]"), run(".")),
        # The repeat of the name is a second control, not a REF field.
        para(run("Signed for "), field("client_name", "Client Name"), run(".")),
        '<w:p><w:r><w:br w:type="page"/></w:r></w:p>',
        '<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:bookmarkStart w:id="2" w:name="_Ref_terms"/>'
        + run("Terms", bold=True)
        + '<w:bookmarkEnd w:id="2"/></w:p>',
        para(
            run("See "),
            '<w:r><w:fldChar w:fldCharType="begin"/></w:r>'
            '<w:r><w:instrText xml:space="preserve"> REF _Ref_terms \\h </w:instrText></w:r>'
            '<w:r><w:fldChar w:fldCharType="separate"/></w:r>',
            run("Terms"),
            '<w:r><w:fldChar w:fldCharType="end"/></w:r>',
            run(". Read more at "),
            '<w:hyperlink r:id="rLink">' + run("the synthetic site") + "</w:hyperlink>",
            run("."),
        ),
        para(run("Date: "), field("signing_date", "${date}")),
        para(run("Lawyer: "), field("lawyer_name", "[Lawyer Name]")),
        '<w:sectPr><w:headerReference w:type="default" r:id="rHeader"/>'
        '<w:footerReference w:type="default" r:id="rFooter"/>'
        '<w:pgSz w:w="12240" w:h="15840"/>'
        '<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>'
        "</w:sectPr>",
    ]
)


def rel(rid, kind, target, external=False):
    mode = ' TargetMode="External"' if external else ""
    return f'<Relationship Id="{rid}" Type="{R}/{kind}" Target="{target}"{mode}/>'


def rels(*items):
    return '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' + "".join(items) + "</Relationships>"


def override(name, kind):
    return f'<Override PartName="/word/{name}.xml" ContentType="{CT}.{kind}+xml"/>'


parts = {
    "[Content_Types].xml": '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
    '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
    '<Default Extension="xml" ContentType="application/xml"/>'
    + override("document", "document.main")
    + override("header1", "header")
    + override("footer1", "footer")
    + "</Types>",
    "_rels/.rels": rels(rel("rId1", "officeDocument", "word/document.xml")),
    "word/_rels/document.xml.rels": rels(
        rel("rHeader", "header", "header1.xml"),
        rel("rFooter", "footer", "footer1.xml"),
        rel("rLink", "hyperlink", "https://example.com/terms", external=True),
    ),
    "word/document.xml": f"<w:document {NS}><w:body>{body}</w:body></w:document>",
    "word/header1.xml": f"<w:hdr {NS}>" + para(run("Synthetic firm. Client: "), field("client_name", "[Client Name]")) + "</w:hdr>",
    "word/footer1.xml": f"<w:ftr {NS}>"
    + para(run("Matter "), field("matter_number", "[Matter]"), run(" Page "), f'<w:fldSimple w:instr=" PAGE ">{run("1")}</w:fldSimple>')
    + "</w:ftr>",
}

docx = HERE / "template.docx"
with zipfile.ZipFile(docx, "w") as z:
    for name, text in parts.items():
        info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
        info.compress_type = zipfile.ZIP_DEFLATED
        head = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        z.writestr(info, head + text)


def one(key, label, kind, **more):
    return {"key": key, "label": label, "type": kind, "required": True, **more}


data = docx.read_bytes()
manifest = {
    "schema": "firm-template/v1",
    "name": "Retainer agreement (synthetic)",
    "document": {"sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data)},
    "groups": [
        {
            "label": "Client",
            "fields": [
                one("client_name", "Client name", "text", max_chars=100),
                one("client_address", "Client address", "lines", max_chars=300, max_lines=4),
            ],
        },
        {
            "label": "Fee",
            "fields": [
                one("deposit", "Deposit", "money"),
                one(
                    "fee_kind",
                    "Fee type",
                    "choice",
                    options=[
                        {"id": "hourly", "label": "Hourly", "text": "an hourly fee"},
                        {"id": "flat", "label": "Flat", "text": "a flat fee"},
                    ],
                ),
            ],
        },
        {
            "label": "Matter",
            "fields": [
                one("matter_number", "Matter number", "text", max_chars=40),
                one("lawyer_name", "Lawyer name", "text", max_chars=100),
                one("signing_date", "Signing date", "date"),
            ],
        },
    ],
}
manifest_bytes = (json.dumps(manifest, indent=2) + "\n").encode()
(HERE / "template.json").write_bytes(manifest_bytes)


def b64(raw):
    return base64.urlsafe_b64encode(raw).rstrip(b"=").decode()


key = Ed25519PrivateKey.generate()
signature = key.sign(b"linchpin-firm-template/v1\n" + manifest_bytes)
(HERE / "signature.json").write_text(json.dumps({"key_id": "test-fixture", "signature": b64(signature)}, indent=2) + "\n")
public = key.public_key().public_bytes(Encoding.Raw, PublicFormat.Raw)
(HERE / "test-key.json").write_text(json.dumps({"key_id": "test-fixture", "public_key": b64(public)}, indent=2) + "\n")

# Values to fill the package with, and the text that each field must then show.
(HERE / "values.json").write_text(
    json.dumps(
        {
            "values": {
                "client_name": "Rowan Ellery & <Sons>",
                "client_address": "12 Invented Road\nNowhere",
                "deposit": "1500.00",
                "fee_kind": "flat",
                "matter_number": "SYN-0042",
                "signing_date": "2027-01-05",
            },
            "text": {
                "client_name": "Rowan Ellery & <Sons>",
                "client_address": "12 Invented Road\nNowhere",
                "deposit": "$1,500.00",
                "fee_kind": "a flat fee",
                "matter_number": "SYN-0042",
                "signing_date": "January 5, 2027",
                "lawyer_name": "____________________",
            },
            "missing": ["lawyer_name"],
        },
        indent=2,
    )
    + "\n"
)
