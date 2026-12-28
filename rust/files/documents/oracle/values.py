"""Works out in LibreOffice what the evaluator says each formula gives."""

import math

MOST_SHOWN = 40


def same(said, value, text, error):
    """Numbers to one part in 10^12. LibreOffice has errors of its own beside
    Excel's, so only that there is one is compared."""
    if "e" in said:
        return error != 0
    if error:
        return False
    if "s" in said:
        return text == said["s"]
    wanted = float(said["b"]) if "b" in said else said["n"]
    return math.isclose(value, wanted, rel_tol=1e-12, abs_tol=1e-300)


def read(document, case):
    document.calculateAll()
    sheet = document.Sheets.getByName(case["sheet"])
    wrong = []
    for address, formula, said, *instead in case["values"]:
        cell = sheet.getCellRangeByName(address)
        found = cell.getValue(), cell.getString(), cell.getError()
        # A number shown as text would hide which of the two it is.
        kind = cell.FormulaResultType2
        # `com.sun.star.sheet.FormulaResult` has 2 for text.
        is_text = kind == 2

        def fits(result):
            return same(result, *found) and ("e" in result or is_text == ("s" in result))

        # Where the programs differ by a documented rule, LibreOffice must show
        # exactly what its own rule gives, and that is something else.
        wanted = instead[0] if instead else said
        if not fits(wanted) or (instead and fits(said)):
            wrong.append([formula, wanted, found[1] or found[0], found[2]])
    return {
        "compared": len(case["values"]),
        "wrong_count": len(wrong),
        "wrong": wrong[:MOST_SHOWN],
    }
