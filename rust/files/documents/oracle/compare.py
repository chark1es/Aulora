#!/usr/bin/env python3
"""Compares a file before and after an edit, sharing no code with the editor:
only the standard library. Run it as `python3 -I compare.py CASES`, where each
directory under CASES holds `case.json` and the two files it names."""

import copy
import json
import pathlib
import posixpath
import struct
import sys
import xml.etree.ElementTree as ET
import zipfile

MAIN = "http://schemas.openxmlformats.org/", "http://purl.oclc.org/ooxml/"
SPACE = "{http://www.w3.org/XML/1998/namespace}space"


class Failure(Exception):
    pass


def require(condition, message):
    if not condition:
        raise Failure(message)


def parse(data):
    """A part's XML. No DTD or entity is let near the parser: the editor reads
    UTF-8 only, so their declarations can be looked for in the bytes."""
    require(b"\0" not in data, "a part isn't UTF-8")
    require(
        b"<!DOCTYPE" not in data and b"<!ENTITY" not in data,
        "a part declares a DTD or an entity",
    )
    return ET.fromstring(data)


def local(tag):
    return tag.rsplit("}", 1)[-1]


def family(tag):
    """The vocabulary of a tag, in either conformance class."""
    for word in ("wordprocessingml", "drawingml", "spreadsheetml", "presentationml"):
        if tag.startswith("{") and word in tag.split("}")[0]:
            return word
    return ""


def record(data, info):
    """An entry's local header, name, extra field and compressed bytes."""
    at = info.header_offset
    name, extra = struct.unpack("<HH", data[at + 26 : at + 30])
    return data[at : at + 30 + name + extra + info.compress_size]


ATTRIBUTES = (
    "filename date_time compress_type comment extra create_system "
    "external_attr internal_attr flag_bits CRC file_size compress_size"
).split()


def entries(before, after, changed, removed, added=()):
    """Untouched entries are identical, exactly the declared ones differ, and
    new ones come after them all."""
    old_data, new_data = before.read_bytes(), after.read_bytes()
    with zipfile.ZipFile(before) as old, zipfile.ZipFile(after) as new:
        require(old.comment == new.comment, "archive comment differs")
        kept = [i for i in old.infolist() if i.filename not in removed]
        names = [i.filename for i in new.infolist()]
        wanted = [i.filename for i in kept] + list(added)
        require(wanted == names, "entry names or order differ")
        require(new.testzip() is None, "an entry is damaged")
        gone = [i.filename for i in old.infolist() if i.filename not in names]
        require(sorted(gone) == sorted(removed), f"removed {gone}, declared {removed}")
        differing = []
        for was, now in zip(kept, new.infolist()):
            if record(old_data, was) == record(new_data, now):
                same = all(getattr(was, a) == getattr(now, a) for a in ATTRIBUTES)
                require(same, f"{was.filename}: attributes differ")
                continue
            differing.append(was.filename)
            for a in ("filename", "date_time", "external_attr", "compress_type"):
                require(getattr(was, a) == getattr(now, a), f"{was.filename}: {a}")
        require(
            sorted(differing) == sorted(changed),
            f"changed {differing}, declared {changed}",
        )
        return {n: (old.read(n), new.read(n)) for n in differing}


def shape(element, blanks=True):
    """What an XML tree says, without how it was written. `blanks` False also
    leaves out whitespace between elements."""
    between = lambda text: text if blanks or (text or "").strip() else ""
    return (
        element.tag,
        sorted(element.attrib.items()),
        between(element.text) or "",
        [(shape(child, blanks), between(child.tail) or "") for child in element],
    )


def is_text(element):
    return local(element.tag) == "t" and family(element.tag) in (
        "wordprocessingml",
        "drawingml",
    )


def paragraphs(root):
    """Each paragraph's own text, as Word would show it."""
    found = []

    def walk(element, inside):
        if local(element.tag) == "p" and family(element.tag) in (
            "wordprocessingml",
            "drawingml",
        ):
            inside = []
            found.append(inside)
        if is_text(element) and inside is not None:
            text = element.text or ""
            if (
                family(element.tag) == "wordprocessingml"
                and element.get(SPACE) != "preserve"
            ):
                text = text.strip(" \t\r\n")
            inside.append(text)
        for child in element:
            walk(child, inside)

    walk(root, None)
    return ["".join(p) for p in found]


