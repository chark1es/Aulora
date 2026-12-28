"""Plants faults the two readers must report, and checks that neither excuses its
own errors. It builds its files by hand, sharing no code with the editor, and
runs inside the container: `run.sh EMPTY 600 selftest.py`."""

import json
import pathlib
import subprocess
import sys
import tempfile
import unittest

# `python3 -I` leaves the script's own folder off the path.
sys.path.insert(0, str(pathlib.Path(__file__).parent))
import judge  # noqa: E402
import oracle  # noqa: E402

TEXT = b"BT /F 14 Tf 20 732 Td (Ridgeline plan) Tj ET 0 g 300 100 80 40 re f"
QUADS = [20, 746, 220, 746, 20, 728, 220, 728]
NOTE = "<< /Type /Annot /Subtype /Text /Rect [500 500 520 520] /NM (kept) >>"
COLOR = [1, 0.85, 0.2]


def stream(entries, data):
    head = f"<< {entries} /Length {len(data)} >>\nstream\n".encode()
    return head + data + b"\nendstream"


def page(extra=""):
    return (
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R "
        f"/Resources << /Font << /F 5 0 R >> >> {extra} >>"
    ).encode()


def original():
    return {
        1: b"<< /Type /Catalog /Pages 2 0 R >>",
        2: b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        3: page(f"/Annots [{NOTE}]"),
        4: stream("", TEXT),
        5: b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    }


def written(data, objects, previous=None):
    """`objects` appended to `data` with a table, and where it starts."""
    offsets = {}
    for number, body in sorted(objects.items()):
        offsets[number] = len(data)
        data += f"{number} 0 obj\n".encode() + body + b"\nendobj\n"
    at = len(data)
    data += b"xref\n"
    if previous is None:
        data += b"0 1\n0000000000 65535 f \n"
    for number, offset in offsets.items():
        data += f"{number} 1\n{offset:010} 00000 n \n".encode()
    size = max(objects) + 1
    prev = "" if previous is None else f"/Prev {previous}"
    data += f"trailer\n<< /Size {size} /Root 1 0 R {prev} >>\nstartxref\n{at}\n%%EOF\n".encode()
    return data, at


def numbers(values):
    return " ".join(f"{v:g}" for v in values)


def bounds(quads):
    xs, ys = quads[0::2], quads[1::2]
    return [min(xs), min(ys), max(xs), max(ys)]


def annotation(quads=QUADS, rect=None, color=COLOR):
    return (
        f"<< /Type /Annot /Subtype /Highlight /Rect [{numbers(rect or bounds(quads))}] "
        f"/QuadPoints [{numbers(quads)}] /C [{numbers(color)}] /CA 0.8 /F 4 /P 3 0 R "
        "/T (Mira) /NM (one) /Contents (check) /AP << /N 7 0 R >> >>"
    ).encode()


def appearance(box=None, blend="Multiply", color=COLOR, opacity=0.8):
    left, bottom, right, top = box or bounds(QUADS)
    content = f"/G gs {numbers(color)} rg {left} {bottom} {right - left} {top - bottom} re f"
    entries = (
        f"/Type /XObject /Subtype /Form /BBox [{left} {bottom} {right} {top}] "
        f"/Resources << /ExtGState << /G << /BM /{blend} /ca {opacity} >> >> >>"
    )
    return stream(entries, content.encode())


def update(**changes):
    objects = {
        3: page(f"/Annots [{NOTE} 6 0 R]"),
        6: annotation(),
        7: appearance(),
    }
    objects.update({int(k[1:]): v for k, v in changes.items()})
    return objects


class Case:
    def __init__(self, objects=None, quads=QUADS, spoil=lambda data: data, color=COLOR):
        self.folder = pathlib.Path(tempfile.mkdtemp())
        before, at = written(b"%PDF-1.7\n", original())
        after, _ = written(before, objects or update(), at)
        (self.folder / "before.pdf").write_bytes(before)
        (self.folder / "after.pdf").write_bytes(spoil(after))
        said = {
            "pages": [{"crop": [0, 0, 612, 792], "rotate": 0}],
            "highlights": [
                {
                    "page": 0,
                    "quads": quads,
                    "color": color,
                    "opacity": 0.8,
                    "author": "Mira",
                    "note": "check",
                    "name": "one",
                }
            ],
        }
        (self.folder / "case.json").write_text(json.dumps(said))

    def problems(self, script):
        return "; ".join(oracle.reader(script, self.folder)["problems"])


