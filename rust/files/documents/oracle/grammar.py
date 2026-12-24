"""Asks LibreOffice's parser about formulas the editor accepts. LibreOffice
takes more than Excel does, so one it calls a syntax error is certainly wrong."""

# Invalid character, unpaired or missing bracket, operator or variable, formula
# overflow and "internal syntax error". 504, "parameter list", is left out: it is
# what `MAX("a")` gives when calculated. LibreOffice closes a missing final
# bracket itself, so this can't see one.
SYNTAX = {501, 507, 508, 509, 510, 511, 512, 520}


def errors(document, column, rows):
    """The rows of a column whose formula LibreOffice couldn't read, with why."""
    sheet = document.Sheets.getByIndex(0)
    found = {}
    for row in range(rows):
        code = sheet.getCellByPosition(column, row).getError()
        if code in SYNTAX:
            found[row] = code
    return found


def read(document, case):
    document.calculateAll()
    accepted = errors(document, 2, case["accepted"])
    controls = errors(document, 4, case["controls"])
    return {
        "rejected": [[row + 1, code] for row, code in sorted(accepted.items())],
        "missed": [row + 1 for row in range(case["controls"]) if row not in controls],
    }