def without_text(root):
    root = copy.deepcopy(root)
    for element in root.iter():
        if is_text(element):
            element.text = None
            element.attrib.pop(SPACE, None)
    return shape(root)


def text_parts(parts, expect):
    require(len(parts) == 1, f"one part should change, not {sorted(parts)}")
    ((name, (old, new)),) = parts.items()
    old, new = parse(old), parse(new)
    require(without_text(old) == without_text(new), f"{name}: more than text changed")
    old, new = paragraphs(old), paragraphs(new)
    require(len(old) == len(new), "paragraph count differs")
    differing = [i for i, (a, b) in enumerate(zip(old, new)) if a != b]
    require(len(differing) == 1, f"{len(differing)} paragraphs differ")
    require(expect["text"] in new[differing[0]], "the new text isn't there")


def address(ref):
    letters = ref.rstrip("0123456789")
    column = 0
    for letter in letters:
        column = column * 26 + ord(letter) - 64
    return int(ref[len(letters) :]), column


def cells(sheet_data):
    """Cells and row attributes by position, stated or implied."""
    found, rows, number = {}, {}, 0
    for row in sheet_data:
        number = int(row.get("r", number + 1))
        attributes = {k: v for k, v in row.attrib.items() if k != "spans"}
        rows[number] = attributes
        column = 0
        for cell in row:
            if local(cell.tag) != "c":
                continue
            column = address(cell.get("r"))[1] if cell.get("r") else column + 1
            found[number, column] = cell
    return found, rows


def child(element, name):
    return next((c for c in element if local(c.tag) == name), None)


def results_dropped(cell):
    cell = copy.deepcopy(cell)
    for part in list(cell):
        if local(part.tag) in ("v", "is"):
            cell.remove(part)
    cell.attrib.pop("t", None)
    return shape(cell, blanks=False)


def value_of(cell):
    """What a written cell holds, in the terms of the case."""
    formula, value = child(cell, "f"), child(cell, "v")
    if formula is not None:
        return {"f": formula.text or ""}
    if cell.get("t") == "inlineStr":
        return {"s": "".join(t.text or "" for t in cell.iter() if local(t.tag) == "t")}
    if value is None:
        return {}
    if cell.get("t") == "b":
        return {"b": value.text == "1"}
    return {"n": float(value.text)}


def outside(root):
    """A sheet without its cells and stated extent."""
    root = copy.deepcopy(root)
    for element in list(root):
        if local(element.tag) == "sheetData":
            element[:] = []
            element.text = None
        if local(element.tag) == "dimension":
            root.remove(element)
    return shape(root)


def worksheet(name, old, new, target):
    """Only the target is set; elsewhere only stored results may go."""
    require(outside(old) == outside(new), f"{name}: something outside the cells changed")
    (was, old_rows), (now, new_rows) = (
        cells(child(old, "sheetData")),
        cells(child(new, "sheetData")),
    )
    at = address(target["cell"]) if target else None
    for number, attributes in old_rows.items():
        require(new_rows.get(number) == attributes, f"{name}: row {number} changed")
    for number in new_rows.keys() - old_rows.keys():
        require(at and number == at[0], f"{name}: row {number} appeared")
    require(was.keys() <= now.keys(), f"{name}: cells vanished")
    require(now.keys() - was.keys() <= {at}, f"{name}: cells appeared")
    for key, cell in now.items():
        if key == at:
            require(value_of(cell) == target["value"], f"{name}: {target['cell']} wrong")
            require(
                key not in was or was[key].get("s") == cell.get("s"),
                f"{name}: style changed",
            )
            continue
        if shape(was[key]) == shape(cell):
            continue
        require(
            child(cell, "v") is None
            and results_dropped(was[key]) == shape(cell, blanks=False),
            f"{name}: {key} changed other than by losing its result",
        )