class Faults(unittest.TestCase):
    def caught(self, case, pdfium=None, qpdf=None):
        for script, wanted in (("pdfium.py", pdfium), ("second.py", qpdf)):
            if wanted:
                self.assertIn(wanted, case.problems(script))

    def test_a_sound_edit_passes_both(self):
        case = Case()
        self.assertEqual(case.problems("pdfium.py"), "")
        self.assertEqual(case.problems("second.py"), "")

    def test_an_entry_that_points_astray_is_a_repair(self):
        def astray(data):
            at = data.rindex(b" 00000 n ") - 10
            return data[:at] + b"%010d" % (int(data[at : at + 10]) + 7) + data[at + 10 :]

        self.caught(Case(spoil=astray), qpdf="repair")

    def test_a_startxref_that_points_astray_is_a_repair(self):
        def astray(data):
            head, _, tail = data.rpartition(b"startxref\n")
            offset, rest = tail.split(b"\n", 1)
            return head + b"startxref\n%d\n" % (int(offset) - 4) + rest

        self.caught(Case(spoil=astray), qpdf="repair")

    def test_a_file_that_is_not_the_prefix(self):
        spoil = lambda data: data.replace(b"%PDF-1.7", b"%PDF-1.6", 1)
        self.caught(Case(spoil=spoil), pdfium="isn't the start")

    def test_changed_text(self):
        other = stream("", TEXT.replace(b"plan", b"plot"))
        self.caught(Case(update(o4=other)), pdfium="text differs", qpdf="written anew")

    def test_a_turned_page(self):
        turned = page(f"/Annots [{NOTE} 6 0 R] /Rotate 90")
        self.caught(Case(update(o3=turned)), pdfium="rotate differs", qpdf="more than /Annots")

    def test_a_dropped_annotation(self):
        dropped = page("/Annots [6 0 R]")
        self.caught(Case(update(o3=dropped)), pdfium="annotations", qpdf="the old and the new")

    def test_paint_outside_the_highlight(self):
        wide = appearance(box=[20, 600, 420, 746])
        # The reader fits the appearance to the rectangle, so that is wide too.
        said = annotation(rect=[20, 600, 420, 746])
        self.caught(Case(update(o6=said, o7=wide)), pdfium="outside the highlight")

    def test_an_appearance_that_paints_nothing(self):
        empty = stream("/Type /XObject /Subtype /Form /BBox [20 728 220 746]", b"")
        self.caught(Case(update(o7=empty)), pdfium="pixels under it changed")

    def test_text_painted_over(self):
        solid = appearance(blend="Normal", opacity=1)
        self.caught(Case(update(o7=solid)), pdfium="got lighter")

    def test_a_colour_that_cannot_show(self):
        case = Case(update(o7=appearance(color=[1, 1, 1])), color=[1, 1, 1])
        self.caught(case, pdfium="couldn't show")

    def test_a_colour_that_hides_text(self):
        black = appearance(color=[0, 0, 0], opacity=1)
        case = Case(update(o6=annotation(color=[0, 0, 0]), o7=black), color=[0, 0, 0])
        self.caught(case, pdfium="not be readable")

    def test_the_specifications_order_of_points(self):
        # Counterclockwise from bottom left, as the specification's figure has
        # it; the appearance is right, so only a reading of the points shows it.
        spec = [20, 728, 220, 728, 220, 746, 20, 746]
        # PDFium takes its rectangle from the second and third points, which in
        # this order lie over each other.
        self.caught(Case(update(o6=annotation(spec))), pdfium="drawn from QuadPoints")

    def test_other_quadrilaterals_than_asked(self):
        moved = [v + 3 for v in QUADS]
        case = Case(update(o6=annotation(moved)))
        self.caught(case, pdfium="quadrilaterals", qpdf="quadrilaterals")


