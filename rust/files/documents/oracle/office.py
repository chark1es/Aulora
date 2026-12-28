#!/usr/bin/env python3
"""Reads the cases of an edit with LibreOffice. It runs inside the container
`run.sh` starts, never on the host.

For a workbook it takes the stored results from the sheets' XML, forces a hard
recalculation and compares. A formula whose stored result survived the edit but
differs after recalculation is a stale cache, unless the file before the edit
already differed there. For a document or presentation it finds the new text in
what LibreOffice reads."""

import contextlib
import itertools
import json
import os
import pathlib
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import traceback

import uno
from com.sun.star.beans import PropertyValue

# `python3 -I` leaves the script's own folder off the path.
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import grammar  # noqa: E402
import judging  # noqa: E402
import looks  # noqa: E402
import shared  # noqa: E402
import stored  # noqa: E402
import values  # noqa: E402

# A range larger than this is read cell by cell.
MOST_BLOCK = 4_000_000
# A file that keeps LibreOffice busy this long is given up on. Reading 7,000
# formula cells one at a time has taken 54 seconds.
SECONDS = 300


def properties(**values):
    return tuple(PropertyValue(Name=k, Value=v) for k, v in values.items())


STARTS = itertools.count()


def start(folder):
    """Start LibreOffice with its profile and temporary files under `folder`."""
    pipe = f"oracle{next(STARTS)}"
    office = subprocess.Popen(
        [
            "soffice",
            "--headless",
            "--norestore",
            "--nologo",
            "--nofirststartwizard",
            f"-env:UserInstallation=file://{folder}/profile",
            f"--accept=pipe,name={pipe};urp;",
        ],
        env=dict(os.environ, TMPDIR=folder),
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    local = uno.getComponentContext()
    resolver = local.ServiceManager.createInstanceWithContext(
        "com.sun.star.bridge.UnoUrlResolver", local
    )
    for _ in range(300):
        try:
            context = resolver.resolve(
                f"uno:pipe,name={pipe};urp;StarOffice.ComponentContext"
            )
            break
        except Exception:
            time.sleep(0.2)
    else:
        raise SystemExit("LibreOffice didn't start")
    manager = context.ServiceManager
    desktop = manager.createInstanceWithContext("com.sun.star.frame.Desktop", context)
    return office, desktop


def load(desktop, path):
    document = desktop.loadComponentFromURL(
        uno.systemPathToFileUrl(str(path)),
        "_blank",
        0,
        properties(Hidden=True, ReadOnly=True, MacroExecutionMode=0, UpdateDocMode=0),
    )
    if document is None:
        raise judging.CannotOpen("LibreOffice can't open it")
    return document


def block(sheet, positions):
    """What the cells hold, numbers as numbers, in one call if they're close."""
    rows, columns = [p[0] for p in positions], [p[1] for p in positions]
    top, left = min(rows), min(columns)
    height, width = max(rows) - top + 1, max(columns) - left + 1
    if height * width > MOST_BLOCK:
        return {
            (r, c): sheet.getCellRangeByPosition(c - 1, r - 1, c - 1, r - 1)
            .getDataArray()[0][0]
            for r, c in positions
        }
    data = sheet.getCellRangeByPosition(
        left - 1, top - 1, left + width - 2, top + height - 2
    ).getDataArray()
    return {(r, c): data[r - top][c - left] for r, c in positions}


def sheet_named(document, names, name):
    """LibreOffice renames some sheets, such as to `sheet1_2`, but keeps their
    order."""
    if document.Sheets.hasByName(name):
        return document.Sheets.getByName(name)
    return document.Sheets.getByIndex(names.index(name))


def computed(document, names, cells):
    """Each cell's value after calculation: (value, error code, shown)."""
    by_sheet = {}
    for name, row, column in cells:
        by_sheet.setdefault(name, []).append((row, column))
    found = {}
    for name, positions in by_sheet.items():
        sheet = sheet_named(document, names, name)
        for (row, column), value in block(sheet, positions).items():
            key = (name, row, column)
            stored_as = cells[key][0] if cells[key] else "n"
            error, shown = 0, ""
            # An error reads as text or as None, so anything but a number is
            # asked.
            if stored_as == "e" or not isinstance(value, float):
                cell = sheet.getCellByPosition(column - 1, row - 1)
                error = cell.getError()
                shown = cell.getString() if error else ""
            found[key] = (value, error, shown)
    return found


def recalculated(desktop, path, cells):
    """The values of `cells` after a hard recalculation."""
    document = load(desktop, path)
    try:
        document.calculateAll()
        return computed(document, stored.order(path), cells)
    finally:
        document.close(True)


def read_probe(desktop, path, probe):
    at = (probe["sheet"], *stored.address(probe["cell"]))
    kept = stored.formula_cells(path).get(at)
    document = load(desktop, path)
    try:
        document.calculateAll()
        sheet = sheet_named(document, stored.order(path), probe["sheet"])
        cell = sheet.getCellRangeByName(probe["cell"])
        return {
            "as_stored": None if kept is None else float(kept[1]),
            "recalculated": cell.getValue(),
        }
    finally:
        document.close(True)


def stale_results(desktop, directory, case):
    before = stored.formula_cells(directory / case["before"])
    after = stored.formula_cells(directory / case["after"])
    before_now = recalculated(desktop, directory / case["before"], before)
    after_now = recalculated(desktop, directory / case["after"], after)
    # What LibreOffice already computes otherwise than the file says, or
    # differently every time, says nothing about the edit.
    unsure = {k for k, v in before.items() if v and judging.differs(v, before_now[k])}
    kept = [k for k, v in after.items() if v and before.get(k) == v]
    judged = [k for k in kept if k not in unsure]
    stale = sorted(k for k in judged if judging.differs(after[k], after_now[k]))
    return {
        "formulas": len(after),
        "kept": len(kept),
        "unjudged": len(kept) - len(judged),
        "stale_count": len(stale),
        "stale": [[s, stored.name_of(r, c)] for s, r, c in stale[:8]],
    }


def workbook(desktop, directory, case):
    result = {}
    if "probe" in case:
        result.update(read_probe(desktop, directory / case["after"], case["probe"]))
    if case.get("stale", True):
        result.update(stale_results(desktop, directory, case))
    return result


def formed(desktop, directory, case):
    """A workbook whose cells may have moved. What each cell held before says
    nothing of where it is now, so every stored result is held to what
    LibreOffice makes of the file as it is."""
    path = directory / case["after"]
    kept = {k: v for k, v in stored.formula_cells(path).items() if v}
    now = recalculated(desktop, path, kept)
    wrong = sorted(k for k, v in kept.items() if judging.differs(v, now[k]))
    document = load(desktop, path)
    try:
        document.calculateAll()
        said = looks.problems(document, "xlsx", case["expect"]["looks"])
    finally:
        document.close(True)
    return {
        "kept": len(kept),
        "stale_count": len(wrong),
        "stale": [[s, stored.name_of(r, c)] for s, r, c in wrong[:8]],
        "looks": said,
    }


def shape_text(shape):
    # A table answers no when asked whether it supports its own service.
    kind = shape.getShapeType()
    if kind == "com.sun.star.drawing.GroupShape":
        return "".join(shape_text(shape.getByIndex(i)) for i in range(shape.Count))
    if kind == "com.sun.star.drawing.TableShape":
        model = shape.Model
        return "".join(
            model.getCellByPosition(c, r).getString() + "\n"
            for r in range(model.Rows.Count)
            for c in range(model.Columns.Count)
        )
    return shape.getString() + "\n" if hasattr(shape, "getString") else ""


def all_text(document, kind, scratch):
    if kind == "pptx":
        pages = document.DrawPages
        return "".join(
            shape_text(pages.getByIndex(p).getByIndex(i))
            for p in range(pages.Count)
            for i in range(pages.getByIndex(p).Count)
        )
    target = uno.systemPathToFileUrl(scratch)
    document.storeToURL(target, properties(FilterName="Text (encoded)", FilterOptions="UTF8"))
    exported = pathlib.Path(scratch).read_text(encoding="utf-8-sig", errors="replace")
    return exported + table_text(document)


def table_text(document):
    """The export leaves some table cells out, so they are read as well."""
    tables = document.TextTables
    found = []
    for index in range(tables.Count):
        table = tables.getByIndex(index)
        found.extend(table.getCellByName(n).getString() for n in table.CellNames)
    return "\n".join(found)


def text_of(desktop, path, kind, folder):
    document = load(desktop, path)
    try:
        return all_text(document, kind, f"{folder}/out.txt")
    finally:
        document.close(True)


def read(desktop, folder, directory, case):
    if case["kind"] == "shared":
        return shared.read(load, desktop, directory, case)
    if case["kind"] in ("grammar", "values"):
        reader = grammar if case["kind"] == "grammar" else values
        document = load(desktop, directory / case["file"])
        try:
            return reader.read(document, case)
        finally:
            document.close(True)
    if case["kind"] == "xlsx" and "looks" in case["expect"]:
        return formed(desktop, directory, case)
    if case["kind"] == "xlsx":
        return workbook(desktop, directory, case)
    found = {}
    if "looks" in case["expect"]:
        document = load(desktop, directory / case["after"])
        try:
            found["looks"] = looks.problems(document, case["kind"], case["expect"]["looks"])
        finally:
            document.close(True)
    if new := case["expect"].get("text"):
        text = text_of(desktop, directory / case["after"], case["kind"], folder)
        found["missing"] = [] if new in text else [new]
    return found


class Office:
    """LibreOffice and a folder for all it writes. A file that crashes it can
    fill the disk, so the folder goes when the process does."""

    def __init__(self):
        self.folder = tempfile.mkdtemp(prefix="office-")
        self.process, self.desktop = start(self.folder)

    def within(self, work):
        """Run `work(desktop, folder)`, killing the office if it takes too long."""
        late = threading.Event()

        def stop():
            late.set()
            self.kill()

        watchdog = threading.Timer(SECONDS, stop)
        watchdog.start()
        try:
            return work(self.desktop, self.folder)
        except Exception as error:
            # What a killed office answers says nothing of why.
            if late.is_set():
                raise TimeoutError(f"not read in {SECONDS} seconds") from error
            raise
        finally:
            watchdog.cancel()

    def kill(self):
        """`soffice` starts the real program, so the whole group goes."""
        with contextlib.suppress(ProcessLookupError):
            os.killpg(self.process.pid, signal.SIGKILL)
        self.process.wait()

    def close(self):
        self.kill()
        shutil.rmtree(self.folder, ignore_errors=True)


def unedited_failure(office, directory, case):
    """What the same reading raises with the file as it was before, if it does."""
    unedited = dict(case, after=case["before"])
    try:
        office.within(lambda d, folder: read(d, folder, directory, unedited))
        return None
    except Exception as error:
        return error


def main(root):
    office = Office()

    def renew():
        nonlocal office
        office.close()
        office = Office()

    paths = [*pathlib.Path(root).glob("*/case.json")]
    paths += pathlib.Path(root).glob("*/parse.json")
    for path in sorted(paths):
        case = json.loads(path.read_text())
        line = {"case": path.parent.name}

        def reading():
            return office.within(lambda d, f: read(d, f, path.parent, case))

        try:
            found, gone = judging.read_twice(reading, renew)
            line.update(found)
            if gone:
                line["went_away"] = gone
        except Exception as error:
            line["error"] = judging.told(error)
            if not judging.of_office(error):
                traceback.print_exception(error, file=sys.stderr)
            # A failure can leave LibreOffice answering wrongly, so each of
            # the two readings after it gets a fresh one.
            renew()
            # Only LibreOffice failing alike on the file as it was excuses it.
            if judging.of_office(error):
                unedited = unedited_failure(office, path.parent, case)
                if judging.same_failure(error, unedited):
                    line["before_too"] = True
            renew()
        print(json.dumps(line), flush=True)
    office.close()


if __name__ == "__main__":
    main(sys.argv[1])