def sheet_part(after, sheet):
    """The part of a named sheet, found through the workbook's relationships."""
    with zipfile.ZipFile(after) as archive:
        root = parse(archive.read("_rels/.rels"))
        main = next(
            r.get("Target").lstrip("/")
            for r in root
            if r.get("Type").endswith("/officeDocument")
        )
        folder, file = posixpath.split(main)
        links = parse(
            archive.read(posixpath.join(folder, "_rels", file + ".rels"))
        )
        workbook = parse(archive.read(main))
    for element in workbook.iter():
        if local(element.tag) == "sheet" and element.get("name") == sheet:
            wanted = next(v for k, v in element.attrib.items() if k.endswith("}id"))
            target = next(r.get("Target") for r in links if r.get("Id") == wanted)
            if target.startswith("/"):
                return target[1:]
            return posixpath.normpath(posixpath.join(folder, target))
    raise Failure(f"no sheet {sheet}")


def targets(archive, name):
    """The parts a relationships part names, inside the package."""
    folder = posixpath.dirname(posixpath.dirname(name))
    for link in parse(archive.read(name)):
        if link.get("TargetMode") == "External":
            continue
        joined = posixpath.join("/" + folder, link.get("Target"))
        yield link.get("Id"), posixpath.normpath(joined).lstrip("/")


def wired(before, after):
    """Every relationship leads to a part, each has an ID of its own, and every
    new part has a type and something that leads to it."""
    with zipfile.ZipFile(before) as old, zipfile.ZipFile(after) as new:
        names = set(new.namelist())
        broken_before = set()
        for name in filter(lambda n: n.endswith(".rels"), old.namelist()):
            found = targets(old, name)
            broken_before |= {(name, t) for _, t in found if t not in old.namelist()}
        reached = set()
        for name in filter(lambda n: n.endswith(".rels"), names):
            found = list(targets(new, name))
            require(len({i for i, _ in found}) == len(found), f"{name}: an ID twice")
            for _, target in found:
                known = target in names or (name, target) in broken_before
                require(known, f"{name}: {target} isn't there")
                reached.add(target)
        types = parse(new.read("[Content_Types].xml"))
        stated = {t.get("PartName", "").lstrip("/") for t in types}
        for name in names - set(old.namelist()):
            if not name.endswith(".rels"):
                require(name in stated, f"{name} has no type")
                require(name in reached, f"nothing leads to {name}")
        for name in stated - {""}:
            gone = name not in names and name in old.namelist()
            require(not gone, f"{name} went, and its type didn't")


def structure(parts, expect):
    """A changed structure: the paragraphs' text as the test wrote it down, and
    nothing said of an element that isn't there twice."""
    name = expect["part"]
    if name in parts:
        found = [p for p in paragraphs(parse(parts[name][1]))]
    else:
        raise Failure(f"{name} didn't change")
    require(found == expect["paragraphs"], f"{name} reads {found}")


def workbook_parts(after, parts, expect, removed):
    target = sheet_part(after, expect["sheet"])
    require(target in parts, f"{target} didn't change")
    for name, (old, new) in parts.items():
        old, new = parse(old), parse(new)
        if local(old.tag) == "worksheet":
            worksheet(name, old, new, expect if name == target else None)
            continue
        require(bool(removed), f"{name} changed")
        left = [shape(c) for c in new]
        gone = [c for c in old if shape(c) not in left]
        require(
            len(gone) == 1 and len(old) == len(new) + 1,
            f"{name}: more than one entry went",
        )
        require("calcChain" in str(gone[0].attrib), f"{name}: the wrong entry went")


def check(directory):
    case = json.loads((directory / "case.json").read_text())
    before, after = directory / case["before"], directory / case["after"]
    added = case.get("added", [])
    parts = entries(before, after, case["changed"], case["removed"], added)
    wired(before, after)
    if "paragraphs" in case["expect"]:
        structure(parts, case["expect"])
    elif "looks" in case["expect"]:
        # What an edit of slides or shapes means is for LibreOffice to say.
        for name, (_, new) in parts.items():
            if name.endswith((".xml", ".rels")):
                parse(new)
    elif case["kind"] == "xlsx":
        workbook_parts(after, parts, case["expect"], case["removed"])
    else:
        require(not case["removed"], "a part went")
        text_parts(parts, case["expect"])


def main(root):
    failures, checked = [], 0
    for path in sorted(pathlib.Path(root).glob("*/case.json")):
        checked += 1
        try:
            check(path.parent)
        except Exception as error:
            failures.append(f"{path.parent.name}: {type(error).__name__}: {error}")
    print(f"independent check: {checked} cases, {len(failures)} failures")
    for failure in failures:
        print("  " + failure)
    return 1 if failures or not checked else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
