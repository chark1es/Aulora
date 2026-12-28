"""How LibreOffice shows what an edit was asked to make: runs of text with
their formatting, paragraphs with their alignment and list label, and tables.
It runs inside the container `run.sh` starts."""


# Writer gives a paragraph's `com.sun.star.style.ParagraphAdjust` as a number.
# One that says nothing of its alignment has START.
ADJUST = ("LEFT", "RIGHT", "BLOCK", "CENTER", "STRETCH", "START", "END")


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


def aligned(paragraph):
    number = paragraph.ParaAdjust
    return ADJUST[number] if 0 <= number < len(ADJUST) else number


def bullet(paragraph):
    """The mark before a paragraph of a bulleted list."""
    if paragraph.NumberingRules is None:
        return None
    level = paragraph.NumberingRules.getByIndex(paragraph.NumberingLevel)
    # `com.sun.star.style.NumberingType` has 6 for a mark instead of a number.
    level = {setting.Name: setting.Value for setting in level}
    return level.get("BulletChar") if level.get("NumberingType") == 6 else None


def stands(found, wanted):
    match = [p for p in found if p.String == wanted["paragraph"]]
    if not match:
        return f"no paragraph {wanted['paragraph']!r}"
    paragraph = match[0]
    # Only what is asked is read, so that nothing else can fail the case.
    read = {"align": aligned, "bullet": bullet, "label": lambda p: p.ListLabelString}
    for key in wanted.keys() - {"paragraph"}:
        look = read[key](paragraph)
        if look != wanted[key]:
            return f"{wanted['paragraph']!r} has {key} {look!r}, not {wanted[key]!r}"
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


def shapes(holder):
    for index in range(holder.Count):
        shape = holder.getByIndex(index)
        yield shape
        if shape.supportsService("com.sun.star.drawing.GroupShape"):
            yield from shapes(shape)


def worded(page):
    """The runs of every shape's text on a page."""
    for shape in shapes(page):
        if hasattr(shape, "createEnumeration") and hasattr(shape, "String"):
            for paragraph in elements(shape):
                yield from portions(paragraph)


def close(found, wanted, within=3):
    return all(abs(a - b) <= within for a, b in zip(found, wanted))


def shown(page, wanted):
    """A shape by name: where it is and its colours, in hundredths of a
    millimetre."""
    match = [s for s in shapes(page) if s.Name == wanted["shape"]]
    if not match:
        return f"no shape {wanted['shape']!r}"
    shape = match[0]
    if "box" in wanted:
        box = [shape.Position.X, shape.Position.Y, shape.Size.Width, shape.Size.Height]
        if not close(box, wanted["box"]):
            return f"{wanted['shape']!r} is at {box}, not {wanted['box']}"
    if "fill" in wanted and shape.FillColor != wanted["fill"]:
        return f"{wanted['shape']!r} is filled {shape.FillColor:06x}"
    if "line" in wanted:
        line = [shape.LineColor, shape.LineWidth]
        if line[0] != wanted["line"][0] or abs(line[1] - wanted["line"][1]) > 3:
            return f"{wanted['shape']!r} has the line {line}"
    return None


def titled(pages, wanted):
    """Which of the known titles each slide has, in the order of the slides."""
    known = [title for title in wanted if title]
    found = []
    for index in range(pages.Count):
        said = "".join(p.String for p in worded(pages.getByIndex(index)))
        found.append(next((title for title in known if title in said), None))
    return None if found == wanted else f"the slides are {found}, not {wanted}"


def slides(document, asked):
    pages = document.DrawPages
    for wanted in asked:
        if "titles" in wanted:
            yield titled(pages, wanted["titles"])
            continue
        if "slides" in wanted:
            if pages.Count != wanted["slides"]:
                yield f"{pages.Count} slides, not {wanted['slides']}"
            continue
        page = pages.getByIndex(wanted["slide"])
        if "shape" in wanted:
            yield shown(page, wanted)
        elif "notes" in wanted:
            said = " ".join(p.String for p in worded(page.NotesPage))
            yield None if wanted["notes"] in said else f"the notes say {said!r}"
        else:
            rest = {k: v for k, v in wanted.items() if k != "slide"}
            yield written(list(worded(page)), rest)


def celled(document, wanted):
    cell = document.Sheets.getByName(wanted["sheet"]).getCellRangeByName(wanted["cell"])
    looks = {
        "value": cell.getValue(),
        "shown": cell.getString(),
        "bold": cell.CharWeight > 100,
        "fill": cell.CellBackColor,
        "align": cell.HoriJustify.value,
    }
    for key in wanted.keys() - {"sheet", "cell"}:
        if looks[key] != wanted[key]:
            return f"{wanted['sheet']}!{wanted['cell']} has {key} {looks[key]!r}, not {wanted[key]!r}"
    return None


def cells(document, asked):
    for wanted in asked:
        if "sheets" in wanted:
            names = list(document.Sheets.ElementNames)
            yield None if names == wanted["sheets"] else f"the sheets are {names}"
        else:
            yield celled(document, wanted)


def problems(document, kind, asked):
    if kind == "xlsx":
        return [said for said in cells(document, asked) if said]
    if kind == "pptx":
        return [said for said in slides(document, asked) if said]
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
