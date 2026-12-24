#!/usr/bin/env python3
"""Tests of the oracle's own judgments, which need no office program."""

import io
import os
import sys
import unittest
import zipfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import judging  # noqa: E402
import stored  # noqa: E402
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


if __name__ == "__main__":
    unittest.main()
