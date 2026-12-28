#!/usr/bin/env python3
"""Has LibreOffice print each case's two files to PDF. It runs inside the
container `pages.sh` starts, and writes only to the folder given for that."""

import json
import os
import pathlib
import sys

import uno

# `python3 -I` leaves the script's own folder off the path.
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import office  # noqa: E402

FILTERS = {
    "docx": "writer_pdf_Export",
    "xlsx": "calc_pdf_Export",
    "pptx": "impress_pdf_Export",
}


def export(desktop, source, target, kind):
    document = office.load(desktop, source)
    try:
        if kind == "xlsx":
            document.calculateAll()
        url = uno.systemPathToFileUrl(str(target))
        document.storeToURL(url, office.properties(FilterName=FILTERS[kind]))
        # Another user reads it next.
        target.chmod(0o644)
    finally:
        document.close(True)


def main(cases, out):
    program = office.Office()
    for path in sorted(pathlib.Path(cases).glob("*/pages.json")):
        case = json.loads(path.read_text())
        folder = pathlib.Path(out) / path.parent.name
        (folder / "pages.json").write_text(path.read_text())
        for name in ("before", "after"):
            source = path.parent / f"{name}.{case['kind']}"
            work = lambda desktop, _: export(
                desktop, source, folder / f"{name}.pdf", case["kind"]
            )
            program.within(work)
        print(f"{path.parent.name}: printed", flush=True)
    program.close()


if __name__ == "__main__":
    main(*sys.argv[1:])
