"""How LibreOffice shows what an edit was asked to make: runs of text with
their formatting, paragraphs with their alignment and list label, and tables.
It runs inside the container `run.sh` starts."""


def elements(text):
    found = text.createEnumeration()
    while found.hasMoreElements():
        yield found.nextElement()


def paragraphs(text):
    """Every paragraph, those in tables included."""
    for element in elements(text):
        if element.supportsService("com.sun.star.text.TextTable"):
            for name in element.CellNames:
                yield from paragraphs(element.getCellByName(name))
        else:
            yield element


def portions(paragraph):
    return [p for p in elements(paragraph) if p.String]


def described(portion):
    return {
        "bold": portion.CharWeight > 100,
        "italic": portion.CharPosture.value == "ITALIC",
        "underline": portion.CharUnderline != 0,
        "size": round(portion.CharHeight, 1),
        "color": portion.CharColor & 0xFFFFFF,
        "font": portion.CharFontName,
    }


def written(found, wanted):
    """Whether a run of this text looks as asked. LibreOffice may join runs that
    look alike, so the text need only be part of one."""
    holds = [described(p) for p in found if wanted["text"].strip() in p.String]
    if not holds:
        return f"{wanted['text']!r} isn't one run"
    keys = [k for k in wanted if k != "text"]
    for look in holds:
        if all(look[k] == wanted[k] for k in keys):
            return None
    return f"{wanted['text']!r} looks {holds[0]}, not {wanted}"


def stands(found, wanted):
    match = [p for p in found if p.String == wanted["paragraph"]]
    if not match:
        return f"no paragraph {wanted['paragraph']!r}"
    paragraph = match[0]
    looks = {"align": paragraph.ParaAdjust.value, "label": paragraph.ListLabelString}
    for key in wanted.keys() - {"paragraph"}:
        if looks[key] != wanted[key]:
            return f"{wanted['paragraph']!r} has {key} {looks[key]!r}, not {wanted[key]!r}"
    return None


def tabled(document, wanted):
    tables = [
        e for e in elements(document.Text)
        if e.supportsService("com.sun.star.text.TextTable")
    ]
    table = tables[wanted["table"]]
    size = table.Rows.Count, table.Columns.Count
    if size != (wanted["rows"], wanted["columns"]):
        return f"a table of {size}, not {wanted}"
    return None


def problems(document, kind, asked):
    found = list(paragraphs(document.Text))
    runs = [p for paragraph in found for p in portions(paragraph)]
    said = []
    for wanted in asked:
        if "table" in wanted:
            said.append(tabled(document, wanted))
        elif "paragraph" in wanted:
            said.append(stands(found, wanted))
        else:
            said.append(written(runs, wanted))
    return [s for s in said if s]
