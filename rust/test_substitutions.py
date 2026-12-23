"""Verify every recorded substitution series with the M0b provenance checks."""
import json
import re
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT / "m0b"))

import provenance  # noqa: E402

SERIES = sorted(ROOT.glob("evidence/substitutions/*/m0b"))


def verify(root):
    """The command in the vps3 substitution README, for one series directory."""
    ledger = json.loads((root / "attempts.json").read_text())
    if not ledger:
        raise ValueError("empty trial ledger")
    for revision, directions in ledger.items():
        mira, theo = (provenance.verify_series(root, revision, sender, directions[sender], True)
                      for sender in ("mira", "theo"))
        if mira != theo:
            raise ValueError("different direction binaries")
    provenance.verify_setup_logs(root, ledger)


class Substitutions(unittest.TestCase):
    def test_recorded_series_verify(self):
        self.assertTrue(SERIES, "no recorded substitution series")
        for root in SERIES:
            with self.subTest(series=root.parent.name):
                verify(root)

    def corrupted(self, pattern, change, error):
        """Change one file in a copy of each series and expect rejection."""
        self.assertTrue(SERIES, "no recorded substitution series")
        for root in SERIES:
            with self.subTest(series=root.parent.name), tempfile.TemporaryDirectory() as directory:
                copy = Path(directory) / "m0b"
                shutil.copytree(root, copy)
                path = min(copy.glob(pattern))
                before = path.read_bytes()
                after = change(before)
                self.assertNotEqual(after, before)
                path.write_bytes(after)
                with self.assertRaisesRegex(ValueError, error):
                    verify(copy)

    def test_changed_report_is_rejected(self):
        # Trailing space leaves the parsed report, and so the ledger, unchanged.
        self.corrupted("supplemental/*/*/*/report.json", lambda data: data + b" ",
                       "^trial digest mismatch$")

    def test_changed_logged_digest_is_rejected(self):
        self.corrupted("xvfb/*/operator.log",
                       lambda data: re.sub(rb"digest [0-9a-f]{64}", b"digest " + b"0" * 64, data, count=1),
                       "capture digest differs from the operator log")


if __name__ == "__main__":
    unittest.main()
