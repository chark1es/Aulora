#!/usr/bin/env python3
"""Tests of the oracle's own judgments, which need no office program."""

import io
import os
import sys
import unittest
import zipfile
from types import SimpleNamespace as Made

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import judging  # noqa: E402
import looks  # noqa: E402
import stored  # noqa: E402
import values  # noqa: E402
import verdict  # noqa: E402

RELATIONSHIPS = '<Relationships xmlns="urn:r">{}</Relationships>'
LINK = '<Relationship Id="{}" Type="urn:x/{}" Target="{}"/>'
SHEET = '<worksheet xmlns="urn:s"><sheetData>{}</sheetData></worksheet>'


def workbook(rows):
    made = io.BytesIO()
    with zipfile.ZipFile(made, "w") as archive:
        main = LINK.format("m", "officeDocument", "wb.xml")
        archive.writestr("_rels/.rels", RELATIONSHIPS.format(main))
        sheet = LINK.format("s", "worksheet", "s.xml")
        archive.writestr("_rels/wb.xml.rels", RELATIONSHIPS.format(sheet))
        archive.writestr(
            "wb.xml",
            '<workbook xmlns="urn:s" xmlns:r="urn:r"><sheets>'
            '<sheet name="Data" r:id="s"/></sheets></workbook>',
        )
        archive.writestr("s.xml", SHEET.format(rows))
    made.seek(0)
    return made


class Listed(list):
    """A list as an office program hands one out."""

    Count = property(len)
    getByIndex = list.__getitem__

    def createEnumeration(self):
        rest = iter(self)
        left = [len(self)]

        def take():
            left[0] -= 1
            return next(rest)

        return Made(hasMoreElements=lambda: left[0] > 0, nextElement=take)


class Shape(Listed):
    String = ""

    def supportsService(self, _name):
        return False


def slides(*titles):
    """A presentation whose slides hold a title in two runs each."""

    def page(title):
        return Listed([Shape([Listed([Made(String=title[:4]), Made(String=title[4:])])])])

    return Made(DrawPages=Listed([page(title) for title in titles]))


def paragraph(text, adjust=0, label="", kind=None, mark=None):
    level = [Made(Name="NumberingType", Value=kind), Made(Name="BulletChar", Value=mark)]
    rules = None if kind is None else Listed([level])
    return Made(
        String=text,
        ParaAdjust=adjust,
        ListLabelString=label,
        NumberingRules=rules,
        NumberingLevel=0,
    )


def worked_out(value=0.0, text="", error=0, kind=1):
    """A workbook in which every cell gives this."""
    cell = Made(
        getValue=lambda: value,
        getString=lambda: text,
        getError=lambda: error,
        FormulaResultType2=kind,
    )
    sheet = Made(getCellRangeByName=lambda _: cell)
    sheets = Made(getByName=lambda _: sheet)
    return Made(calculateAll=lambda: None, Sheets=sheets)