class NewKinds(unittest.TestCase):
    """The checks of text, of flattened copies and of marks that aren't
    highlights."""

    def told(self, case, script):
        case_file = pathlib.Path(self.folder) / "case.json"
        case_file.write_text(json.dumps(case))
        return "; ".join(oracle.reader(script, pathlib.Path(self.folder))["problems"])

    def setUp(self):
        self.folder = tempfile.mkdtemp()
        before, at = written(b"%PDF-1.7\n", original())
        self.before, self.at = before, at
        self.keep(update())

    def keep(self, objects):
        after, _ = written(self.before, objects, self.at)
        for name, data in (("before.pdf", self.before), ("after.pdf", after)):
            (pathlib.Path(self.folder) / name).write_bytes(data)

    def test_text_that_differs_or_stands_elsewhere(self):
        line = [15, 750, 200, 750, 15, 725, 200, 725]
        glyphs = lambda text, quad: [{"text": c, "quad": quad} for c in text]
        case = lambda *page: {"kind": "text", "pages": [glyphs(*page)]}
        self.assertEqual(self.told(case("Ridgeline plan", line), "text.py"), "")
        self.assertIn("PDFium reads", self.told(case("Ridgeline plot", line), "text.py"))
        moved = [v + 100 for v in line]
        self.assertIn("not in", self.told(case("Ridgeline plan", moved), "text.py"))
        self.assertIn("nothing", self.told({"kind": "text", "pages": [[]]}, "text.py"))

    def test_a_flattened_copy_that_lost_or_changed_something(self):
        # The highlight is an annotation after the edit and wasn't before, so as
        # a "flattened copy" the edited file shows something new.
        case = {"kind": "flat", "drawn_on": [0], "kept": 2}
        self.assertIn("pixels differ", self.told(case, "flat.py"))
        self.assertIn("not 1", self.told(dict(case, kept=1), "flat.py"))
        self.assertEqual(self.told(case, "second.py"), "")
        self.assertIn("written anew", self.told(dict(case, drawn_on=[]), "second.py"))
        self.keep(update(o3=page(f"/Annots [{NOTE} 6 0 R] /Rotate 90")))
        self.assertIn("more than", self.told(case, "second.py"))

    def test_ink_that_does_not_show_or_is_something_else(self):
        quads = [20, 746, 220, 746, 20, 728, 220, 728]
        mark = {"page": 0, "kind": "ink", "quads": quads, "color": COLOR, "opacity": 1}
        mark |= {"author": "Mira", "note": "check", "name": "one"}
        pages = [{"crop": [0, 0, 612, 792], "rotate": 0}]
        case = {"pages": pages, "highlights": [mark]}
        for script in ("pdfium.py", "second.py"):
            self.assertIn("ink", self.told(case, script).lower())
        ink = annotation().replace(b"/Highlight", b"/Ink")
        self.keep(update(o6=ink))
        self.assertEqual(self.told(case, "pdfium.py"), "")
        self.assertEqual(self.told(case, "second.py"), "")
        empty = stream("/Type /XObject /Subtype /Form /BBox [20 728 220 746]", b"")
        self.keep(update(o6=ink, o7=empty))
        self.assertIn("doesn't show", self.told(case, "pdfium.py"))


class Excuses(unittest.TestCase):
    def test_a_fault_of_the_script_is_never_the_files(self):
        case = Case()
        (case.folder / "case.json").write_text("{}")
        for script in ("pdfium.py", "second.py"):
            found = oracle.reader(script, case.folder)
            self.assertIn("the reader failed", found["problems"][0])
            self.assertNotIn("unjudged", found)

    def answered(self, after, before):
        """The verdict where the reader ends as `after` on the case and as
        `before` on the unedited file."""
        real = oracle.run
        ends = {False: after, True: before}
        oracle.run = lambda script, folder, *more: ends[bool(more)]
        try:
            return oracle.reader("pdfium.py", pathlib.Path())
        finally:
            oracle.run = real

    def test_only_the_same_crash_or_hang_unedited_excuses_pdfium(self):
        ended = lambda code: subprocess.CompletedProcess([], code, "", "error")
        for after in (None, ended(-5)):
            self.assertIn("unjudged", self.answered(after, after))
            for before in (ended(0), ended(1), ended(-11)):
                self.assertNotIn("unjudged", self.answered(after, before))
                self.assertTrue(self.answered(after, before)["problems"])
        self.assertNotIn("unjudged", self.answered(ended(1), ended(1)))

    def test_a_case_neither_reader_judged_fails(self):
        neither = {name: {"problems": [], "unjudged": "crashed"} for name in judge.READERS}
        self.assertIn("neither", judge.judge(neither)[0][0])
        one = dict(neither, qpdf={"problems": []})
        self.assertEqual(judge.judge(one)[0], [])
        self.assertEqual(judge.judge(None)[0], ["not read"])
        self.assertIn("no verdict", judge.judge({"pdfium": {"problems": []}})[0][0])


if __name__ == "__main__":
    found = unittest.main(argv=sys.argv[:1], exit=False).result
    sys.exit(0 if found.wasSuccessful() else 1)
