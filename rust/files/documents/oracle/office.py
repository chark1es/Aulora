#!/usr/bin/env python3
"""Reads the cases of an edit with LibreOffice. It runs inside the container
`run.sh` starts, never on the host.

For a workbook it reads the stored results as loaded, forces a hard
recalculation and reads again. A formula whose stored result survived the edit
but differs after recalculation is a stale cache, unless the file before the
edit already differed there. For a document or presentation it finds the new
text in what LibreOffice reads."""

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

import uno
from com.sun.star.beans import PropertyValue

MOST_CELLS = 200_000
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
    never_recalculate_on_load(manager, context)
    desktop = manager.createInstanceWithContext("com.sun.star.frame.Desktop", context)
    return office, desktop


def never_recalculate_on_load(manager, context):
    """So that what is loaded shows the stored results."""
    provider = manager.createInstanceWithContext(
        "com.sun.star.configuration.ConfigurationProvider", context
    )
    node = provider.createInstanceWithArguments(
        "com.sun.star.configuration.ConfigurationUpdateAccess",
        properties(nodepath="/org.openoffice.Office.Calc/Formula/Load"),
    )
    node.setPropertyValue("OOXMLRecalcMode", 1)
    node.commitChanges()


def load(desktop, path):
    document = desktop.loadComponentFromURL(
        uno.systemPathToFileUrl(str(path)),
        "_blank",
        0,
        properties(Hidden=True, ReadOnly=True, MacroExecutionMode=0, UpdateDocMode=0),
    )
    if document is None:
        raise ValueError("LibreOffice can't open it")
    return document


def formulas(document):
    """Each formula cell's value as it stands, by sheet and position."""
    found = {}
    sheets = document.Sheets
    for index in range(sheets.Count):
        sheet = sheets.getByIndex(index)
        # FORMULA cells only.
        ranges = sheet.queryContentCells(16)
        for area in ranges.RangeAddresses:
            for row in range(area.StartRow, area.EndRow + 1):
                for column in range(area.StartColumn, area.EndColumn + 1):
                    if len(found) >= MOST_CELLS:
                        return found
                    cell = sheet.getCellByPosition(column, row)
                    found[index, row, column] = (cell.getValue(), cell.getString())
    return found


def differs(a, b):
    (x, s), (y, t) = a, b
    return s != t and not (x != 0 and abs(x - y) <= 1e-9 * max(abs(x), abs(y)))


def cell_value(document, sheet, cell):
    return document.Sheets.getByName(sheet).getCellRangeByName(cell).getValue()


def recalculated(desktop, path):
    """The formula results as stored and after a hard recalculation."""
    document = load(desktop, path)
    try:
        stored = formulas(document)
        document.calculateAll()
        return stored, formulas(document)
    finally:
        document.close(True)


def read_probe(desktop, path, probe):
    document = load(desktop, path)
    try:
        stored = cell_value(document, probe["sheet"], probe["cell"])
        document.calculateAll()
        return {
            "as_stored": stored,
            "recalculated": cell_value(document, probe["sheet"], probe["cell"]),
        }
    finally:
        document.close(True)


def workbook(desktop, directory, case):
    result = {}
    if "probe" in case:
        result.update(read_probe(desktop, directory / case["after"], case["probe"]))
    if case.get("stale", True):
        old_stored, old_now = recalculated(desktop, directory / case["before"])
        new_stored, new_now = recalculated(desktop, directory / case["after"])
        # What LibreOffice already computes otherwise than the file says, or
        # differently every time, says nothing about the edit.
        unsure = {k for k in old_now if differs(old_stored[k], old_now[k])}
        kept = {
            k
            for k in new_now
            if k in old_stored and not differs(new_stored[k], old_stored[k])
        }
        stale = [
            k for k in kept - unsure if differs(new_stored[k], new_now[k])
        ]
        result.update(formulas=len(new_now), stale=[list(k) for k in sorted(stale)][:5])
    return result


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
    if case["kind"] == "xlsx":
        return workbook(desktop, directory, case)
    new = case["expect"]["text"]
    text = text_of(desktop, directory / case["after"], case["kind"], folder)
    return {"found": new in text}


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


def fails_unedited(office, directory, case):
    """Whether the same reading fails with the file as it was before."""
    unedited = dict(case, after=case["before"])
    try:
        office.within(lambda d, folder: read(d, folder, directory, unedited))
        return False
    except Exception:
        return True


def main(root):
    office = Office()
    for path in sorted(pathlib.Path(root).glob("*/case.json")):
        case = json.loads(path.read_text())
        line = {"case": path.parent.name}
        try:
            line.update(office.within(lambda d, f: read(d, f, path.parent, case)))
        except Exception as error:
            line["error"] = f"{type(error).__name__}: {error}"[:200]
            # A failure can leave LibreOffice answering wrongly, so each of
            # the two readings after it gets a fresh one.
            office.close()
            office = Office()
            if fails_unedited(office, path.parent, case):
                line["before_too"] = True
            office.close()
            office = Office()
        print(json.dumps(line), flush=True)
    office.close()


if __name__ == "__main__":
    main(sys.argv[1])
