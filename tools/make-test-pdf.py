"""A PDF whose pages are big numbers, so a screenshot shows which page sits where.

Used by pdf-spread-shots.ps1: `python tools/make-test-pdf.py 12 out.pdf`.
"""
import sys


def page(num, total, w=595, h=842):
    text = f"BT /F1 300 Tf 180 420 Td ({num}) Tj ET"
    label = f"BT /F1 18 Tf 40 40 Td (page {num} of {total}) Tj ET"
    return f"q 0.9 g 0 0 {w} {h} re f Q {text} {label}".encode("latin-1")


def build(count, path):
    objs = []
    objs.append(b"<< /Type /Catalog /Pages 2 0 R >>")
    kids = " ".join(f"{3 + 2 * i} 0 R" for i in range(count))
    objs.append(f"<< /Type /Pages /Count {count} /Kids [{kids}] >>".encode("latin-1"))
    for i in range(count):
        content = page(i + 1, count)
        objs.append(
            (
                f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] "
                f"/Resources << /Font << /F1 << /Type /Font /Subtype /Type1 "
                f"/BaseFont /Helvetica >> >> >> /Contents {4 + 2 * i} 0 R >>"
            ).encode("latin-1")
        )
        objs.append(
            b"<< /Length " + str(len(content)).encode() + b" >>\nstream\n" + content + b"\nendstream"
        )
    out = bytearray(b"%PDF-1.4\n")
    offsets = []
    for n, body in enumerate(objs, start=1):
        offsets.append(len(out))
        out += f"{n} 0 obj\n".encode() + body + b"\nendobj\n"
    xref = len(out)
    out += f"xref\n0 {len(objs) + 1}\n".encode()
    out += b"0000000000 65535 f \n"
    for off in offsets:
        out += f"{off:010d} 00000 n \n".encode()
    out += (
        f"trailer\n<< /Size {len(objs) + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
    ).encode()
    open(path, "wb").write(bytes(out))
    print(path, count, "pages", len(out), "bytes")


if __name__ == "__main__":
    build(int(sys.argv[1]), sys.argv[2])
