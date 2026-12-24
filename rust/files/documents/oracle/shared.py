"""Compares each shared formula as LibreOffice reads it with the same cell
written out as the editor states it. LibreOffice renders both alike, so a
difference in notation can't hide or invent one."""


def formulas(document, cells):
    sheet = document.Sheets.getByIndex(0)
    return {c: sheet.getCellRangeByName(c).getFormula() for c in cells}


def read(load, desktop, directory, case):
    found = []
    for name in (case["file"], case["plain"]):
        document = load(desktop, directory / name)
        try:
            found.append(formulas(document, case["cells"]))
        finally:
            document.close(True)
    shared, plain = found
    differing = [c for c in case["cells"] if shared[c] != plain[c]]
    wrong = [c for c in differing if c not in case["controls"]]
    return {
        "compared": len(case["cells"]),
        "wrong_count": len(wrong),
        "wrong": [[c, shared[c], plain[c]] for c in wrong[:8]],
        "missed": [c for c in case["controls"] if c not in differing],
    }
