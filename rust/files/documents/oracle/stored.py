"""The results a workbook stores for its formulas, read from the sheets' XML
with the standard library only. An office program can't be asked: it
recalculates some of them on load, whatever it is told."""

import bisect
import posixpath
import re
import xml.etree.ElementTree as ET
import zipfile


def local(tag):
    return tag.rsplit("}", 1)[-1]


def parse(data):
    if b"\0" in data or b"<!DOCTYPE" in data or b"<!ENTITY" in data:
        raise ValueError("a part isn't UTF-8 or declares a DTD")
    return ET.fromstring(data)


def address(ref):
    letters = ref.replace("$", "").rstrip("0123456789")
    column = 0
    for letter in letters.upper():
        column = column * 26 + ord(letter) - 64
    return int(ref.replace("$", "")[len(letters) :]), column


def name_of(row, column):
    letters = ""
    while column:
        column, digit = divmod(column - 1, 26)
        letters = chr(65 + digit) + letters
    return f"{letters}{row}"


def unescape(text):
    """`_xHHHH_` stands for a character."""
    return re.sub(r"_x([0-9A-Fa-f]{4})_", lambda m: chr(int(m[1], 16)), text)


def targets(archive, part):
    """A part's relationships: ID to type and part name."""
    folder, file = posixpath.split(part)
    name = posixpath.join(folder, "_rels", file + ".rels")
    if name not in archive.namelist():
        return {}
    found = {}
    for link in parse(archive.read(name)):
        target = link.get("Target")
        joined = posixpath.join("/" + folder, target)
        found[link.get("Id")] = (
            link.get("Type").rsplit("/", 1)[-1],
            posixpath.normpath(joined).lstrip("/"),
        )
    return found


def sheets(archive):
    """Each worksheet's name and part, the workbook's shared strings, and the
    names of all its sheets in order."""
    root = targets(archive, "")
    main = next(t for kind, t in root.values() if kind == "officeDocument")
    links = targets(archive, main)
    strings = []
    for kind, part in links.values():
        if kind == "sharedStrings":
            for item in parse(archive.read(part)):
                strings.append(text_of(item))
    found, order = [], []
    for element in parse(archive.read(main)).iter():
        if local(element.tag) == "sheet":
            wanted = next(v for k, v in element.attrib.items() if k.endswith("}id"))
            kind, part = links.get(wanted, (None, None))
            order.append(element.get("name"))
            if kind == "worksheet":
                found.append((element.get("name"), part))
    return found, strings, order


def text_of(item):
    """A string item's text, phonetic hints left out."""
    runs = [c for c in item if local(c.tag) == "r"]
    holders = runs or [item]
    return "".join(t.text or "" for h in holders for t in h if local(t.tag) == "t")


def child(element, name):
    return next((c for c in element if local(c.tag) == name), None)


def result(cell, strings):
    """A cell's stored result as (type, text), or None if it stores none."""
    kind = cell.get("t", "n")
    if kind == "inlineStr":
        item = child(cell, "is")
        return None if item is None else ("str", unescape(text_of(item)))
    value = child(cell, "v")
    # An empty element stores an empty string and nothing else.
    if value is None or (value.text is None and kind != "str"):
        return None
    text = value.text or ""
    if kind == "s":
        return ("str", unescape(strings[int(text)]))
    return (kind, unescape(text) if kind == "str" else text)


def positions(root):
    """Cells by position, stated or implied."""
    number = 0
    for data in (e for e in root if local(e.tag) == "sheetData"):
        for row in data:
            number = int(row.get("r", number + 1))
            column = 0
            for cell in row:
                if local(cell.tag) != "c":
                    continue
                column = address(cell.get("r"))[1] if cell.get("r") else column + 1
                yield (number, column), cell


def filled(reference, listed):
    """The listed cells an array or data table formula writes. `listed` is in
    order; the rectangle itself can be far too large to walk."""
    first, _, last = reference.partition(":")
    (top, left), (bottom, right) = address(first), address(last or first)
    start = bisect.bisect_left(listed, (top, 0))
    end = bisect.bisect_right(listed, (bottom, right))
    return [at for at in listed[start:end] if left <= at[1] <= right]


def order(path):
    with zipfile.ZipFile(path) as archive:
        return sheets(archive)[2]


def formula_cells(path):
    """{(sheet, row, column): stored result or None} for every cell a formula
    writes."""
    found = {}
    with zipfile.ZipFile(path) as archive:
        listed, strings, _ = sheets(archive)
        for name, part in listed:
            cells = dict(positions(parse(archive.read(part))))
            written, in_order = set(), sorted(cells)
            for at, cell in cells.items():
                formula = child(cell, "f")
                if formula is None:
                    continue
                written.add(at)
                if formula.get("t") in ("array", "dataTable") and formula.get("ref"):
                    written.update(filled(formula.get("ref"), in_order))
            for at in written:
                found[(name, *at)] = result(cells[at], strings)
    return found
