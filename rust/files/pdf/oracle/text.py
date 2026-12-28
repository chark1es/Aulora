"""Compares the text the library reads with PDFium's, and where each character
stands. `python3 -I text.py CASE` prints one JSON object."""

import ctypes
import json
import os
import pathlib
import sys
import unicodedata

import pypdfium2 as pdfium
import pypdfium2.raw as raw


def characters(page):
    """PDFium's characters with their boxes, those it made up left out."""
    text = page.get_textpage()
    found = []
    for i in range(text.count_chars()):
        code = raw.FPDFText_GetUnicode(text, i)
        if raw.FPDFText_IsGenerated(text, i) == 1 or not code:
            continue
        sides = [ctypes.c_double() for _ in range(4)]
        raw.FPDFText_GetCharBox(text, i, *sides)
        left, right, bottom, top = (side.value for side in sides)
        for c in unicodedata.normalize("NFKC", chr(code)):
            if not c.isspace():
                found.append((c, (left + right) / 2, (bottom + top) / 2))
    return found


def ours(page):
    found = []
    for glyph in page:
        for c in unicodedata.normalize("NFKC", glyph["text"]):
            if not c.isspace():
                found.append((c, glyph["quad"]))
    return found


def holds(quad, x, y, slack=1.5):
    xs, ys = quad[0::2], quad[1::2]
    return (
        min(xs) - slack <= x <= max(xs) + slack
        and min(ys) - slack <= y <= max(ys) + slack
    )


def check(folder):
    case = json.loads((folder / "case.json").read_text())
    document = pdfium.PdfDocument((folder / "before.pdf").read_bytes())
    problems, compared = [], 0
    if len(document) != len(case["pages"]):
        problems.append(f"{len(document)} pages, not {len(case['pages'])}")
    for index, page in enumerate(case["pages"]):
        theirs, mine = characters(document[index]), ours(page)
        said = "".join(c for c, *_ in theirs), "".join(c for c, _ in mine)
        if said[0] != said[1]:
            problems.append(f"page {index}: PDFium reads {said[0][:80]!r}, not {said[1][:80]!r}")
            continue
        for (c, x, y), (_, quad) in zip(theirs, mine):
            compared += 1
            if not holds(quad, x, y):
                problems.append(f"page {index}: {c!r} is at {x:.1f} {y:.1f}, not in {quad}")
                break
    if not compared:
        problems.append("nothing was compared")
    return {"problems": problems}


if __name__ == "__main__":
    print(json.dumps(check(pathlib.Path(sys.argv[1]))))
    sys.stdout.flush()
    # Closing documents in no order is PDFium's to complain of, not ours.
    os._exit(0)