class Judgments(unittest.TestCase):
    def test_followers_of_an_array_over_a_million_positions_are_listed(self):
        rows = (
            '<row r="1"><c r="B1"><f t="array" ref="B1:C600000">A1</f><v>1</v></c></row>'
            '<row r="2"><c r="B2"><v>1</v></c><c r="D2"><v>1</v></c></row>'
        )
        cells = stored.formula_cells(workbook(rows))
        self.assertEqual(sorted(cells), [("Data", 1, 2), ("Data", 2, 2)])

    def test_an_empty_number_is_no_stored_result(self):
        rows = (
            '<row r="1"><c r="A1"><f>1</f><v/></c>'
            '<c r="B1" t="str"><f>""</f><v/></c></row>'
        )
        cells = stored.formula_cells(workbook(rows))
        self.assertIsNone(cells[("Data", 1, 1)])
        self.assertEqual(cells[("Data", 1, 2)], ("str", ""))

    def test_a_difference_in_the_tenth_digit_counts(self):
        now = (100000000.01, 0, "")
        self.assertTrue(judging.differs(("n", "100000000"), now))
        self.assertFalse(judging.differs(("n", "0.30000000000000004"), (0.3, 0, "")))

    def test_only_the_same_failure_of_the_office_excuses_a_file(self):
        closed = judging.CannotOpen("LibreOffice can't open it")
        self.assertTrue(judging.same_failure(closed, closed))
        self.assertFalse(judging.same_failure(closed, TimeoutError("late")))
        self.assertFalse(judging.same_failure(closed, None))
        fault = TypeError("a fault of the script's")
        self.assertFalse(judging.same_failure(fault, fault))

    def test_an_office_that_goes_away_is_asked_once_more(self):
        def ended(name):
            return type(name, (Exception,), {})("Binary URP bridge disposed during call")

        def outcome(*answers):
            """What comes of these answers, how many were taken, and how often
            LibreOffice was started afresh."""
            left, fresh = list(answers), []

            def read():
                answer = left.pop(0)
                if isinstance(answer, Exception):
                    raise answer
                return answer

            try:
                found = judging.read_twice(read, lambda: fresh.append(1))
            except Exception as error:
                found = error
            return found, len(answers) - len(left), len(fresh)

        gone = ended("com.sun.star.lang.DisposedException")
        fine = {"missing": []}
        self.assertEqual(outcome(fine), ((fine, None), 1, 0))
        # By chance: the same file is read the second time, and it is said.
        (found, said), taken, fresh = outcome(gone, fine)
        self.assertEqual((found, taken, fresh), (fine, 2, 1))
        self.assertIn("DisposedException", said)
        # By the file: it stays a failure, and nobody asks a third time.
        other = ended("com.sun.star.connection.NoConnectException")
        self.assertEqual(outcome(gone, other, fine), (other, 2, 1))
        # What says something of the file at once isn't asked again.
        for error in (
            judging.CannotOpen("LibreOffice can't open it"),
            TimeoutError("not read in 300 seconds"),
            ended("com.sun.star.uno.RuntimeException"),
            TypeError("a fault of the script's"),
        ):
            self.assertEqual(outcome(error, fine), (error, 1, 0))

    def test_an_office_that_went_away_once_is_named_and_passes(self):
        case = {"kind": "pptx", "expect": {"text": "North"}}
        line = {"case": "deck-move", "missing": [], "went_away": "it ended"}
        self.assertIsNone(verdict.judge(case, line))
        self.assertRegex(verdict.once_gone(line), "^::warning .*deck-move.*it ended$")
        # The second reading is judged like any other.
        wrong = dict(line, missing=["North"])
        self.assertIsNotNone(verdict.judge(case, wrong))
        # Twice is a failure, and has nothing to excuse it.
        twice = {"case": "deck-move", "error": "it ended again"}
        self.assertIsNotNone(verdict.judge(case, twice))
        self.assertIsNone(verdict.once_gone(twice))

    def test_a_control_that_was_not_judged_fails_the_run(self):
        excused = {"error": "TimeoutError", "before_too": True}
        for case in (
            {"kind": "xlsx", "reported": [["Data", "B1"]]},
            {"kind": "xlsx", "probe": {"stored": 50.0, "value": 60.0}},
            {"kind": "grammar"},
            {"kind": "shared"},
        ):
            self.assertIsNotNone(verdict.judge(case, excused), case)
        self.assertIsNone(verdict.judge({"kind": "docx"}, excused))

    def test_a_paragraph_that_stands_otherwise_is_reported(self):
        def said(wanted, **made):
            return looks.stands([paragraph("a", **made)], {"paragraph": "a", **wanted})

        self.assertIsNone(said({"align": "CENTER"}, adjust=3))
        self.assertIsNone(said({"label": "2."}, label="2."))
        self.assertIsNone(said({"bullet": "*"}, kind=6, mark="*"))
        for wanted, made in (
            ({"align": "CENTER"}, {"adjust": 0}),
            ({"align": "CENTER"}, {"adjust": 1}),
            ({"label": "2."}, {"label": "1."}),
            ({"bullet": "*"}, {}),
            ({"bullet": "*"}, {"kind": 4, "mark": "*"}),
            ({"bullet": "*"}, {"kind": 6, "mark": "-"}),
        ):
            self.assertIsNotNone(said(wanted, **made), (wanted, made))
        self.assertIsNotNone(looks.stands([], {"paragraph": "a", "align": "LEFT"}))
        # A paragraph with no alignment of its own is read for its label alone.
        self.assertIsNone(said({"label": "2."}, adjust=5, label="2."))
        self.assertIsNotNone(said({"label": "2."}, adjust=5, label=""))
        self.assertIsNotNone(said({"align": "LEFT"}, adjust=5))
        self.assertIn("99", said({"align": "LEFT"}, adjust=99))

    def test_a_fault_of_the_script_says_where(self):
        def caught(work):
            try:
                work()
            except Exception as error:
                return judging.told(error)

        def slip():
            return ()[1]

        def closed():
            raise judging.CannotOpen("no")

        self.assertRegex(caught(slip), r"^IndexError: .* \(selftest\.py:\d+, slip\)$")
        self.assertEqual(caught(closed), "CannotOpen: no")

    def test_slides_out_of_order_are_reported(self):
        def said(wanted, *titles):
            asked = [{"titles": wanted}]
            return looks.problems(slides(*titles), "pptx", asked)

        wanted = ["Third", None, "First one"]
        self.assertEqual(said(wanted, "Third", "", "First one"), [])
        for titles in (
            ("First one", "", "Third"),
            ("Third", "First one"),
            ("Third", "", "First one", "Third"),
            ("Third", "Third", "First one"),
            ("Third", "", "First"),
        ):
            self.assertEqual(len(said(wanted, *titles)), 1, titles)

    def test_a_result_that_differs_is_reported(self):
        def wrong(entry, **cell):
            case = {"sheet": "Data", "values": [["A1", "f", *entry]]}
            return values.read(worked_out(**cell), case)["wrong_count"]

        word = {"text": "TRUEa", "kind": 2}
        one = {"text": "1a", "kind": 2}
        self.assertEqual(wrong([{"s": "1a"}], **one), 0)
        self.assertEqual(wrong([{"s": "1a"}], **word), 1)
        self.assertEqual(wrong([{"n": 1.0}], value=1.0, text="1", kind=2), 1)
        self.assertEqual(wrong([{"n": 1.0}], value=1.0, error=519), 1)
        # A documented difference must be there, and be the one written down.
        differs = [{"s": "TRUEa"}, {"s": "1a"}]
        self.assertEqual(wrong(differs, **one), 0)
        self.assertEqual(wrong(differs, **word), 1)
        self.assertEqual(wrong(differs, text="2a", kind=2), 1)
        self.assertEqual(wrong([{"n": 5.0}, {"n": 5.0}], value=5.0), 1)

    def test_rules_that_excuse_too_much_fail_the_run(self):
        line = {"compared": 1000, "wrong_count": 0, "wrong": []}
        case = {"kind": "values", "apart": {"a": 30, "b": 20}}
        self.assertIsNone(verdict.judge(case, line))
        case["apart"]["b"] = 21
        self.assertIsNotNone(verdict.judge(case, line))
        self.assertIsNotNone(verdict.judge(case, dict(line, wrong_count=1)))

    def test_what_a_case_asks_must_be_checked(self):
        case = {"kind": "pptx", "expect": {"looks": [{}], "text": "North"}}
        self.assertIsNone(verdict.judge(case, {"looks": [], "missing": []}))
        for line in (
            {"missing": []},
            {"looks": []},
            {"looks": ["it is red"], "missing": []},
            {"looks": [], "missing": ["North"]},
        ):
            self.assertIsNotNone(verdict.judge(case, line), line)


if __name__ == "__main__":
    unittest.main()
